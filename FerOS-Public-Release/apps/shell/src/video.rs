//! Reprodução de vídeo (lado da GUI): abre o arquivo, decodifica (`mp3core::video`: H.264, VP8, VP9, AV1) e entrega ao shell o
//! quadro do instante que ele pede (`Shell::video_clock`), já convertido para RGB no tamanho da tela do player
//! (`Shell::video_view`). O áudio do mesmo arquivo toca pelo player de música, e o relógio segue o dele.
//!
//! C3.126: com o **FerMedia Engine** (`media-svc`) de pé, a GUI não decodifica mais: manda o caminho, serve os blocos do
//! arquivo (pendrive ou RAM) pela janela compartilhada e só **apresenta** as superfícies prontas que o motor avisa
//! (GPU Intel ou software, decidido lá). O motor sobe na primeira vez que um vídeo é aberto (boot rápido). Se ele não
//! existir ou recusar o arquivo, o caminho antigo (decodificar aqui) continua valendo.
//!
//! C3.107: sem teto de tamanho nem de resolução. Arquivo de pendrive é lido **aos pedaços** (cache de blocos de
//! 1 MiB): um filme de vários GB não passa pela RAM inteiro. A resolução só esbarra na memória que o decodificador
//! precisa (estimada antes de abrir, para nunca derrubar a GUI) e o quadro é reduzido para o tamanho da tela.
use crate::usb::{self, Usb};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use mp3core::video::{self as mv, VideoStream, YuvFrame};
use mp3core::yuvplane::{self, Chroma, FbFormat, PlaneWork, YuvView};
use fermedia::proto::{self as fp, Opened};
use fermedia::surface::{Layout, SurfDesc};
use mp3core::{Mem, Source};
use fer_core::shell::{Shell, VideoCmd, VideoInfo};
use fer_rt::sys;

/// C3.134: auxiliares (threads do kernel) que a GUI usa para dividir trabalho pesado por quadro entre os nucleos.
pub static POOL: fer_rt::par::Pool = fer_rt::par::Pool::new();

/// C3.134: o plano de video em faixas de linhas, uma faixa por vez em cada thread (a da interface tambem trabalha). Sem
/// auxiliares, e a passada unica de sempre. Cada faixa tem a sua memoria de trabalho (`works`).
pub fn blit_par(v: &YuvView, dst: &mut [u32], pitch_px: usize, rect: (usize, usize, usize, usize), fmt: FbFormat, works: &mut Vec<PlaneWork>) -> usize {
    let threads = 1 + fer_rt::thread::workers_up() as usize;
    // duas faixas por thread: quem acorda atrasado pega menos, quem ja esta rodando pega mais
    let nb = if threads == 1 || rect.3 < 64 { 1 } else { threads * 2 };
    if works.len() < nb { works.resize_with(nb, PlaneWork::default); }
    if nb == 1 { return yuvplane::blit_to_fb(v, dst, pitch_px, rect, fmt, &mut works[0]); }
    let mut bands = Vec::with_capacity(nb);
    let n = yuvplane::plan_bands(v, dst, pitch_px, rect, &mut works[..nb], &mut bands);
    POOL.for_each_mut(&mut bands, &|b| yuvplane::run_band(v, b, pitch_px, rect, fmt));
    n
}

/// Tempo máximo decodificando por volta do laço (a tela continua respondendo).
/// Cache de leitura de pendrive: blocos de 1 MiB, até 8 (o demuxer e o decodificador leem pedaços pequenos e próximos).
const BLOCK: u64 = 1 << 20;
const BLOCKS: usize = 8;
/// Memória que fica livre depois de abrir um vídeo (o resto da GUI continua precisando).
const HEAP_SPARE: u64 = 48 << 20;

/// De onde vêm os bytes: RAM (arquivo do sistema, que o kernel só lê em sequência) ou pendrive aos pedaços.
/// C22.5: `File` = disco do sistema aos pedaços (`crate::kfile`), em vez do arquivo inteiro na RAM antes de começar.
enum Data { Mem(Rc<Vec<u8>>), Usb { len: u64, cache: Vec<(u64, Vec<u8>, u64)>, tick: u64 }, File(crate::kfile::KFile) }

/// Fonte sobre um arquivo de pendrive com cache de blocos.
pub(crate) struct UsbCached<'a> { pub usb: &'a mut Usb, pub path: &'a str, pub len: u64, pub cache: &'a mut Vec<(u64, Vec<u8>, u64)>, pub tick: &'a mut u64 }
impl Source for UsbCached<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let mut done = 0;
        while done < buf.len() {
            let pos = off + done as u64;
            if pos >= self.len { break; }
            let b = pos / BLOCK;
            *self.tick += 1;
            let i = match self.cache.iter().position(|c| c.0 == b) {
                Some(i) => i,
                None => {
                    // bloco novo: lê inteiro (até o fim do arquivo), tirando o menos usado se o cache encheu
                    let start = b * BLOCK;
                    let want = BLOCK.min(self.len - start) as usize;
                    let mut v = if self.cache.len() >= BLOCKS { let k = (0..self.cache.len()).min_by_key(|&k| self.cache[k].2).unwrap(); let mut v = self.cache.swap_remove(k).1; v.clear(); v } else { Vec::new() };
                    v.resize(want, 0);
                    let mut got = 0;
                    while got < want {
                        let n = self.usb.u_read_at(self.path, start + got as u64, &mut v[got..]).map_err(|_| ())?;
                        if n == 0 { break; }
                        got += n;
                    }
                    v.truncate(got);
                    if got == 0 { break; }
                    self.cache.push((b, v, *self.tick));
                    self.cache.len() - 1
                }
            };
            self.cache[i].2 = *self.tick;
            let blk = &self.cache[i].1;
            let o = (pos - b * BLOCK) as usize;
            if o >= blk.len() { break; }
            let n = (blk.len() - o).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&blk[o..o + n]);
            done += n;
        }
        Ok(done)
    }
}

impl Data {
    /// Roda `f` com uma fonte sobre estes bytes.
    fn with<T>(&mut self, usb: &mut Usb, path: &str, f: impl FnOnce(&mut dyn Source) -> T) -> T {
        match self {
            Data::Mem(v) => f(&mut Mem(&v[..])),
            Data::Usb { len, cache, tick } => f(&mut UsbCached { usb, path, len: *len, cache, tick }),
            Data::File(k) => f(k),
        }
    }
}

/// `behind` = voltas seguidas em que o quadro mostrado ficou atrás do relógio (o decodificador não acompanha);
/// `far` = voltas seguidas mais de 1 s atrás (C3.108: aí salta para o quadro-chave).
struct Cur {
    path: String, data: Data, st: VideoStream, ready: mv::ReadyQueue<YuvFrame>, ended: bool,
    last_seek_ms: u64, behind: u32, far: u32, rgb: mv::RgbWorkspace,
    // C3.121: ultimo quadro mostrado (YUV, do decodificador, sem copia): o plano o reescreve quando a interface passa por
    // cima, e o caminho RGB o converte quando algo cobre o video. `plane_pending` = chegou quadro novo para o plano.
    last: Option<(f64, YuvFrame)>, plane: Vec<PlaneWork>, plane_pending: bool, diag_plane_ms: u64, diag_plane_frames: u32,
    // C3.124: soma da profundidade da fila de prontos a cada quadro mostrado (folga média do vídeo)
    diag_ready_sum: u32,
    // C3.114: telemetria separa tempo dentro do codec, passo completo e conversao RGB.
    diag_decode_ms: u64, diag_rgb_ms: u64, diag_step_ms: u64,
    diag_decode_samples: u32, diag_frames: u32,
    /// C22.5: hora do clique (para "primeiro quadro em N ms") e se o primeiro quadro já saiu
    t_click: u64, first: bool,
}

