//! C22: **cliente do `usb-svc`**. O driver USB (xHCI, hubs, pendrives e os sistemas de arquivos deles) saiu da
//! interface e roda em processo próprio (`system/services/usb-svc`). Esta é a mesma interface de antes (`u_list`,
//! `u_read`...), agora feita de pedidos ao serviço: os dados vão por uma área compartilhada (`fer_rt::svc`).
//!
//! Se o serviço travar, o pedido vence o prazo e volta "erro de E/S"; se cair, a vigia (`update`) o recria com a regra
//! do supervisor. Em nenhum dos casos a interface trava ou cai junto.
use alloc::string::String;
use alloc::vec::Vec;
use fatcore::Block;
use fer_core::supervisor::{Supervised, Verdict};
use fer_rt::svc::{CallErr, Client};
use fer_rt::svc_protocol::{self as sp, usb::*, Rsp};
use fer_rt::{println, sys};

/// Número do programa no catálogo do kernel (`kernel/src/runtime/process.rs::PROG_USB`).
pub const PROG_USB: u32 = 25;
/// FS (diagnóstico em /downloads) | IPC | PCI | DMA (só o controlador xHCI da lista do kernel).
pub const USB_CAPS: u32 = 1 | 2 | 128 | 256;
/// Prazo de um pedido. Um pendrive lento pode demorar segundos (o driver espera e tenta de novo); travado de vez,
/// a cópia recebe erro em vez de esperar para sempre.
const TIMEOUT_MS: u64 = 25_000;
/// Prazo para o serviço ligar o controlador e dizer "subi".
const HELLO_MS: u64 = 8_000;
/// Maior pedaço por pedido (cabe na área compartilhada).
const CHUNK: usize = sp::AREA_DATA;

pub fn is_usb_path(p: &str) -> bool { p == "/usb" || p.starts_with("/usb/") }

pub struct Usb {
    cli: Option<Client>,
    pub sup: Supervised,
    vols: Vec<String>,
    inst: Vec<(u8, String, u64, bool)>,
    diag: Vec<String>,
    pub status: String,
    /// C27.7: um pedido em andamento (ver [`OCUPADO`]).
    em_uso: bool,
    /// o serviço avisou que as unidades mudaram: perguntar já
    hint: bool,
    last_poll: u64,
    /// houve gravação desde o último `sync`
    dirty: bool,
    /// `fer.test.crash=usb`: derrubar o serviço de propósito neste instante (ms)
    pub crash_at: u64,
    /// teste: a cada pendrive montado, lista a raiz e lê o `LEIAME.TXT` pelo serviço (prova o caminho inteiro)
    pub selftest: bool,
}

fn err_of(e: CallErr) -> i64 { match e { CallErr::Timeout => 110, _ => 5 } }

/// C27.7: o cliente do serviço já está num pedido (uma tarefa de fundo esperando a resposta cede a vez à tela, e a tela
/// pediu outra coisa). Não é erro do pendrive: é "tente na próxima volta". Até a C27.6 isso voltava como erro de E/S, e
/// a leitura de um bloco do vídeo enquanto o som do filme lia o mesmo pendrive terminava pela metade (as amostras
/// daquele trecho nunca mais vinham: o borrão verde do Surface Go).
pub const OCUPADO: i64 = 16;

impl Usb {
    pub fn new() -> Usb {
        Usb { cli: None, sup: Supervised::new("usb-svc"), vols: Vec::new(), inst: Vec::new(), diag: Vec::new(),
              status: "usb: ainda nao iniciado".into(), em_uso: false, hint: false, last_poll: 0, dirty: false, crash_at: 0, selftest: false }
    }

    /// Mensagens do serviço que não são respostas (estado e avisos).
    fn absorb(&mut self, m: &[u8; 72]) -> Option<Rsp> {
        let (k, p) = crate::ipc::parts(m);
        match k {
            sp::K_RSP => Rsp::decode(p),
            sp::K_EVENT => { self.hint = true; None }
            sp::K_HELLO => { self.status = String::from_utf8_lossy(p).into_owned(); None }
            _ => None,
        }
    }

