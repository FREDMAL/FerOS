//! C27.5: **leitura adiantada** do arquivo do vídeo.
//!
//! Até a C27.4 o decodificador lia 1 MiB do disco (ou pedia ao dono do pendrive) no meio da decodificação, só quando o
//! pedaço fazia falta. Num filme de 1 ou 2 GB isso acontece o tempo todo, e cada espera (um disco ocupado, um pendrive
//! que demora) saía da folga dos quadros: quando a folga acabava, o vídeo pulava. E um pedaço que não chegasse em 2 s era
//! dado como perdido: a imagem daquele trecho sumia e as seguintes se apoiavam em memória vazia — que, em YUV, é **verde**.
//!
//! Agora os próximos megabytes já estão na memória quando o decodificador chega neles:
//! * **disco do sistema**: uma thread própria, com o seu descritor, mantém [`ADIANTE`] blocos à frente da posição de
//!   leitura, em fatias de 128 KiB (quem desenha a tela nunca espera um bloco inteiro);
//! * **pendrive**: o pedido do próximo bloco vai para a interface antes de ele fazer falta e a resposta entra no cache
//!   enquanto o decodificador trabalha ([`Cache::adianta_proxy`]).
//!
//! Um bloco que falha é pedido de novo; a amostra só é dada como perdida depois de [`PRAZO_AMOSTRA_MS`].
//!
//! C27.7: o diagnóstico de um filme no Surface Go mostrou "169 falhas de leitura" e 20 amostras seguidas perdidas, uma a
//! cada ~36 ms. A causa: depois de UMA demora do pendrive (mais de 4 s), o FerMedia pedia o bloco de novo; a interface
//! cancelava a leitura em curso e respondia "0 bytes" para ela, com o mesmo número de bloco; o FerMedia tomava essa
//! resposta como a do pedido novo, pedia outra vez, a interface cancelava de novo... e nenhuma leitura terminava mais.
//! Agora:
//! * cada pedido tem um número (`seq`) que a resposta repete; uma falha de outro pedido não conta;
//! * pedir de novo o bloco que já está sendo lido só troca o número: a interface continua de onde parou;
//! * um bloco que chegou incompleto (erro do pendrive no meio) nunca entra no cache: é pedido de novo;
//! * a amostra que não vem é pedida por até [`PRAZO_AMOSTRA_MS`] (a tela segura o último quadro); depois, é perdida, e o
//!   vídeo recomeça limpo no próximo quadro-chave (nada que dependa dela aparece).
use super::*;
use alloc::sync::Arc;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use fer_rt::kernel_kit::{Benaphore, Sem, B_RELATIVE_TIMEOUT};

/// Bytes à frente (um filme de 20 Mbit/s gasta 2,5 MB por segundo: ~5 s de folga) e bytes guardados no cache do
/// decodificador (os adiantados do pendrive e alguns já usados: vídeo e índice se alternam).
const FRENTE: u64 = 12 << 20;
const GUARDA: u64 = 18 << 20;
/// Bloco do disco do sistema. Pequeno: quem chega a um trecho que ainda não veio (o começo, um pulo) espera só por ele.
/// No pendrive vale o bloco do protocolo com a interface (`IO_BLOCK`, 1 MiB).
const BLOCO_FS: u64 = 256 << 10;
const ADIANTE_FS: u32 = (FRENTE / BLOCO_FS) as u32;
const ADIANTE_USB: u32 = (FRENTE / proto::IO_BLOCK) as u32;
/// C27.7: por quanto tempo uma amostra que não veio inteira é pedida de novo antes de ser dada como perdida (era um
/// número de tentativas, 4, que se esgotava em 40 ms).
pub const PRAZO_AMOSTRA_MS: u64 = 6_000;
/// C27.7: pendrive: sem resposta em tanto tempo, o mesmo bloco é pedido de novo (a interface continua de onde parou);
/// sem resposta em [`DESISTE_MS`], a leitura volta como falha para quem pediu (que decide insistir).
const PEDE_DE_NOVO_MS: u64 = 4_000;
const DESISTE_MS: u64 = 8_000;
const FATIA: usize = 64 << 10;

pub static PRONTOS: AtomicU64 = AtomicU64::new(0);
pub static ESPERAS: AtomicU64 = AtomicU64::new(0);
pub static ESPERA_MAX_MS: AtomicU64 = AtomicU64::new(0);
pub static FALHAS: AtomicU64 = AtomicU64::new(0);
/// C27.7: respostas de pedidos já trocados (ignoradas), amostras perdidas, quadros que não apareceram por dependerem de
/// uma perda e recomeços limpos num quadro-chave.
pub static VELHAS: AtomicU64 = AtomicU64::new(0);
pub static PERDIDAS: AtomicU64 = AtomicU64::new(0);
pub static NAO_MOSTRADOS: AtomicU64 = AtomicU64::new(0);
pub static RECOMECOS: AtomicU64 = AtomicU64::new(0);