/// Número do FerMedia Engine no catálogo do kernel (`kernel::PROG_MEDIA`).
const PROG_MEDIA: u32 = 18;
/// FS | IPC | PCI (achar a GPU, mapear a BAR0) | DMA (memória compartilhada contígua). Nada de FB/INPUT/POWER.
const MEDIA_CAPS: u32 = 1 | 2 | 128 | 256;

/// O motor: endpoint e janela de E/S compartilhada (blocos do arquivo).
#[derive(Default)]
struct Engine { tried: bool, ep: Option<u32>, io: u64, io_len: usize, text: String,
    /// C21: pid do `media-svc` e a vigia (se cair, a próxima reprodução o recria)
    pid: Option<u32>, sup: fer_core::supervisor::Supervised,
    /// C18: mensagens que nao couberam na fila do `media-svc` (ocupado decodificando): vao na proxima volta. Antes a
    /// interface tentava ate 50 vezes cedendo o processador a cada uma.
    outbox: core::cell::RefCell<alloc::collections::VecDeque<(u16, Vec<u8>)>> }

/// Superfície de saída do motor (memória compartilhada).
#[derive(Clone, Copy)]
/// C3.177: `gtt` = endereço gráfico da superfície (plano de vídeo por hardware), 0 = só a CPU lê.
struct RFrame { idx: u8, gen: u16, va: u64, gtt: u32 }

/// Vídeo tocando pelo FerMedia.
struct Rem {
    path: String, data: Data, opened: Option<Opened>, ready: mv::ReadyQueue<RFrame>, last: Option<(f64, RFrame)>, ended: bool,
    plane: Vec<PlaneWork>, rgb: PlaneWork, plane_pending: bool, fail: String, clock_sent: u64, since: u64, frames: u32, diag_ready_sum: u32,
    /// C3.177: diagnostico do lado da GUI (`/downloads/video-diag.txt`): quadros recebidos do motor, recusados, o ultimo pts
    /// recebido e mostrado, e quando o arquivo foi gravado.
    diag_recv: u64, diag_refused: u64, diag_last_recv_pts: f64, diag_last_shown_pts: f64, diag_ms: u64,
    /// C3.177: com o plano de video por hardware, a superficie mostrada continua sendo varrida ate o proximo vblank depois
    /// da troca: o quadro substituido so volta ao motor na troca seguinte (`held`). `ov_on` = o plano esta mostrando.
    held: Option<RFrame>, ov_on: bool,
    /// C3.180: bloco do arquivo que o motor pediu, lido aos pedaços (`READ_SLICE` por volta do laço) em vez de 1 MiB de uma
    /// vez: no Surface Go a leitura inteira do pendrive parava a interface ~55 ms a cada poucos segundos de vídeo.
    /// C27.7: com o número do pedido (a resposta o repete) e os erros de leitura seguidos.
    rd: Option<Leitura>,
    /// C3.181: último pulo pedido ao motor (instante, hora em ms). Quadros que já estavam a caminho antes dele, bem à
    /// frente do alvo, são devolvidos (ao voltar arrastando, apareceriam depois do quadro certo).
    seek_guard: Option<(f64, u64)>,
    diag_stale: u32,
}

/// C27.7: `fer.test.video.estol=1` (tools/qemu/test-video-disco.py --pendrive --estol): o pendrive "trava" no 5º bloco
/// pedido pelo motor por 6 s (mais que o prazo de pedir de novo, 4 s) e depois falha 5 vezes seguidas. Até a C27.6 isso
/// bastava para nenhuma leitura terminar mais (e a imagem ficar verde); o vídeo tem de seguir sem perder amostra.
/// 0 desligado, 1 armado, 2 parado, 3 errando, 4 acabou, 5 relatado.
pub static ESTOL: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
static ESTOL_ATE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static ESTOL_ERROS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static ESTOL_RECV: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// C27.7: o bloco pedido pelo motor em leitura: bloco, janela, bytes já lidos, número do pedido, erros seguidos.
#[derive(Clone, Copy)]
struct Leitura { block: u32, win: u64, got: usize, seq: u32, erros: u8 }
/// C27.7: erros seguidos do pendrive num mesmo bloco antes de responder "não consegui" (cada um espera a volta seguinte).
const ERROS_LEITURA: u8 = 4;

/// C3.180: quanto do bloco pedido pelo motor é lido do pendrive por volta do laço (~14 ms no Surface Go).
const READ_SLICE: usize = 256 * 1024;
/// C22.9: pedaço de leitura do pendrive entre uma conferência do prazo e outra.
const USB_CHUNK: usize = 32 * 1024;