    fn call(&mut self, op: u16, a: u64, b: u64, input: &[u8]) -> Result<(i64, Vec<u8>), i64> {
        // volátil: quem lê pode ser a volta da tela enquanto a tarefa que escreveu está suspensa no meio do pedido
        if unsafe { core::ptr::read_volatile(&self.em_uso) } { return Err(OCUPADO); }
        let mut cli = self.cli.take().ok_or(5i64)?;
        unsafe { core::ptr::write_volatile(&mut self.em_uso, true) };
        let me = self as *mut Usb;
        let r = cli.call(op, a, b, input, TIMEOUT_MS,
            // SEGURANCA: a interface tem um fio só; `self` não é tocado por mais ninguém durante a chamada
            &mut || { crate::ipc::pump(); while let Some(m) = crate::ipc::next_usb() { if let Some(r) = unsafe { (*me).absorb(&m) } { return Some(r); } } None },
            &mut || crate::jobs::pause_reply());
        unsafe { core::ptr::write_volatile(&mut self.em_uso, false) };
        let out = match &r { Ok((_, n)) => cli.data()[..*n].to_vec(), Err(_) => Vec::new() };
        if let Err(e) = r { println!("[usb] pedido {} sem resposta do usb-svc: {:?}", op, e); }
        self.cli = Some(cli);
        r.map(|(res, _)| (res, out)).map_err(err_of)
    }
    fn path_call(&mut self, op: u16, path: &str, a: u64, b: u64) -> Result<(i64, Vec<u8>), i64> {
        let (res, d) = self.call(op, a, b, path.as_bytes())?;
        if res < 0 { Err(-res) } else { Ok((res, d)) }
    }

    /// Lança o serviço (num trabalho de fundo da interface: pode esperar o "subi" sem parar a tela).
    pub fn start(&mut self) -> String {
        match sys::spawn(PROG_USB, USB_CAPS, fer_rt::app_protocol::TO_PARENT) {
            Ok((ep, pid)) => {
                crate::ipc::set_usb_ep(ep);
                self.sup.started(pid);
                match Client::attach(ep, pid, "fer:gui:usb") {
                    Ok(c) => self.cli = Some(c),
                    Err(e) => { self.status = alloc::format!("usb: area compartilhada recusada ({:?})", e); return self.status.clone(); }
                }
                println!("[fer] usb-svc lancado (pid {}, endpoint {}): driver USB fora da interface", pid, ep);
                let t0 = sys::time_ms();
                self.status = String::new();
                while self.status.is_empty() && sys::time_ms().saturating_sub(t0) < HELLO_MS {
                    crate::ipc::pump();
                    while let Some(m) = crate::ipc::next_usb() { let _ = self.absorb(&m); }
                    if !sys::proc_alive(pid) { self.status = "usb: o usb-svc caiu ao ligar o controlador".into(); break; }
                    crate::jobs::pause(5);
                }
                if self.status.is_empty() { self.status = "usb: o usb-svc nao respondeu a tempo".into(); }
                self.hint = true;
                alloc::format!("{} (usb-svc pid {}, {} ms)", self.status, pid, sys::time_ms().saturating_sub(t0))
            }
            Err(e) => { self.status = alloc::format!("usb: sem usb-svc (spawn errno {})", e); self.status.clone() }
        }
    }