struct Prontos { blocos: Vec<(u32, Vec<u8>)>, livres: Vec<Vec<u8>> }

/// O que a thread leitora e o decodificador dividem. `prontos` só é tocado com `trava` na mão.
struct Dividido {
    trava: Benaphore, prontos: UnsafeCell<Prontos>,
    /// primeiro bloco que o decodificador ainda vai pedir; bloco sendo lido agora (`u32::MAX` = nenhum)
    pos: AtomicU32, lendo: AtomicU32, fim: AtomicBool,
    acorda: Sem, chegou: Sem, len: u64,
}
// SEGURANÇA: `prontos` só é acessado entre `trava.lock()` e `trava.unlock()` (função `com`); o resto é atômico ou semáforo.
unsafe impl Sync for Dividido {}
unsafe impl Send for Dividido {}
impl Dividido {
    fn com<T>(&self, f: impl FnOnce(&mut Prontos) -> T) -> T {
        let _ = self.trava.lock();
        let r = f(unsafe { &mut *self.prontos.get() });
        let _ = self.trava.unlock();
        r
    }
    /// O próximo bloco a ler: o primeiro que falta dentro da janela `pos..pos+ADIANTE_FS`.
    fn falta(&self) -> Option<u32> {
        let pos = self.pos.load(Acquire);
        let n = self.len.div_ceil(BLOCO_FS) as u32;
        let fim = pos.saturating_add(ADIANTE_FS).min(n);
        self.com(|p| {
            // o que ficou fora da janela (o vídeo andou, ou pulou) devolve a memória
            let mut i = 0;
            while i < p.blocos.len() { let b = p.blocos[i].0; if b < pos || b >= pos + ADIANTE_FS { let v = p.blocos.swap_remove(i).1; if p.livres.len() < 8 { p.livres.push(v); } } else { i += 1; } }
            (pos..fim).find(|b| !p.blocos.iter().any(|x| x.0 == *b))
        })
    }
}

/// A thread leitora de um arquivo do disco. Sair do escopo a encerra.
pub struct Adiantado { d: Arc<Dividido>, t: Option<fer_rt::thread::JoinHandle> }

impl Adiantado {
    /// `fd`: um descritor só dela (a posição de leitura é do descritor).
    pub fn comeca(fd: i64, len: u64, pos: u32) -> Option<Adiantado> {
        let d = Arc::new(Dividido {
            trava: Benaphore::new("fer:vread").ok()?, prontos: UnsafeCell::new(Prontos { blocos: Vec::new(), livres: Vec::new() }),
            pos: AtomicU32::new(pos), lendo: AtomicU32::new(u32::MAX), fim: AtomicBool::new(false),
            acorda: Sem::new(0, "fer:vread:vai").ok()?, chegou: Sem::new(0, "fer:vread:tem").ok()?, len,
        });
        let t = d.clone();
        let h = fer_rt::thread::spawn_with_stack(32 * 1024, move || { le(fd, &t); sys::close(fd as u64); 0 })?;
        let _ = d.acorda.release();
        Some(Adiantado { d, t: Some(h) })
    }
    /// O bloco `b`, se já chegou ou está chegando (espera até `ms`). A posição anda: a leitora segue daqui.
    fn pega(&self, b: u32, ms: u64) -> Option<Vec<u8>> {
        let d = &self.d;
        let t0 = sys::time_ms();
        if d.pos.load(Relaxed) != b { d.pos.store(b, Release); let _ = d.acorda.release(); }
        loop {
            if let Some(v) = d.com(|p| p.blocos.iter().position(|x| x.0 == b).map(|i| p.blocos.swap_remove(i).1)) {
                d.pos.store(b + 1, Release);
                let _ = d.acorda.release();
                let gasto = sys::time_ms().saturating_sub(t0);
                if gasto == 0 { PRONTOS.fetch_add(1, Relaxed); } else { ESPERAS.fetch_add(1, Relaxed); ESPERA_MAX_MS.fetch_max(gasto, Relaxed); }
                return Some(v);
            }
            if sys::time_ms().saturating_sub(t0) >= ms { return None; }
            let _ = d.chegou.acquire_etc(1, B_RELATIVE_TIMEOUT, 5_000);
        }
    }
    fn devolve(&self, v: Vec<u8>) { self.d.com(|p| if p.livres.len() < 8 { p.livres.push(v) }); }
}
impl Drop for Adiantado {
    fn drop(&mut self) {
        self.d.fim.store(true, Release);
        let _ = self.d.acorda.release();
        // espera a fatia em curso (128 KiB) para a pilha da thread voltar ao heap; um disco travado não segura ninguém
        if let Some(mut h) = self.t.take() { for _ in 0..200 { if h.try_join().is_some() { return; } sys::sleep_ms(1); } }
    }
}