impl Rem {
    /// Lê o próximo pedaço do bloco pedido; quando termina (ou o arquivo acaba), avisa o motor.
    fn serve_read(&mut self, eng: &Engine, usb: &mut Usb, deadline: Option<u64>) {
        let Some(Leitura { block, win, got, seq, erros }) = self.rd else { return };
        let total = fp::IO_BLOCK as usize;
        // SEGURANCA: `win` foi conferido igual a janela de E/S que o motor anunciou, com pelo menos IO_BLOCK bytes
        let dst = unsafe { core::slice::from_raw_parts_mut(win as *mut u8, total) };
        let off = block as u64 * fp::IO_BLOCK;
        let mut n = got;
        // C27.7: teste do pendrive que trava e falha (`ESTOL`)
        if matches!(self.data, Data::Usb { .. }) {
            use core::sync::atomic::Ordering::Relaxed;
            let agora = sys::time_ms();
            match ESTOL.load(Relaxed) {
                1 if block >= 4 => { ESTOL.store(2, Relaxed); ESTOL_ATE.store(agora + 6_000, Relaxed); fer_rt::println!("[vteste] estol: bloco {} do pendrive parado por 6 s", block); return; }
                2 if agora < ESTOL_ATE.load(Relaxed) => return,
                2 | 3 => {
                    ESTOL.store(3, Relaxed);
                    let k = ESTOL_ERROS.fetch_add(1, Relaxed) + 1;
                    if k >= 5 { ESTOL.store(4, Relaxed); ESTOL_RECV.store(self.diag_recv, Relaxed); fer_rt::println!("[vteste] estol: fim (6 s parado e 5 erros de leitura no bloco {})", block); }
                    let erros = erros + 1;
                    if erros >= ERROS_LEITURA { self.rd = None; eng.send(fp::K_READ_DONE, &fp::encode_read_done(block, 0, seq)); }
                    else { self.rd = Some(Leitura { block, win, got, seq, erros }); }
                    return;
                }
                4 if self.diag_recv >= ESTOL_RECV.load(Relaxed) + 50 => { ESTOL.store(5, Relaxed); fer_rt::println!("[vteste] estol: o video seguiu ({} quadros novos do FerMedia depois do estol)", self.diag_recv - ESTOL_RECV.load(Relaxed)); }
                _ => {}
            }
        }
        // C27.7: `Some(true)` = bloco inteiro; `Some(false)` = não deu (erro repetido); `None` = continua na próxima volta.
        // Antes, um erro do pendrive no meio do bloco respondia com o que já tinha sido lido, como se fosse o fim do
        // arquivo: o motor guardava o bloco pela metade e as amostras daquele trecho nunca mais vinham
        let mut erro = false;
        let fim = match &mut self.data {
            Data::Mem(v) => {
                let start = (off as usize).min(v.len());
                let take = (v.len() - start).min(total);
                dst[..take].copy_from_slice(&v[start..start + take]);
                n = take;
                Some(true)
            }
            Data::Usb { len, .. } => {
                let want = (total as u64).min(len.saturating_sub(off)) as usize;
                let end = (got + READ_SLICE).min(want);
                // C22.9: em pedaços de 32 KiB até o prazo da volta (o primeiro sempre vai: a leitura nunca para de andar).
                // Os 256 KiB de uma vez (até ~15 ms no pendrive) passavam da borda do vblank seguinte.
                while n < end {
                    let e = (n + USB_CHUNK).min(end);
                    match usb.u_read_at(&self.path, off + n as u64, &mut dst[n..e]) {
                        // C27.7: o cliente USB está num pedido de outra parte da interface (o som do filme lendo o mesmo
                        // pendrive): não é erro; continua na próxima volta
                        Err(usb::OCUPADO) => break,
                        Ok(0) | Err(_) => { erro = true; break }
                        Ok(k) => n += k,
                    }
                    if deadline.is_some_and(|d| fer_rt::kernel_kit::system_time() >= d) { break; }
                }
                if n >= want { Some(true) } else { None }
            }
            // C22.5: disco do sistema: em pedaços de `READ_SLICE` por volta do laço, como o pendrive
            Data::File(k) => {
                let want = (total as u64).min(mp3core::Source::len(k).saturating_sub(off)) as usize;
                let end = (got + READ_SLICE).min(want);
                if n < end { let r = k.read_direct(off + n as u64, &mut dst[n..end]); if r == 0 { erro = true; } n += r; }
                if n >= want { Some(true) } else { None }
            }
        };
        let erros = if erro { erros + 1 } else { 0 };
        let fim = if fim.is_none() && erros >= ERROS_LEITURA { fer_rt::println!("[fer] video: bloco {} do arquivo nao leu ({} erros seguidos)", block, erros); Some(false) } else { fim };
        match fim {
            Some(ok) => { self.rd = None; eng.send(fp::K_READ_DONE, &fp::encode_read_done(block, if ok { n as u32 } else { 0 }, seq)); }
            None => self.rd = Some(Leitura { block, win, got: n, seq, erros }),
        }
    }
    /// Fechando/trocando de vídeo no meio de uma leitura: o motor não fica esperando.
    fn abort_read(&mut self, eng: &Engine) {
        if let Some(l) = self.rd.take() { eng.send(fp::K_READ_DONE, &fp::encode_read_done(l.block, 0, l.seq)); }
    }
}

/// C22.9: como o laço quer que o quadro seja escolhido nesta volta (vídeo preso ao vblank).
#[derive(Clone, Copy, Debug)]
pub struct Pick {
    /// `false` = esta volta não é a do vblank: o quadro não troca (as mensagens e a decodificação continuam).
    pub now: bool,
    /// Relógio fino do áudio (s), se houver; o do shell vale se ele estiver longe (pulo, pausa).
    pub smooth: Option<f64>,
    /// Somado ao relógio na escolha (s): centra a borda dos quadros entre dois vblanks (cadência estável).
    pub bias: f64,
    /// Adiar a leitura de blocos do pendrive para depois da cópia (`late_work`).
    pub defer_io: bool,
}
impl Default for Pick { fn default() -> Pick { Pick { now: true, smooth: None, bias: 0.0, defer_io: false } } }

#[derive(Default)]
pub struct VideoPlay { cur: Option<Cur>, rem: Option<Rem>, engine: Engine, pick: Pick,
    /// C22.9: o último quadro escolhido nesta volta: (pts, relógio usado na escolha) — para a cadência e o centro da fase.
    pub picked: Option<(f64, f64)>,
    /// C22.9: prazo (µs do sistema) da leitura de blocos do pendrive nesta volta; `None` = a fatia inteira.
    io_deadline: Option<u64> }

impl VideoPlay {
    /// C21: vigia do `media-svc`. Se ele caiu, esquece o motor (o vídeo em andamento para com aviso) e deixa a próxima
    /// reprodução recriá-lo, dentro da regra de recriação do supervisor. Devolve o veredito quando caiu.
    pub fn supervise(&mut self, now: u64) -> Option<fer_core::supervisor::Verdict> {
        let e = &mut self.engine;
        let pid = e.pid?;
        if sys::proc_alive(pid) { return None; }
        e.pid = None;
        e.ep = None;
        e.outbox.borrow_mut().clear();
        crate::ipc::set_media_ep(0);
        let v = e.sup.died(now);
        // a próxima reprodução tenta de novo quando a regra deixar
        e.tried = true;
        Some(v)
    }
    /// C21: chegou a hora de deixar o `media-svc` subir de novo (na próxima reprodução)?
    pub fn supervise_due(&mut self, now: u64) { let e = &mut self.engine; if e.pid.is_none() && e.sup.due(now) { e.tried = false; } }
    /// C21: teste de auto-recuperação: derruba o `media-svc` (termina o processo de fora).
    pub fn crash_test(&mut self) -> bool { match self.engine.pid { Some(p) => sys::terminate(p, 99).is_ok(), None => false } }
}

/// Vista das superfícies compartilhadas (nenhum byte copiado). `None` se o endereço não é da janela compartilhada.
fn shm_view(d: &SurfDesc, va: u64) -> Option<YuvView<'static>> {
    let (base, end) = (fer_rt::abi::SHM_BASE, fer_rt::abi::SHM_BASE + 0x4000_0000);
    if va < base || va.checked_add(d.size as u64)? > end || d.width == 0 || d.height == 0 { return None; }
    let sl = |off: u32, len: usize| -> &'static [u8] { unsafe { core::slice::from_raw_parts((va + off as u64) as *const u8, len) } };
    let (w, h, p) = (d.width as usize, d.height as usize, d.pitch as usize);
    let ch = h.div_ceil(2);
    let y = sl(0, p * h);
    match d.layout {
        Layout::Nv12Linear => Some(YuvView { width: w, height: h, y, y_stride: p, c_stride: p, chroma: Chroma::Nv12 { uv: sl(d.uv_off, p * ch) } }),
        Layout::I420Linear => { let cp = d.c_pitch() as usize; Some(YuvView { width: w, height: h, y, y_stride: p, c_stride: cp, chroma: Chroma::I420 { u: sl(d.uv_off, cp * ch), v: sl(d.v_off, cp * ch) } }) }
        Layout::Nv12TileY => None,
    }
}