    /// A cada ~200 ms (num trabalho de fundo): vigia o serviço e pergunta se as unidades mudaram.
    /// Devolve `true` se a lista de volumes mudou.
    pub fn update(&mut self, now: u64) -> bool {
        // vigia: caiu? (pids não se repetem)
        if let Some(pid) = self.sup.pid {
            if !sys::proc_alive(pid) {
                self.cli = None;
                crate::ipc::set_usb_ep(0);
                let v = self.sup.died(now);
                match v {
                    Verdict::Scheduled { at_ms } => println!("[supervisor] usb-svc caiu; recriando em {} ms", at_ms.saturating_sub(now)),
                    Verdict::Cooling { until_ms } => println!("[supervisor] usb-svc caiu varias vezes seguidas; nova tentativa em {} s", until_ms.saturating_sub(now) / 1000),
                    Verdict::GaveUp => println!("[supervisor] usb-svc caiu demais desde o boot; desisti"),
                    Verdict::Fine => {}
                }
                let had = !self.vols.is_empty();
                self.vols.clear(); self.inst.clear();
                self.status = "usb: o driver caiu; recriando".into();
                return had;
            }
        }
        if self.sup.pid.is_none() {
            if self.sup.due(now) && self.sup.verdict() != Verdict::GaveUp {
                let fell = self.sup.fell_at;
                let m = self.start();
                if self.cli.is_some() { println!("[supervisor] usb-svc recriado em {} ms depois da queda ({}a vez): {}", sys::time_ms().saturating_sub(fell), self.sup.restarts, m); }
            }
            return false;
        }
        if self.crash_at != 0 && now >= self.crash_at {
            self.crash_at = 0;
            if let Some(c) = self.cli.as_ref() { println!("[supervisor] teste: derrubando o usb-svc de proposito"); let _ = sys::send(c.ep, sp::K_CRASH_TEST, &[]); }
        }
        crate::ipc::pump();
        while let Some(m) = crate::ipc::next_usb() { let _ = self.absorb(&m); }
        if !self.hint && now.saturating_sub(self.last_poll) < 1000 { return false; }
        self.last_poll = now;
        self.hint = false;
        let Ok((changed, snap)) = self.call(OP_POLL, 0, 0, &[]) else { return false };
        let before = self.vols.clone();
        self.vols.clear(); self.inst.clear(); self.diag.clear();
        for l in String::from_utf8_lossy(&snap).lines() {
            let mut f = l.split('\t');
            match f.next() {
                Some("V") => if let Some(n) = f.next() { self.vols.push(n.into()); },
                Some("I") => {
                    let (s, b, live) = (f.next().and_then(|x| x.parse().ok()), f.next().and_then(|x| x.parse().ok()), f.next() == Some("1"));
                    if let (Some(s), Some(b)) = (s, b) { self.inst.push((s, f.next().unwrap_or("").into(), b, live)); }
                }
                Some("D") => self.diag.push(f.collect::<Vec<_>>().join("\t")),
                Some("S") => self.status = f.collect::<Vec<_>>().join("\t"),
                _ => {}
            }
        }
        let moved = changed != 0 || before != self.vols;
        if moved { println!("[fer] pendrives: {:?}", self.vols); }
        if self.selftest && moved {
            if let Some(v) = self.vols.first().cloned() {
                let root = alloc::format!("/usb/{}", v);
                let list = self.u_list(&root);
                let mut b = [0u8; 40];
                let read = self.u_read_at(&alloc::format!("{}/LEIAME.TXT", root), 0, &mut b);
                println!("[fer] teste usb: {} -> {}; LEIAME.TXT -> {}", root,
                    match &list { Ok(e) => alloc::format!("{} entradas", e.len()), Err(e) => alloc::format!("erro {}", e) },
                    match read { Ok(n) => alloc::format!("{} bytes '{}'", n, String::from_utf8_lossy(&b[..n]).trim()), Err(e) => alloc::format!("erro {}", e) });
                // gravação pelo serviço: cria, grava 300 KiB (mais de um pedido), fecha, sincroniza e lê de volta
                let path = alloc::format!("{}/GRAVADO.BIN", root);
                let data: Vec<u8> = (0..300 * 1024u32).map(|i| (i % 251) as u8).collect();
                let wrote = self.u_open_write(&path).and_then(|h| { let r = self.u_write(h, &data); self.u_close(h); r });
                self.sync();
                let mut back = alloc::vec![0u8; data.len()];
                let mut got = 0;
                while got < back.len() { match self.u_read_at(&path, got as u64, &mut back[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n } }
                println!("[fer] teste usb: gravou {:?} bytes em {}; leu de volta {} bytes, {}", wrote, path, got, if got == data.len() && back == data { "IGUAIS" } else { "DIFERENTES" });
            }
        }
        moved
    }

    pub fn diag_tail(&self) -> Vec<String> {
        let mut v = self.diag.clone();
        v.push(alloc::format!("driver USB em processo proprio (usb-svc): recriado {} vez(es); pedidos sem resposta {}", self.sup.restarts, self.cli.as_ref().map_or(0, |c| c.timeouts)));
        v
    }

    pub fn eject(&mut self, vol: &str) -> Result<String, String> {
        match self.call(OP_EJECT, 0, 0, vol.as_bytes()) {
            Ok((0, d)) => { self.vols.retain(|v| !v.eq_ignore_ascii_case(vol)); self.hint = true; Ok(String::from_utf8_lossy(&d).into_owned()) }
            Ok((_, d)) => Err(String::from_utf8_lossy(&d).into_owned()),
            Err(_) => Err("o driver USB não respondeu; NÃO remova ainda".into()),
        }
    }

    pub fn installer_drives(&self) -> Vec<(u8, String, u64, bool)> { self.inst.clone() }

    /// O pendrive inteiro como dispositivo de blocos (para o Instalador), pelo tempo de `f`.
    pub fn with_block(&mut self, slot: u8, f: &mut dyn FnMut(&mut dyn Block)) -> bool {
        let Some(&(_, _, blocks, _)) = self.inst.iter().find(|d| d.0 == slot) else { return false };
        if self.cli.is_none() { return false; }
        let mut rb = RemoteBlock { usb: self, slot, blocks };
        f(&mut rb);
        true
    }

    pub fn volume_names(&self) -> Vec<String> { self.vols.clone() }

    pub fn u_list(&mut self, path: &str) -> Result<Vec<fer_core::shell::FsEntry>, i64> {
        if path.trim_end_matches('/') == "/usb" {
            return Ok(self.vols.iter().map(|n| fer_core::shell::FsEntry { name: n.clone(), dir: true, size: 0 }).collect());
        }
        let (_, d) = self.path_call(OP_LIST, path, 0, 0)?;
        Ok(sp::entries(&d).into_iter().map(|(name, dir, size)| fer_core::shell::FsEntry { name, dir, size }).collect())
    }
    pub fn u_stat(&mut self, path: &str) -> Result<(bool, u64), i64> {
        let (_, d) = self.path_call(OP_STAT, path, 0, 0)?;
        if d.len() < 9 { return Err(5); }
        Ok((d[0] != 0, u64::from_le_bytes(d[1..9].try_into().unwrap_or([0; 8]))))
    }
    pub fn u_open_read(&mut self, path: &str) -> Result<u64, i64> { self.path_call(OP_OPEN_R, path, 0, 0).map(|(h, _)| h as u64) }
    pub fn u_open_write(&mut self, path: &str) -> Result<u64, i64> { self.dirty = true; self.path_call(OP_OPEN_W, path, 0, 0).map(|(h, _)| h as u64) }
    pub fn u_read(&mut self, h: u64, buf: &mut [u8]) -> Result<usize, i64> {
        let want = buf.len().min(CHUNK);
        let (res, d) = self.call(OP_READ, h, want as u64, &[])?;
        if res < 0 { return Err(-res); }
        let n = d.len().min(want);
        buf[..n].copy_from_slice(&d[..n]);
        Ok(n)
    }
    pub fn u_read_at(&mut self, path: &str, off: u64, buf: &mut [u8]) -> Result<usize, i64> {
        let want = buf.len().min(CHUNK);
        let (_, d) = self.path_call(OP_READ_AT, path, off, want as u64)?;
        let n = d.len().min(want);
        buf[..n].copy_from_slice(&d[..n]);
        Ok(n)
    }
    pub fn u_write(&mut self, h: u64, buf: &[u8]) -> Result<usize, i64> {
        self.dirty = true;
        let mut done = 0;
        while done < buf.len() {
            let take = (buf.len() - done).min(CHUNK);
            let (res, _) = self.call(OP_WRITE, h, 0, &buf[done..done + take])?;
            if res < 0 { return if done > 0 { Ok(done) } else { Err(-res) }; }
            done += res as usize;
            if (res as usize) < take { break; }
        }
        Ok(done)
    }
    pub fn u_close(&mut self, h: u64) { let _ = self.call(OP_CLOSE, h, 0, &[]); }
    pub fn u_mkdir(&mut self, path: &str) -> Result<(), i64> { self.dirty = true; self.path_call(OP_MKDIR, path, 0, 0).map(|_| ()) }
    pub fn u_unlink(&mut self, path: &str) -> Result<(), i64> { self.dirty = true; self.path_call(OP_UNLINK, path, 0, 0).map(|_| ()) }
    pub fn u_rmdir(&mut self, path: &str) -> Result<(), i64> { self.dirty = true; self.path_call(OP_RMDIR, path, 0, 0).map(|_| ()) }
    /// Termina a escrita pendente (marca de volume limpo dos FATs) depois de uma cópia.
    pub fn sync(&mut self) {
        if !self.dirty || self.cli.is_none() { return; }
        self.dirty = false;
        let _ = self.call(OP_SYNC, 0, 0, &[]);
    }
}

/// O pendrive inteiro, pelo serviço (setores de 512 bytes, LBAs absolutos).
struct RemoteBlock<'a> { usb: &'a mut Usb, slot: u8, blocks: u64 }
impl Block for RemoteBlock<'_> {
    fn block_size(&self) -> u32 { 512 }
    fn blocks(&self) -> u64 { self.blocks }
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
        let per = (CHUNK / 512) as u32;
        let mut done = 0u32;
        while done < count {
            let n = (count - done).min(per);
            let (res, d) = self.usb.call(OP_BLK_READ, lba + done as u64, (self.slot as u64) << 32 | n as u64, &[]).map_err(|e| alloc::format!("usb-svc: erro {}", e))?;
            if res < 0 || d.len() < n as usize * 512 { return Err(alloc::format!("leitura do pendrive falhou ({})", res)); }
            out.extend_from_slice(&d[..n as usize * 512]);
            done += n;
        }
        Ok(())
    }
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String> {
        for (k, c) in data.chunks(CHUNK).enumerate() {
            let (res, _) = self.usb.call(OP_BLK_WRITE, lba + (k * CHUNK / 512) as u64, self.slot as u64, c).map_err(|e| alloc::format!("usb-svc: erro {}", e))?;
            if res < 0 { return Err(alloc::format!("gravacao no pendrive falhou ({})", res)); }
        }
        Ok(())
    }
}