fn le(fd: i64, d: &Dividido) {
    let mut custo = 0u64; // µs da última fatia
    while !d.fim.load(Acquire) {
        let Some(b) = d.falta() else { let _ = d.acorda.acquire_etc(1, B_RELATIVE_TIMEOUT, 250_000); continue };
        d.lendo.store(b, Release);
        let off = b as u64 * BLOCO_FS;
        let want = BLOCO_FS.min(d.len - off) as usize;
        let mut v = d.com(|p| p.livres.pop()).unwrap_or_default();
        v.resize(want, 0);
        let mut got = 0;
        if sys::lseek(fd as u64, off as i64, 0) == off as i64 {
            while got < want && !d.fim.load(Relaxed) {
                // o vídeo pulou para longe: este bloco não interessa mais
                let pos = d.pos.load(Relaxed);
                if b < pos || b >= pos.saturating_add(ADIANTE_FS) { break; }
                let e = (got + FATIA).min(want);
                // com folga, a leitora cede a vez: descansa tanto quanto leu (ou o dobro, com metade da frente pronta). Quem
                // decodifica e quem desenha precisam do mesmo processador e do mesmo disco agora; ela, só daqui a segundos
                let folga = d.com(|p| p.blocos.len()) as u32;
                if folga >= ADIANTE_FS / 6 && custo > 0 { fer_rt::kernel_kit::snooze(custo * if folga >= ADIANTE_FS / 2 { 2 } else { 1 }); }
                let t = fer_rt::kernel_kit::system_time();
                let n = sys::read(fd as u64, &mut v[got..e]);
                custo = fer_rt::kernel_kit::system_time().saturating_sub(t).min(40_000);
                if n <= 0 { break; }
                got += n as usize;
            }
        }
        d.lendo.store(u32::MAX, Release);
        if got == want { d.com(|p| p.blocos.push((b, v))); let _ = d.chegou.release(); }
        else {
            let pos = d.pos.load(Relaxed);
            d.com(|p| if p.livres.len() < 8 { p.livres.push(v) });
            if b >= pos && b < pos.saturating_add(ADIANTE_FS) && !d.fim.load(Relaxed) { FALHAS.fetch_add(1, Relaxed); sys::sleep_ms(20); } // erro de verdade: respira e tenta de novo
        }
    }
}

/// O arquivo em blocos: pedidos à GUI (pendrive) ou, C22.7, lidos direto do disco do sistema (`fd`).
pub struct Cache {
    blocks: Vec<(u32, Vec<u8>, u64)>, tick: u64, pub fd: i64,
    pub adiantado: Option<Adiantado>,
    /// Pendrive: bloco já pedido à interface, quando e com que número (C27.7); último bloco que o decodificador usou.
    pedido: Option<(u32, u64, u32)>, seq: u32, usado: u32, adiantar: bool,
}
impl Drop for Cache { fn drop(&mut self) { if self.fd >= 0 { sys::close(self.fd as u64); self.fd = -1; } } }

impl Cache {
    pub fn new(fd: i64) -> Cache { Cache { blocks: Vec::new(), tick: 0, fd, adiantado: None, pedido: None, seq: 0, usado: 0, adiantar: false } }

    /// O vídeo abriu: daqui em diante os blocos chegam antes (até aqui a leitura pula pelo arquivo, atrás do índice).
    pub fn liga_adiantado(&mut self, path: &str, len: u64, off: u64) {
        let b = (off / self.bloco()) as u32;
        self.usado = b;
        self.adiantar = true;
        if self.fd >= 0 && self.adiantado.is_none() {
            let fd = sys::open(path, fer_rt::abi::O_READ);
            if fd < 0 { println!("[fermedia] leitura adiantada: {} nao abriu ({}); lendo so na hora", path, fd); return; }
            self.adiantado = Adiantado::comeca(fd, len, b);
            if self.adiantado.is_none() { sys::close(fd as u64); println!("[fermedia] leitura adiantada: sem thread; lendo so na hora"); }
            else { println!("[fermedia] leitura adiantada: ate {} MiB a frente numa thread propria", FRENTE >> 20); }
        }
    }