impl Engine {
    fn send(&self, kind: u16, p: &[u8]) {
        if self.ep.is_none() { return; }
        let mut q = self.outbox.borrow_mut();
        if q.len() >= 1024 { q.pop_front(); }
        q.push_back((kind, p.into()));
        drop(q);
        self.flush();
    }
    /// Manda o que couber, sem esperar (fila cheia = proxima volta). A ordem das mensagens se mantem.
    fn flush(&self) {
        let Some(ep) = self.ep else { self.outbox.borrow_mut().clear(); return };
        let mut q = self.outbox.borrow_mut();
        while let Some((k, p)) = q.front() {
            // C27: o bloco lido é a RESPOSTA ao `K_READ` do FerMedia (vai pela volta dele, no lugar reservado); o resto
            // são comandos pela ida dele
            let r = if *k == fp::K_READ_DONE { fer_rt::rodovia::responder(ep, *k, p) } else { fer_rt::rodovia::mandar(ep, *k, p) };
            if r < 0 { return; }
            q.pop_front();
        }
    }
    /// Sobe o motor na primeira vez (espera a resposta ao HELLO por até 1,5 s).
    fn ensure(&mut self) -> bool {
        if self.tried { return self.ep.is_some(); }
        self.tried = true;
        let ep = match sys::spawn(PROG_MEDIA, MEDIA_CAPS, 1) {
            Ok((ep, pid)) => { fer_rt::println!("[fer] FerMedia: media-svc lancado (pid {pid}, endpoint {ep})"); self.pid = Some(pid); self.sup.started(pid); ep }
            Err(e) => { fer_rt::println!("[fer] FerMedia: sem media-svc (spawn errno {e}); o video e decodificado na GUI"); return false; }
        };
        crate::ipc::set_media_ep(ep);
        self.ep = Some(ep);
        self.send(fp::K_HELLO, &[]);
        let t0 = sys::time_ms();
        while sys::time_ms().saturating_sub(t0) < 1500 {
            crate::ipc::pump();
            let mut got = None;
            while let Some(m) = crate::ipc::next_media() {
                let (k, p) = crate::ipc::parts(&m);
                if k == fp::K_STATE { got = fp::decode_state(p); }
            }
            if let Some((gpu, io, io_len, text)) = got {
                fer_rt::println!("[fer] FerMedia: motor pronto (GPU {}: {}); janela de E/S {:#x} ({} KiB)", gpu, text, io, io_len >> 10);
                self.io = io; self.io_len = io_len as usize; self.text = text;
                if io == 0 { self.ep = None; return false; }
                return true;
            }
            sys::sleep_ms(1);
        }
        fer_rt::println!("[fer] FerMedia: media-svc nao respondeu; o video e decodificado na GUI");
        self.ep = None;
        false
    }
}

/// Abre os bytes do vídeo: pendrive e disco do sistema aos pedaços (sem limite de tamanho; C22.5: o disco também).
fn open_data(usb: &mut Usb, path: &str) -> Result<Data, String> {
    if usb::is_usb_path(path) {
        let (_, len) = usb.u_stat(path).map_err(|e| alloc::format!("pendrive: erro {e}"))?;
        return Ok(Data::Usb { len, cache: Vec::new(), tick: 0 });
    }
    if let Some(v) = crate::shared::get(path) { return Ok(Data::Mem(v)); }
    // C22.5: aos pedaços, como o pendrive. Antes o arquivo inteiro vinha para a RAM ANTES do primeiro quadro: com o
    // FerOS instalado (vídeos no NextFS do eMMC/SSD) um vídeo de 100 MB levava segundos para começar, tela parada.
    let k = crate::kfile::KFile::open(path).ok_or_else(|| String::from("não consegui abrir o arquivo"))?;
    Ok(Data::File(k))
}

/// Memória livre do heap da GUI agora.
fn heap_free() -> u64 { let (live, _) = fer_rt::rt::heap_stats(); (fer_rt::rt::heap_size() as u64).saturating_sub(live as u64) }

/// O arquivo tem uma faixa de vídeo (mesmo que de um formato que eu não decodifico): então não é "só áudio".
fn has_video_track(s: &mut dyn Source) -> bool {
    match mp3core::mkv::probe(s) {
        Some(m) => m.video().is_some(),
        None => mp3core::mp4::open_video(s).is_some(),
    }
}

impl VideoPlay {
    pub fn new() -> VideoPlay { VideoPlay::default() }
    /// C22.9: como escolher o quadro nesta volta (o laço chama antes de `service`).
    pub fn set_pick(&mut self, p: Pick) { self.pick = p; self.picked = None; }
    pub fn set_io_deadline(&mut self, d: Option<u64>) { self.io_deadline = d; }
    /// C22.9: quadros prontos esperando a vez (diagnóstico do ritmo).
    pub fn ready_len(&self) -> usize { self.rem.as_ref().map_or(0, |r| r.ready.len()) + self.cur.as_ref().map_or(0, |c| c.ready.len()) }
    /// C22.9: trabalho que pode esperar a cópia do quadro: a leitura dos blocos do pendrive pedidos pelo motor.
    pub fn late_work(&mut self, usb: &mut Usb) {
        if let Some(r) = self.rem.as_mut() { r.serve_read(&self.engine, usb, self.io_deadline); }
    }
    pub fn active(&self) -> bool { self.cur.is_some() || self.rem.is_some() }