    fn bloco(&self) -> u64 { if self.fd >= 0 { BLOCO_FS } else { proto::IO_BLOCK } }
    fn guarda(&mut self, b: u32, v: Vec<u8>) {
        let cabem = (GUARDA / self.bloco()) as usize;
        self.tick += 1;
        if let Some(i) = self.blocks.iter().position(|c| c.0 == b) { self.blocks[i] = (b, v, self.tick); return; }
        if self.blocks.len() >= cabem { let k = (0..self.blocks.len()).min_by_key(|&k| self.blocks[k].2).unwrap(); let old = self.blocks.swap_remove(k).1; if let Some(a) = &self.adiantado { a.devolve(old); } }
        self.blocks.push((b, v, self.tick));
    }

    /// C27.7: pede o bloco `b` à interface com um número novo.
    fn pede(&mut self, link: &Link, b: u32) -> bool {
        let Some(io) = link.io else { return false };
        self.seq = self.seq.wrapping_add(1).max(1);
        if !link.send(proto::K_READ, &proto::encode_read(b, io.va, self.seq)) { return false; }
        self.pedido = Some((b, sys::time_ms(), self.seq));
        true
    }

    /// Pendrive: chegou uma resposta da interface (do bloco esperado agora ou de um pedido adiantado). `true` = era a
    /// resposta do pedido em aberto (o bloco veio, ou a interface não conseguiu lê-lo).
    pub fn chegou(&mut self, io: Option<Shm>, b: u32, got: u32, seq: u32, len: u64) -> bool {
        let Some((p, _, s)) = self.pedido else { VELHAS.fetch_add(1, Relaxed); return false };
        // de outro bloco: um pedido trocado (a interface já foi para o novo); não diz nada sobre o de agora
        if p != b { VELHAS.fetch_add(1, Relaxed); return false; }
        let quer = proto::IO_BLOCK.min(len.saturating_sub(b as u64 * proto::IO_BLOCK)) as usize;
        let inteiro = quer > 0 && got as usize >= quer;
        // do mesmo bloco, de um pedido anterior: se veio inteiro, os bytes na janela são deste bloco e valem; uma falha
        // (o cancelamento do pedido anterior) não vale: o pedido novo continua
        if s != seq && !inteiro { VELHAS.fetch_add(1, Relaxed); return false; }
        self.pedido = None;
        match io {
            Some(io) if inteiro && io.len >= quer => { let v = io.bytes()[..quer].to_vec(); self.guarda(b, v); }
            _ => { FALHAS.fetch_add(1, Relaxed); } // incompleto: não entra no cache (antes entrava, e a amostra nunca mais vinha)
        }
        true
    }

    /// Pendrive: com a fila de blocos abaixo do alvo e nenhum pedido no ar, pede o próximo.
    pub fn adianta_proxy(&mut self, link: &Link, len: u64) {
        if self.fd >= 0 || !self.adiantar { return; }
        // C27.7: um pedido demorado não é trocado por outro (trocar cancela a leitura na interface e recomeça do zero)
        if let Some((_, t, _)) = self.pedido { if sys::time_ms().saturating_sub(t) < DESISTE_MS { return; } self.pedido = None; }
        let n = len.div_ceil(proto::IO_BLOCK) as u32;
        let Some(b) = (self.usado..self.usado.saturating_add(ADIANTE_USB).min(n)).find(|b| !self.blocks.iter().any(|c| c.0 == *b)) else { return };
        self.pede(link, b);
    }
}

/// C22.7: um bloco direto do arquivo (o FerMedia tem CAP_FS). Antes a GUI lia o bloco no fio da tela, 256 KiB por
/// volta do laço: com o FerOS instalado, isso era o disco segurando a tela no meio do vídeo (quadros atrasados).
fn read_block_fs(fd: i64, b: u32, len: u64, v: &mut Vec<u8>) -> usize {
    let off = b as u64 * BLOCO_FS;
    if off >= len { return 0; }
    let want = (BLOCO_FS.min(len - off)) as usize;
    v.resize(want, 0);
    if sys::lseek(fd as u64, off as i64, 0) != off as i64 { v.clear(); return 0; }
    let mut got = 0;
    while got < want {
        let n = sys::read(fd as u64, &mut v[got..want]);
        if n <= 0 { break; }
        got += n as usize;
    }
    v.truncate(got);
    got
}

pub struct ProxySrc<'a> { pub link: &'a mut Link, pub cache: &'a mut Cache, pub len: u64 }
impl ProxySrc<'_> {
    /// Pendrive: espera o bloco `b` (pede, se ainda não foi pedido).
    fn fetch(&mut self, b: u32) -> Option<()> {
        self.link.io?;
        let started = sys::time_ms();
        let mut msg = [0u8; 72];
        loop {
            if self.cache.blocks.iter().any(|c| c.0 == b) {
                let gasto = sys::time_ms().saturating_sub(started);
                ESPERAS.fetch_add(1, Relaxed);
                ESPERA_MAX_MS.fetch_max(gasto, Relaxed);
                return Some(());
            }
            let agora = sys::time_ms();
            match self.cache.pedido {
                // outro bloco no ar termina antes (a janela de E/S é uma só); um que travou de vez é trocado
                Some((p, t, _)) if p != b => { if agora.saturating_sub(t) >= DESISTE_MS { self.cache.pedido = None; } }
                // C27.7: o mesmo bloco demorando: pede de novo com outro número; a interface continua de onde parou
                Some((_, t, _)) => { if agora.saturating_sub(t) >= PEDE_DE_NOVO_MS && !self.cache.pede(self.link, b) { return None; } }
                None => if !self.cache.pede(self.link, b) { println!("[fermedia] K_READ bloco {} nao foi aceito pela GUI", b); return None; },
            }
            let n = sys::recv_nowait(&mut msg);
            if n >= 0 {
                let m = Link::take(&msg, n);
                if m.kind == proto::K_READ_DONE {
                    if let Some((blk, got, seq)) = proto::decode_read_done(&m.p) {
                        let resposta = self.cache.chegou(self.link.io, blk, got, seq, self.len);
                        // a interface não conseguiu ler: quem chamou decide tentar de novo
                        if resposta && blk == b && !self.cache.blocks.iter().any(|c| c.0 == b) { return None; }
                    }
                    continue;
                }
                // Fechar/abrir outro no meio: desiste desta leitura e deixa o evento para o laço principal.
                let abort = m.kind == proto::K_CLOSE || m.kind == proto::K_OPEN_PATH;
                self.link.inbox.push_back(m);
                if abort { return None; }
            } else if agora.saturating_sub(started) >= DESISTE_MS {
                println!("[fermedia] {} ms esperando o bloco {} do pendrive", DESISTE_MS, b);
                return None;
            } else { sys::sleep_ms(1); }
        }
    }
}
impl Source for ProxySrc<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let mut done = 0;
        let bs = self.cache.bloco();
        while done < buf.len() {
            let pos = off + done as u64;
            if pos >= self.len { break; }
            let b = (pos / bs) as u32;
            self.cache.usado = b;
            let mut i = self.cache.blocks.iter().position(|c| c.0 == b);
            if i.is_none() {
                if self.cache.fd >= 0 {
                    let adiantado = self.cache.adiantado.as_ref().and_then(|a| a.pega(b, 3_000));
                    let v = match adiantado {
                        Some(v) => v,
                        None => { let mut v = Vec::new(); read_block_fs(self.cache.fd, b, self.len, &mut v); v }
                    };
                    // C27.7: um bloco incompleto (erro do disco no meio) não entra no cache: a amostra é lida de novo
                    let quer = BLOCO_FS.min(self.len.saturating_sub(b as u64 * BLOCO_FS)) as usize;
                    if v.len() < quer || quer == 0 { if quer > 0 { FALHAS.fetch_add(1, Relaxed); } break; }
                    self.cache.guarda(b, v);
                } else { self.fetch(b).ok_or(())?; }
                i = self.cache.blocks.iter().position(|c| c.0 == b);
            }
            let Some(i) = i else { break };
            self.cache.tick += 1;
            self.cache.blocks[i].2 = self.cache.tick;
            let blk = &self.cache.blocks[i].1;
            let o = (pos - b as u64 * bs) as usize;
            if o >= blk.len() { break; }
            let n = (blk.len() - o).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&blk[o..o + n]);
            done += n;
        }
        Ok(done)
    }
}

/// Linha do diagnóstico.
pub fn diag() -> String {
    alloc::format!("leitura adiantada: {} blocos ja prontos, {} esperados (pior espera {} ms), {} falhas de leitura, {} respostas velhas ignoradas\nperdas (C27.7): {} amostras perdidas, {} quadros escondidos ate o quadro-chave, {} recomecos limpos",
        PRONTOS.load(Relaxed), ESPERAS.load(Relaxed), ESPERA_MAX_MS.load(Relaxed), FALHAS.load(Relaxed), VELHAS.load(Relaxed), PERDIDAS.load(Relaxed), NAO_MOSTRADOS.load(Relaxed), RECOMECOS.load(Relaxed))
}