    /// `decode = false` (C3.123: o laço está em interação e o quadro costuma ser pesado): atende só os comandos
    /// (abrir/pular/fechar) e deixa a decodificação para a próxima volta.
    pub fn service(&mut self, shell: &mut Shell, usb: &mut Usb, decode: bool) {
        self.engine.flush();
        while let Some(cmd) = shell.take_video_cmd() {
            match cmd {
                VideoCmd::Open(path) => {
                    let t_click = sys::time_ms();
                    self.cur = None;
                    if let Some(mut r) = self.rem.take() { r.abort_read(&self.engine); self.engine.send(fp::K_CLOSE, &[]); drop(r); }
                    // C3.126: o FerMedia decodifica; a GUI só serve os bytes e apresenta
                    if self.engine.ensure() {
                        match open_data(usb, &path) {
                            Ok(mut data) => {
                                let len = data.with(usb, &path, |s| s.len());
                                // C22.7: do disco do sistema o motor lê sozinho (a tela não lê bloco nenhum no meio do vídeo);
                                // do pendrive (driver USB na GUI) continua pedindo blocos à GUI
                                let fs = matches!(data, Data::File(_));
                                let src = if fs { fp::Source::Fs } else { fp::Source::Proxy { len } };
                                for part in fp::encode_open(&path, src) { self.engine.send(fp::K_OPEN_PATH, &part); }
                                fer_rt::println!("[fer] FerMedia: abrindo {} ({} bytes) no media-svc, {}", path, len, if fs { "lido direto do disco pelo motor" } else { "blocos servidos pela GUI" });
                                self.rem = Some(Rem { path, data, opened: None, ready: mv::ReadyQueue::new(), last: None, ended: false, plane: Vec::new(), rgb: PlaneWork::default(), diag_recv: 0, diag_refused: 0, diag_last_recv_pts: 0.0, diag_last_shown_pts: 0.0, diag_ms: 0, held: None, ov_on: false, rd: None, seek_guard: None, diag_stale: 0,
                                    plane_pending: false, fail: String::new(), clock_sent: 0, since: t_click, frames: 0, diag_ready_sum: 0 });
                            }
                            Err(e) => { fer_rt::println!("[fer] video: {} -> {}", path, e); shell.video_opened(&path, Err(e)); }
                        }
                        continue;
                    }
                    let r = open_data(usb, &path).and_then(|mut data| {
                        let opened = data.with(usb, &path, |s| mv::open_why(s));
                        match opened {
                            Ok((meta, st)) => {
                                // sem teto de resolução: só a memória que o decodificador vai pedir (nunca derruba a GUI)
                                // C3.124: + os quadros prontos da fila e o último mostrado (teto fixo, I420 = 1,5 byte/pixel)
                                let need = mv::mem_estimate(&meta) + (mv::READY_MAX as u64 + 1) * (meta.width as u64 * meta.height as u64 * 3 / 2);
                                let free = heap_free();
                                if need + HEAP_SPARE > free {
                                    return Err(alloc::format!("vídeo {} de {}×{} precisa de ~{} MB de memória para decodificar; há {} MB livres", meta.codec, meta.width, meta.height, need >> 20, free.saturating_sub(HEAP_SPARE) >> 20));
                                }
                                Ok(Some((meta, data, st)))
                            }
                            // WebM/MKV só com som (comum no YouTube): o player de música toca, a tela diz "só áudio"
                            Err(why) => {
                                let audio = data.with(usb, &path, |s| mp3core::open_audio(s).map(|(m, a)| (m.secs, a.format())));
                                let video_track = data.with(usb, &path, |s| has_video_track(s));
                                match audio {
                                    Some((secs, fmt)) if !video_track => { shell.video_opened(&path, Ok(VideoInfo { width: 0, height: 0, secs, has_audio: true, codec: fmt })); Ok(None) }
                                    _ => Err(why),
                                }
                            }
                        }
                    });
                    match r {
                        Ok(Some((meta, data, mut st))) => {
                            // muito pixel para este processador: modo rápido desde o começo (AV1 pula filtros de quadros sem referência)
                            if meta.width as u64 * meta.height as u64 > 2_100_000 && st.set_fast(true) { fer_rt::println!("[fer] video: acima de 1080p, modo rápido ligado"); }
                            fer_rt::println!("[fer] video: {} {} {} {}x{} {:.1} s {:.1} q/s audio {}", path, meta.container, meta.codec, meta.width, meta.height, meta.secs, meta.fps, meta.has_audio);
                            { let (live, peak) = fer_rt::rt::heap_stats(); fer_rt::println!("[fer] memoria C3.122: heap em uso {} MiB, pico {} MiB, intocado/devolvido {} MiB de {} MiB", live >> 20, peak >> 20, fer_rt::rt::heap_untouched() >> 20, fer_rt::rt::heap_size() >> 20); }
                            shell.video_opened(&path, Ok(VideoInfo { width: meta.width, height: meta.height, secs: meta.secs, has_audio: meta.has_audio, codec: meta.codec }));
                            self.cur = Some(Cur {
                                path, data, st, ready: mv::ReadyQueue::new(), ended: false, last_seek_ms: 0, behind: 0, far: 0,
                                rgb: mv::RgbWorkspace::default(), last: None, plane: Vec::new(), plane_pending: false, diag_plane_ms: 0, diag_plane_frames: 0, diag_ready_sum: 0,
                                diag_decode_ms: 0, diag_rgb_ms: 0, diag_step_ms: 0,
                                diag_decode_samples: 0, diag_frames: 0, t_click, first: false,
                            });
                        }
                        Ok(None) => fer_rt::println!("[fer] video: {} só tem áudio", path),
                        Err(e) => { fer_rt::println!("[fer] video: {} -> {}", path, e); shell.video_opened(&path, Err(e)); }
                    }
                }
                VideoCmd::Seek(t) | VideoCmd::Preview(t) if self.rem.is_some() => {
                    // C3.181: prévia (dedo arrastando a barra): o motor entrega a partir do quadro-chave
                    let preview = matches!(cmd, VideoCmd::Preview(_));
                    let r = self.rem.as_mut().unwrap();
                    self.engine.send(fp::K_SEEK, &fp::encode_seek(t as f64, preview));
                    let eng = &self.engine;
                    r.ready.clear(|f| eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)));
                    r.ended = false;
                    r.seek_guard = Some((t as f64, sys::time_ms()));
                    // o relógio parado no novo ponto vai ao motor logo (não espera os 100 ms)
                    r.clock_sent = 0;
                }
                VideoCmd::Close if self.rem.is_some() => {
                    if let Some(r) = self.rem.as_mut() { r.abort_read(&self.engine); }
                    self.engine.send(fp::K_CLOSE, &[]);
                    self.rem = None;
                }
                VideoCmd::Seek(t) | VideoCmd::Preview(t) => if let Some(c) = self.cur.as_mut() {
                    // C3.181: prévia do arraste começa no quadro-chave (aparece na hora); o pulo exato, no alvo
                    if matches!(cmd, VideoCmd::Preview(_)) { c.st.seek_key(t); } else { c.st.seek(t); }
                    { let st = &mut c.st; c.ready.clear(|f| st.recycle(f)); }
                    c.ended = false;
                    c.last_seek_ms = sys::time_ms();
                    // o quadro de destino aparece mesmo pausado
                        Self::show_next(c, shell, usb, t as f64 + 1e-3, true, false, true);
                },
                VideoCmd::Close => self.cur = None,
            }
        }
        if self.rem.is_some() { self.service_remote(shell, usb); return; }
        if self.engine.ep.is_some() { self.drain_engine(); }
        if self.cur.is_none() { return; }
        // C3.181: parado (pausa, arraste da barra), o quadro do instante parado continua chegando
        let Some((t, live)) = shell.video_clock().map(|t| (t, true)).or_else(|| shell.video_still().map(|t| (t, false))) else { return };
        // C3.124: mesmo sem decodificar nesta volta, o quadro da hora sai da fila de prontos (o vídeo não para).
        // C22.9: preso ao vblank, o quadro só troca na volta do vblank (`pick.now`), pelo relógio fino
        let tp = { let t = t; let live = live; let p = self.pick; let base = t as f64; if !live { base } else { (match p.smooth { Some(s) if (s - base).abs() < 0.25 => s, _ => base }) + p.bias } };
        let select = !live || self.pick.now;
        let c = self.cur.as_mut().unwrap();
        if let Some(pts) = Self::show_next(c, shell, usb, tp, decode, live, select) { self.picked = Some((pts, tp)); }
    }

    /// C3.126: sem vídeo aberto, o que o motor ainda mandar é respondido "vazio" (ele nunca fica esperando um bloco).
    fn drain_engine(&mut self) {
        crate::ipc::pump();
        while let Some(m) = crate::ipc::next_media() {
            let (k, p) = crate::ipc::parts(&m);
            match k {
                fp::K_READ => if let Some((block, _, seq)) = fp::decode_read(p) { self.engine.send(fp::K_READ_DONE, &fp::encode_read_done(block, 0, seq)); },
                fp::K_FRAME => if let Some(f) = fp::Frame::decode(p) { self.engine.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); },
                _ => {}
            }
        }
    }

    /// C3.126: mensagens do FerMedia (blocos pedidos, quadros prontos) e apresentação do quadro da hora.
    fn service_remote(&mut self, shell: &mut Shell, usb: &mut Usb) {
        crate::ipc::pump();
        let eng = &self.engine;
        let io_deadline = self.io_deadline;
        let Some(r) = self.rem.as_mut() else { return };
        let mut failed = false;
        while let Some(m) = crate::ipc::next_media() {
            let (k, p) = crate::ipc::parts(&m);
            match k {
                fp::K_READ => if let Some((block, win, seq)) = fp::decode_read(p) {
                    // bloco do arquivo para a janela compartilhada (só a janela que o motor anunciou). C3.180: lido aos
                    // pedaços, uma fatia por volta do laço (`serve_read`), sem parar a interface
                    if win == eng.io && eng.io_len >= fp::IO_BLOCK as usize {
                        // C27.7: o mesmo bloco pedido de novo (o motor achou que demorou): continua de onde parou, com o
                        // número novo. Antes a leitura era cancelada e recomeçava do zero, e a resposta do cancelamento
                        // era tomada como a do pedido novo
                        let mesmo = r.rd.is_some_and(|l| l.block == block && l.win == win);
                        if mesmo { if let Some(l) = r.rd.as_mut() { l.seq = seq; } }
                        else { r.abort_read(eng); r.rd = Some(Leitura { block, win, got: 0, seq, erros: 0 }); }
                    } else {
                        eng.send(fp::K_READ_DONE, &fp::encode_read_done(block, 0, seq));
                    }
                },
                fp::K_OPENED => if let Some(o) = Opened::decode(p) {
                    let first = r.opened.is_none();
                    r.ready.clear(|f| eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)));
                    if let Some((_, f)) = r.last.take() { eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); }
                    if let Some(f) = r.held.take() { eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); }
                    fer_rt::println!("[fer] FerMedia: {} {}x{} {:.1} s pela {} ({} superficies {:?}); aberto em {} ms", o.codec.name(), o.width, o.height, o.secs, if o.engine == fp::EngineKind::Gpu { "GPU (VDBox)" } else { "CPU (software)" }, o.n, o.desc.layout, sys::time_ms().saturating_sub(r.since));
                    r.opened = Some(o);
                    if first { shell.video_opened(&r.path, Ok(VideoInfo { width: o.width, height: o.height, secs: o.secs, has_audio: o.has_audio, codec: o.codec.name() })); }
                },
                fp::K_FRAME => if let (Some(f), Some(o)) = (fp::Frame::decode(p), r.opened.as_ref()) {
                    let pts = f.pts_us as f64 / 1e6;
                    let stale = r.seek_guard.is_some_and(|(tg, at)| sys::time_ms().saturating_sub(at) < 800 && pts > tg + 1.5);
                    // C27.5: quadro de outra geração de superfícies (arranjo ou vídeo anterior): devolve sem olhar
                    if f.serial != o.serial { r.diag_refused += 1; eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); continue; }
                    if stale { r.diag_stale += 1; eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); }
                    else if shm_view(&o.desc, f.va).is_some() { r.diag_recv += 1; r.diag_last_recv_pts = f.pts_us as f64 / 1e6; r.ready.push(f.pts_us as f64 / 1e6, RFrame { idx: f.idx, gen: f.gen, va: f.va, gtt: f.gtt }); }
                    else { r.diag_refused += 1; eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); }
                },
                fp::K_NOTE => fer_rt::println!("[fer] FerMedia: {}", String::from_utf8_lossy(p)),
                fp::K_FAIL => { r.fail.push_str(&String::from_utf8_lossy(p)); failed = true; }
                fp::K_END => r.ended = true,
                _ => {}
            }
        }
        // C3.180: um pedaço do bloco que o motor pediu (o resto nas proximas voltas). C22.9: na volta do vblank, depois
        // da cópia do quadro (`late_work`): a leitura do pendrive (~14 ms) não atrasa a imagem
        if !self.pick.defer_io { r.serve_read(eng, usb, io_deadline); }
        if failed && r.opened.is_none() {
            // o motor recusou: tenta decodificar aqui (formatos que só a GUI conhece, ou só áudio)
            let r = self.rem.take().unwrap();
            fer_rt::println!("[fer] FerMedia recusou {}: {}; tentando na GUI", r.path, r.fail);
            let (path, why) = (r.path.clone(), r.fail.clone());
            let t_click = r.since;
            let mut data = r.data;
            match data.with(usb, &path, |s| mv::open_why(s)) {
                Ok((meta, st)) => {
                    shell.video_opened(&path, Ok(VideoInfo { width: meta.width, height: meta.height, secs: meta.secs, has_audio: meta.has_audio, codec: meta.codec }));
                    self.cur = Some(Cur { path, data, st, ready: mv::ReadyQueue::new(), ended: false, last_seek_ms: 0, behind: 0, far: 0, rgb: mv::RgbWorkspace::default(), last: None, plane: Vec::new(), plane_pending: false, diag_plane_ms: 0, diag_plane_frames: 0, diag_ready_sum: 0, diag_decode_ms: 0, diag_rgb_ms: 0, diag_step_ms: 0, diag_decode_samples: 0, diag_frames: 0 , t_click, first: false });
                }
                Err(local) => {
                    let audio = data.with(usb, &path, |s| mp3core::open_audio(s).map(|(m, a)| (m.secs, a.format())));
                    let video_track = data.with(usb, &path, |s| has_video_track(s));
                    match audio {
                        Some((secs, fmt)) if !video_track => shell.video_opened(&path, Ok(VideoInfo { width: 0, height: 0, secs, has_audio: true, codec: fmt })),
                        _ => shell.video_opened(&path, Err(if why.contains("HEVC") || why.contains("GPU") { why } else { local })),
                    }
                }
            }
            return;
        }
        let pick = self.pick;
        let Some(r) = self.rem.as_mut() else { return };
        let eng = &self.engine;
        let Some(o) = r.opened else { return };
        // C3.181: tocando, o relógio do som; parado (pausa, arraste da barra), o instante parado: o quadro dele aparece
        let Some((t, live)) = shell.video_clock().map(|t| (t, true)).or_else(|| shell.video_still().map(|t| (t, false))) else { return };
        // relógio de áudio para o motor (ele pula o que já passou), a cada 100 ms; parado no mesmo valor = pausa
        let now = sys::time_ms();
        if now.saturating_sub(r.clock_sent) >= 100 { r.clock_sent = now; eng.send(fp::K_CLOCK, &fp::encode_clock(t as f64, fer_rt::kernel_kit::system_time())); }
        if live && r.ended && r.ready.is_empty() { shell.video_ended(&r.path); return; }
        let Some((path, w, h)) = shell.video_view() else { return };
        if path != r.path { return; }
        // C22.7: o diagnóstico vai para o disco só com o vídeo PARADO (pausa/fim). Gravando a cada 3 s com ele tocando,
        // cada gravação (com a descarga do disco) segurava a tela no meio do vídeo — com o FerOS instalado, um soluço a
        // cada 3 s
        if !live && now.saturating_sub(r.diag_ms) >= 3000 {
            r.diag_ms = now;
            crate::touch::save_text("/downloads/video-diag.txt", &alloc::format!(
                "GUI C3.181 - video pelo FerMedia ({} ms)\narquivo: {}\nmotor: {}  {}x{}  superficies {:?}\nrelogio do player: {:.3} s\nquadros recebidos do motor: {} (recusados {}), ultimo pts recebido {:.3} s\nquadros mostrados: {}, ultimo pts mostrado {:.3} s, fila de prontos {}\nimagem em relacao ao som: {:+.0} ms (positivo = imagem atrasada)\nplano de video direto na tela: {}\nplano de video por hardware (overlay): {}\nquadros de antes de um pulo devolvidos: {}\n",
                now, r.path, if o.engine == fp::EngineKind::Gpu { "GPU (VDBox)" } else { "CPU (software)" }, o.width, o.height, o.desc.layout, t,
                r.diag_recv, r.diag_refused, r.diag_last_recv_pts, r.frames, r.diag_last_shown_pts, r.ready.len(), (t as f64 - r.diag_last_shown_pts) * 1000.0,
                if shell.video_plane().is_some() { "sim" } else { "nao (RGB pelo canvas)" },
                if r.ov_on { "MOSTRANDO (a CPU nao toca nos pixels)" } else if r.last.as_ref().is_some_and(|l| l.1.gtt != 0) { "superficies prontas na GGTT, plano desligado" } else { "desligado (overlay=1 em /config/video.cfg liga)" }, r.diag_stale));
        }
        // C22.9: preso ao vblank, o quadro só troca na volta do vblank, escolhido pelo relógio fino mais o ajuste de fase
        let tp = if !live { t as f64 } else { (match pick.smooth { Some(s) if (s - t as f64).abs() < 0.25 => s, _ => t as f64 }) + pick.bias };
        let show = if !live || pick.now { r.ready.take_due(tp, |f| eng.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen))) } else { None };
        if let Some((pts, _)) = show.as_ref() { self.picked = Some((*pts, tp)); }
        let Some(r) = self.rem.as_mut() else { return };
        let eng = &self.engine;
        if let Some((pts, f)) = show {
            r.frames += 1;
            if r.frames == 1 {
                let reads = if let Data::File(k) = &r.data { alloc::format!("; {} leituras de {} KiB do disco", k.reads, crate::kfile::BLOCK >> 10) } else { String::new() };
                fer_rt::println!("[fer] video: primeiro quadro na tela {} ms depois do clique{}", now.saturating_sub(r.since), reads);
            }
            r.diag_last_shown_pts = pts;
            r.diag_ready_sum += r.ready.len() as u32;
            if shell.video_plane().is_some() {
                shell.video_plane_frame(&r.path, pts as f32);
                r.plane_pending = true;
            } else if let Some(v) = shm_view(&o.desc, f.va) {
                let mut px = shell.video_buffer();
                yuvplane::view_to_rgb(&v, w, h, &mut px, &mut r.rgb);
                shell.video_frame(&r.path, pts as f32, w, h, px);
            }
            if let Some((_, old)) = r.last.replace((pts, f)) {
                // C3.177: no plano por hardware, o quadro anterior ainda pode estar sendo varrido ate o vblank: segura um
                let old = if r.ov_on { r.held.replace(old) } else { Some(old) };
                if let Some(old) = old { eng.send(fp::K_RELEASE, &fp::encode_release(old.idx, old.gen)); }
            }
            if r.frames % 120 == 0 {
                fer_rt::println!("[fer] FerMedia C3.126: {} quadros apresentados (a GUI nao decodifica); fila de prontos {:.1} em media", r.frames, r.diag_ready_sum as f32 / 120.0);
                r.diag_ready_sum = 0;
            }
        }
    }

    /// C3.121: o shell recusou o plano (algo cobre o vídeo) e precisa do quadro atual em RGB. Converte o último quadro
    /// mostrado no tamanho do player e entrega. `true` se entregou (a GUI redesenha antes de apresentar).
    pub fn provide_rgb(&mut self, shell: &mut Shell) -> bool {
        if let Some(r) = self.rem.as_mut() {
            let (Some(o), Some((pts, f))) = (r.opened, r.last) else { return false };
            let Some((path, w, h)) = shell.video_view() else { return false };
            let Some(v) = shm_view(&o.desc, f.va) else { return false };
            if path != r.path { return false; }
            let mut px = shell.video_buffer();
            yuvplane::view_to_rgb(&v, w, h, &mut px, &mut r.rgb);
            shell.video_frame(&r.path, pts as f32, w, h, px);
            return true;
        }
        let Some(c) = self.cur.as_mut() else { return false };
        let Some((pts, f)) = c.last.as_ref() else { return false };
        let Some((path, w, h)) = shell.video_view() else { return false };
        if path != c.path { return false; }
        let mut px = shell.video_buffer();
        mv::to_rgb_with_workspace(f, w, h, &mut px, &mut c.rgb);
        shell.video_frame(&c.path, *pts as f32, w, h, px);
        true
    }
    /// Chegou quadro novo para o plano e ele ainda não foi escrito?
    /// C3.177: tem vídeo pelo FerMedia (o único caminho que pode ir ao plano por hardware)?
    pub fn remote(&self) -> bool { self.rem.is_some() }
    pub fn plane_pending(&self) -> bool {
        self.cur.as_ref().is_some_and(|c| c.plane_pending && c.last.is_some()) || self.rem.as_ref().is_some_and(|r| r.plane_pending && r.last.is_some())
    }
    /// C3.121: escreve o último quadro direto no retângulo FÍSICO `rect` do framebuffer (escala + BT.601 + brilho + ordem
    /// de cor numa passada). Só se há quadro novo, ou `force` (a interface acabou de passar por cima do retângulo).
    /// C3.177: o quadro atual pode ir ao plano de vídeo por hardware? `(endereço GGTT, superfície)` se há quadro novo
    /// (ou `force`) e ele está mapeado na GGTT em NV12 linear.
    pub fn overlay_frame(&self, force: bool) -> Option<(u32, gpucore::overlay::Src)> {
        let r = self.rem.as_ref()?;
        if !(r.plane_pending || force) { return None; }
        let (o, (_, f)) = (r.opened.as_ref()?, r.last.as_ref()?);
        if f.gtt == 0 || o.desc.layout != Layout::Nv12Linear { return None; }
        Some((f.gtt, gpucore::overlay::Src { width: o.desc.width, height: o.desc.height, pitch: o.desc.pitch, uv_off: o.desc.uv_off }))
    }
    /// C3.177: o quadro atual foi ao plano por hardware (ou o plano desligou: `on = false` devolve o quadro segurado).
    pub fn overlay_shown(&mut self, on: bool) {
        let Some(r) = self.rem.as_mut() else { return };
        if on { r.plane_pending = false; }
        if r.ov_on && !on { if let Some(f) = r.held.take() { self.engine.send(fp::K_RELEASE, &fp::encode_release(f.idx, f.gen)); } }
        r.ov_on = on;
    }
    pub fn blit_plane(&mut self, dst: &mut [u32], pitch_px: usize, rect: (usize, usize, usize, usize), fmt: FbFormat, force: bool) -> bool {
        if let Some(r) = self.rem.as_mut() {
            if !(r.plane_pending || force) { return false; }
            let (Some(o), Some((_, f))) = (r.opened, r.last) else { return false };
            let Some(v) = shm_view(&o.desc, f.va) else { return false };
            r.plane_pending = false;
            return blit_par(&v, dst, pitch_px, rect, fmt, &mut r.plane) > 0;
        }
        let Some(c) = self.cur.as_mut() else { return false };
        if !(c.plane_pending || force) { return false; }
        let Some((_, f)) = c.last.as_ref() else { return false };
        let t0 = sys::time_ms();
        let n = blit_par(&YuvView::i420(f), dst, pitch_px, rect, fmt, &mut c.plane);
        c.plane_pending = false;
        c.diag_plane_ms = c.diag_plane_ms.saturating_add(sys::time_ms().saturating_sub(t0));
        c.diag_plane_frames = c.diag_plane_frames.saturating_add(1);
        n > 0
    }

    /// C3.124: adianta UM quadro (se `decode` e a fila de prontos tem espaço) e mostra o quadro pronto do instante `t`.
    /// Decodificar e mostrar ficam separados: a interface só compõe quadros que já estavam prontos.
    /// C3.181: `live = false` com o vídeo parado em `t` (pausa, arraste da barra): mostra o quadro de `t` sem
    /// declarar fim nem saltar para alcançar o som.
    fn show_next(c: &mut Cur, shell: &mut Shell, usb: &mut Usb, t: f64, decode: bool, live: bool, select: bool) -> Option<f64> {
        if live && c.ended && c.ready.is_empty() { shell.video_ended(&c.path); return None; }
        let Some((path, w, h)) = shell.video_view() else { return None };
        if path != c.path { return None; }
        let mut picked = None;
        // C3.114: um único passo de demux/decodificação por chamada.
        // Isso limita o trabalho consecutivo no laço da GUI e mantém a fila de saída curta.
        c.st.set_late(t);
        if decode && !c.ended && c.ready.wants_more() {
            let step_t0 = sys::time_ms();
            let (frame, codec_ms, finished) = {
                let st = &mut c.st;
                c.data.with(usb, &c.path, |s| st.next_frame_step(s, || sys::time_ms()))
            };
            c.diag_decode_ms = c.diag_decode_ms.saturating_add(codec_ms);
            c.diag_step_ms = c.diag_step_ms.saturating_add(sys::time_ms().saturating_sub(step_t0));
            c.diag_decode_samples = c.diag_decode_samples.saturating_add(1);
            c.ended = finished;
            if let Some((pts, f)) = frame { c.ready.push(pts, f); }
        }
        let show = if select { let st = &mut c.st; c.ready.take_due(t, |f| st.recycle(f)) } else { None };
        if let Some((pts, f)) = show {
            picked = Some(pts);
            // atrasado mais de 150 ms por várias voltas seguidas: modo rápido (AV1 pula os filtros dos quadros que
            // ninguém usa de referência; imagem quase igual, bem mais leve)
            if live && t - pts > 0.15 { c.behind += 1; } else { c.behind = 0; }
            if c.behind == 8 && c.st.set_fast(true) { fer_rt::println!("[fer] video: atrasado, modo rápido ligado"); }
            c.diag_frames = c.diag_frames.saturating_add(1);
            if !c.first {
                c.first = true;
                let reads = if let Data::File(k) = &c.data { alloc::format!("; {} leituras de {} KiB do disco", k.reads, crate::kfile::BLOCK >> 10) } else { String::new() };
                fer_rt::println!("[fer] video: primeiro quadro na tela {} ms depois do clique (decodificado na GUI){}", sys::time_ms().saturating_sub(c.t_click), reads);
            }
            c.diag_ready_sum = c.diag_ready_sum.saturating_add(c.ready.len() as u32);
            if shell.video_plane().is_some() {
                // C3.121: plano ativo — nada de RGB nem de canvas: o quadro fica guardado e a GUI o escreve direto no
                // framebuffer (`blit_plane`), numa passada. O shell so redesenha a interface quando o segundo muda.
                shell.video_plane_frame(&c.path, pts as f32);
                c.plane_pending = true;
            } else {
                // C3.108: converte nos pixels do quadro anterior (o shell os devolve): sem alocar nem copiar 7 MB por quadro
                let mut px = shell.video_buffer();
                let rgb_t0 = sys::time_ms();
                mv::to_rgb_with_workspace(&f, w, h, &mut px, &mut c.rgb);
                c.diag_rgb_ms = c.diag_rgb_ms.saturating_add(sys::time_ms().saturating_sub(rgb_t0));
                shell.video_frame(&c.path, pts as f32, w, h, px);
            }
            if c.diag_frames >= 30 {
                fer_rt::println!("[fer] video C3.114: 30 quadros exibidos; codec={} ms/{} amostras ({:.2} ms/amostra), passo_total={} ms, RGB={} ms ({:.2} ms/quadro); pulados={}",
                    c.diag_decode_ms, c.diag_decode_samples.max(1),
                    c.diag_decode_ms as f32 / c.diag_decode_samples.max(1) as f32,
                    c.diag_step_ms, c.diag_rgb_ms,
                    c.diag_rgb_ms as f32 / c.diag_frames as f32,
                    c.st.skipped);
                fer_rt::println!("[fer] video C3.121: {} escritas diretas no plano (framebuffer) em {} ms ({:.2} ms cada); quadros fora do plano foram em RGB pelo canvas",
                    c.diag_plane_frames, c.diag_plane_ms, c.diag_plane_ms as f32 / c.diag_plane_frames.max(1) as f32);
                c.diag_decode_ms = 0; c.diag_rgb_ms = 0; c.diag_step_ms = 0;
                fer_rt::println!("[fer] video C3.124: fila de prontos com {:.1} quadro(s) adiantado(s) em media (teto {}); quadros pulados ate agora {}",
                    c.diag_ready_sum as f32 / c.diag_frames.max(1) as f32, mv::READY_MAX, c.st.skipped);
                c.diag_decode_samples = 0; c.diag_frames = 0; c.diag_plane_ms = 0; c.diag_plane_frames = 0; c.diag_ready_sum = 0;
            }
            // o quadro mostrado fica guardado (o anterior volta ao decodificador)
            if let Some((_, old)) = c.last.replace((pts, f)) { c.st.recycle(old); }
            // mais de 1 s atrás por 4 voltas: salta para o último quadro-chave que já devia estar na tela (o som segue)
            if live && t - pts > 1.0 { c.far += 1; } else { c.far = 0; }
            if c.far >= 4 && c.st.catch_up(t) {
                c.far = 0;
                { let st = &mut c.st; c.ready.clear(|f| st.recycle(f)); }
                fer_rt::println!("[fer] video: {:.1} s atrasado, saltou para o quadro-chave ({} quadros pulados até agora)", t - pts, c.st.skipped);
            }
        }
        if live && c.ended && c.ready.is_empty() { shell.video_ended(&c.path); }
        picked
    }
}
