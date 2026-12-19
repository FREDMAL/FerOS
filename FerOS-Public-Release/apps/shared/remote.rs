//! **Código comum dos apps em processo próprio** (C3.187: Imagens e Vídeos). Incluído com `#[path]` por cada binário.
//!
//! * a partida: espera a configuração da interface (e aprende o endpoint dela), aloca a superfície (quadro + caixa de
//!   correio no fim) e a publica;
//! * a caixa de correio (`Rpc`): pedidos de pendrive e de controle para a interface, um de cada vez, sempre
//!   respondendo ao pulso enquanto espera;
//! * ler pastas e arquivos do sistema direto e dos pendrives pela interface.
#![allow(dead_code)]
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use fer_core::filesproto::{self as fp, Op};
use fer_core::shell::FsEntry;
use fer_core::webproto::{FromApp, ToApp, MAX_SIDE};
use fer_rt::{app_protocol, println, sys};

/// C3.189: o app nunca disputa o processador de igual para igual com a interface: prioridade 5 visível, 1 escondido
/// (a interface fica com 15, mais o empurrão do toque). Os pesos do escalonador dão a ela uns 9 vezes mais tempo que um app visível e uns 28 vezes mais que um escondido.
pub fn prio(visible: bool) { let _ = fer_rt::kernel_kit::set_thread_priority(0, if visible { 5 } else { 1 }); }
/// C3.189: no máximo um quadro a cada 16 ms (antes desenhava e avisava a cada volta: a interface copiava dezenas de
/// quadros por volta). C3.190: escondido e sem trabalho, o app fica pausado (espera mensagem no kernel).
pub const FRAME_MS: u64 = 16;

/// Esperando a interface responder um pedido (ela faz os de pendrive como tarefa de USB).
pub const CALL_WAIT_MS: u64 = 20_000;

pub fn parent() -> u32 { app_protocol::parent_endpoint() }
/// C27: comando do app à interface, pela IDA dela (os eventos dela vêm pela nossa volta). A ida da interface só tem
/// os comandos dos apps (os eventos dos serviços foram para a volta dela), então cheia é raro: tenta por até 50 ms.
pub fn send(to: u32, kind: u16, p: &[u8]) -> bool {
    for _ in 0..50 { if fer_rt::rodovia::mandar(to, kind, p) >= 0 { return true; } sys::sleep_ms(1); }
    false
}
pub fn to_parent(m: &FromApp) { let (k, p) = m.encode(); let _ = send(parent(), k, &p); }
/// `(de quem, tipo, conteúdo)` de uma mensagem recebida.
pub fn parts(m: &[u8; 72]) -> (u32, u16, &[u8]) {
    let (k, len) = (u16::from_le_bytes([m[4], m[5]]), (m[6] as usize).min(64));
    (u32::from_le_bytes([m[0], m[1], m[2], m[3]]), k, &m[8..8 + len])
}

/// Pasta do sistema (os registros de 64 bytes do `readdir`).
pub fn list_dir(path: &str) -> Result<Vec<FsEntry>, i64> {
    let mut out = Vec::new();
    let mut raw = [[0u8; 64]; 32];
    let mut start = 0u64;
    loop {
        let n = sys::readdir(path, &mut raw, start);
        if n < 0 { return Err(-n); }
        if n == 0 { break; }
        for b in &raw[..n as usize] {
            let len = (b[5] as usize).min(56);
            let name = String::from(core::str::from_utf8(&b[8..8 + len]).unwrap_or("?"));
            if name == "." || name == ".." || out.len() >= 256 { continue; }
            let dir = b[4] == 2;
            let size = if dir { 0 } else {
                let full = if path == "/" { alloc::format!("/{}", name) } else { alloc::format!("{}/{}", path, name) };
                sys::stat(&full).map(|(_, s)| s).unwrap_or(0)
            };
            out.push(FsEntry { name, dir, size });
        }
        start += n as u64;
        if out.len() >= 256 { break; }
    }
    Ok(out)
}
/// Até `max` bytes de um arquivo do sistema (o kernel lê em sequência). `None` = não deu (ou sem memória).
pub fn read_file(path: &str, max: usize) -> Option<Vec<u8>> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut out: Vec<u8> = Vec::new();
    if let Ok((_, len)) = sys::stat(path) { if out.try_reserve_exact((len as usize).min(max)).is_err() { sys::close(fd as u64); return None; } }
    let mut buf = alloc::vec![0u8; 128 * 1024];
    let mut ok = true;
    while out.len() < max {
        let n = sys::read(fd as u64, &mut buf);
        if n <= 0 { break; }
        let n = (n as usize).min(max - out.len());
        if out.try_reserve(n).is_err() { ok = false; break; }
        out.extend_from_slice(&buf[..n]);
    }
    sys::close(fd as u64);
    ok.then_some(out)
}
pub fn write_file(path: &str, b: &[u8]) {
    let _ = sys::mkdir("/downloads");
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { return; }
    let mut off = 0;
    while off < b.len() { let n = sys::write(fd as u64, &b[off..(off + 64 * 1024).min(b.len())]); if n <= 0 { break; } off += n as usize; }
    sys::close(fd as u64);
}

/// Superfície compartilhada: `side`×`side` de quadro e, depois, a caixa de correio.
pub struct Surface { pub px: *mut u32, pub side: usize }
impl Surface {
    /// Copia o corpo da janela; só as linhas que mudaram. Devolve `(y0, y1)` mudadas (vazio = nada mudou).
    pub fn put(&mut self, cv: &fer_core::gfx::Canvas, bx: usize, by: usize, bw: usize, bh: usize, force: bool) -> (usize, usize) {
        let (bw, bh) = (bw.min(self.side), bh.min(self.side));
        let (mut y0, mut y1) = (usize::MAX, 0);
        for y in 0..bh {
            let src = &cv.px[(by + y) * cv.w + bx..(by + y) * cv.w + bx + bw];
            // SEGURANCA: o quadro tem `side`x`side` pixels no comeco da superficie (o kernel a alocou e a mapeou aqui)
            let dst = unsafe { core::slice::from_raw_parts_mut(self.px.add(y * self.side), bw) };
            if force || dst != src { dst.copy_from_slice(src); y0 = y0.min(y); y1 = y + 1; }
        }
        if y0 == usize::MAX { (0, 0) } else { (y0, y1) }
    }
    /// Manda o quadro novo para a interface (se mudou algo).
    pub fn present(&mut self, cv: &fer_core::gfx::Canvas, b: fer_core::gfx::Rect, force: bool) {
        let (bx, by, bw, bh) = (b.x as usize, b.y as usize, b.w as usize, b.h as usize);
        let (y0, y1) = self.put(cv, bx, by, bw, bh, force);
        if y1 > y0 || force {
            let bw = bw.min(self.side);
            let bh = bh.min(self.side);
            to_parent(&FromApp::Frame { w: bw as u16, h: bh as u16, stride: self.side as u16, y0: y0.min(bh) as u16, y1: if force { bh as u16 } else { y1 as u16 } });
        }
    }
}

/// Linhas extras da superfície para a caixa de correio (1 MiB se couber; dentro dos limites do kernel).
pub fn mailbox_rows(side: u32) -> u32 {
    let row = side as usize * 4;
    let want = fp::WANT.div_ceil(row) as u32;
    let by_side = MAX_SIDE.saturating_sub(side);
    let by_bytes = (((16usize << 20) / row) as u32).saturating_sub(side);
    want.min(by_side).min(by_bytes)
}

/// Pedidos à interface pela caixa de correio. `A` = o que fazer quando a resposta de um pedido sem espera chegar.
pub struct Rpc<A> {
    mb: *mut u8,
    len: usize,
    seq: u32,
    inflight: Option<(u32, A, u64)>,
    pub queue: VecDeque<(Op, A)>,
    pub done: Vec<(A, i64, Vec<u8>)>,
    /// Mensagens da interface que chegaram durante uma espera (o laço atende depois).
    pub stash: Vec<[u8; 72]>,
    tag: &'static str,
}
impl<A> Rpc<A> {
    pub fn ok(&self) -> bool { self.len >= fp::MIN }
    pub fn busy(&self) -> bool { self.inflight.is_some() || !self.queue.is_empty() }
    fn mb(&mut self) -> &mut [u8] {
        // SEGURANCA: `len` bytes depois do quadro, dentro da superficie que o kernel alocou e mapeou aqui e na interface
        unsafe { core::slice::from_raw_parts_mut(self.mb, self.len) }
    }
    pub fn cap(&self) -> usize { fp::data_cap(self.len) }
    fn issue(&mut self, op: &Op) -> Option<u32> {
        if !self.ok() { return None; }
        self.seq = self.seq.wrapping_add(1).max(1);
        let s = self.seq;
        if fp::write_request(self.mb(), s, op).is_err() { return None; }
        to_parent(&FromApp::FsCall(s));
        Some(s)
    }
    /// Pedido sem espera (entra na fila, sai um de cada vez).
    pub fn submit(&mut self, op: Op, after: A) { if self.queue.len() < 256 { self.queue.push_back((op, after)); } }
    pub fn pump(&mut self, now: u64) {
        if let Some((_, _, t0)) = &self.inflight {
            if now.saturating_sub(*t0) > CALL_WAIT_MS { let (_, a, _) = self.inflight.take().unwrap(); self.done.push((a, -fp::EIO, Vec::new())); }
            return;
        }
        while let Some((op, after)) = self.queue.pop_front() {
            match self.issue(&op) {
                Some(s) => { self.inflight = Some((s, after, now)); return; }
                None => self.done.push((after, -fp::EIO, Vec::new())),
            }
        }
    }
    pub fn on_done(&mut self, seq: u32) {
        if self.inflight.as_ref().is_some_and(|f| f.0 == seq) {
            let (_, after, _) = self.inflight.take().unwrap();
            let (r, d) = fp::read_reply(self.mb(), seq).unwrap_or((-fp::EIO, Vec::new()));
            self.done.push((after, r, d));
        }
    }
    fn wait(&mut self, seq: u32) -> (i64, Vec<u8>) {
        let t0 = sys::time_ms();
        let mut buf = [0u8; 72];
        loop {
            while sys::recv_nowait(&mut buf) >= 0 {
                let (from, k, p) = parts(&buf);
                if from != parent() { continue; }
                match ToApp::decode(k, p) {
                    Some(ToApp::FsDone(s)) if s == seq => return fp::read_reply(self.mb(), seq).unwrap_or((-fp::EIO, Vec::new())),
                    Some(ToApp::FsDone(s)) => { if self.inflight.as_ref().is_some_and(|f| f.0 == s) { self.on_done(s); } }
                    Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                    _ => if self.stash.len() < 256 { self.stash.push(buf); },
                }
            }
            if sys::time_ms().saturating_sub(t0) > CALL_WAIT_MS { println!("[{}] a interface nao respondeu o pedido {}", self.tag, seq); return (-fp::EIO, Vec::new()); }
            sys::sleep_ms(1);
        }
    }
    /// C3.188: durante um trabalho longo (ler e decodificar um vídeo para a capa): responde ao pulso da interface e guarda
    /// o resto das mensagens, para ela não achar que o app travou.
    pub fn keepalive(&mut self) {
        let mut buf = [0u8; 72];
        while sys::recv_nowait(&mut buf) >= 0 {
            let (from, k, p) = parts(&buf);
            if from != parent() { continue; }
            match ToApp::decode(k, p) {
                Some(ToApp::FsDone(s)) => self.on_done(s),
                Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                _ => if self.stash.len() < 256 { self.stash.push(buf); },
            }
        }
    }
    /// Pedido com espera (termina antes o que estava em voo).
    pub fn call(&mut self, op: Op) -> Result<(i64, Vec<u8>), i64> {
        if let Some((s, after, _)) = self.inflight.take() { let (r, d) = self.wait(s); self.done.push((after, r, d)); }
        let s = self.issue(&op).ok_or(fp::EIO)?;
        let (r, d) = self.wait(s);
        if r < 0 { Err(-r) } else { Ok((r, d)) }
    }
}

/// Um arquivo inteiro (até `max` bytes): do sistema direto; de pendrive pela interface.
pub fn read_any<A>(rpc: &mut Rpc<A>, path: &str, max: usize) -> Option<Vec<u8>> {
    if !fp::is_usb_path(path) { return read_file(path, max); }
    if !rpc.ok() { return None; }
    let (h, _) = rpc.call(Op::OpenRead(path.into())).ok()?;
    let mut out: Vec<u8> = Vec::new();
    let mut ok = true;
    while out.len() < max {
        let want = (max - out.len()).min(rpc.cap()) as u32;
        match rpc.call(Op::Read { h: h as u64, len: want }) {
            Ok((0, _)) => break,
            Ok((_, d)) => { if out.try_reserve(d.len()).is_err() { ok = false; break; } out.extend_from_slice(&d); }
            Err(_) => { ok = false; break; }
        }
    }
    let _ = rpc.call(Op::Close(h as u64));
    ok.then_some(out)
}
/// Pasta do sistema direto; de pendrive pela interface.
pub fn list_any<A>(rpc: &mut Rpc<A>, path: &str) -> Result<Vec<FsEntry>, i64> {
    if !fp::is_usb_path(path) { return list_dir(path); }
    let (_, d) = rpc.call(Op::List(path.into()))?;
    fp::decode_list(&d).ok_or(fp::EIO)
}

/// A partida: espera a configuração da interface, aloca e publica a superfície com a caixa de correio.
/// Devolve `(largura, altura, hora unix, superfície, caixa)`.
pub fn boot<A>(tag: &'static str, title: &str) -> Result<(usize, usize, u64, Surface, Rpc<A>), u8> {
    let mut buf = [0u8; 72];
    let t0 = sys::time_ms();
    let (w, h, unix) = loop {
        // so a interface alcanca este processo (o kernel fixou isso quando ela o lancou): quem manda e ela
        if sys::recv_nowait(&mut buf) >= 0 && !app_protocol::note_parent(&buf) {
            let (from, k, p) = parts(&buf);
            if let Some(ToApp::Config { w, h, unix, .. }) = ToApp::decode(k, p) { app_protocol::set_parent_endpoint(from); break (w as usize, h as usize, unix); }
        }
        if sys::time_ms().saturating_sub(t0) > 10_000 { println!("[{}] a interface nao mandou a configuracao", tag); return Err(2); }
        sys::sleep_ms(2);
    };
    let _ = fer_rt::rodovia::mandar(parent(), app_protocol::KIND_HELLO, &[app_protocol::VERSION]);
    let _ = fer_rt::rodovia::mandar(parent(), app_protocol::KIND_TITLE, title.as_bytes());
    let side = (w.max(h) as u32).min(MAX_SIDE);
    let extra = mailbox_rows(side);
    let (px, _) = match sys::app_surface_alloc(side, side + extra) {
        Ok(s) => s,
        Err(e) => { println!("[{}] superficie {}x{} recusada (errno {})", tag, side, side + extra, -e); return Err(3); }
    };
    if let Err(e) = app_protocol::publish_surface(px as u64, side, side + extra) { println!("[{}] a interface recusou a superficie ({})", tag, e); return Err(4); }
    let len = side as usize * extra as usize * 4;
    // SEGURANCA: a caixa comeca logo depois das `side` linhas do quadro, dentro da mesma superficie
    let mb = unsafe { (px as *mut u8).add(side as usize * side as usize * 4) };
    println!("[{}] processo proprio: tela {}x{}, superficie {}x{}, caixa de {} KiB (interface no endpoint {})", tag, w, h, side, side + extra, len / 1024, parent());
    Ok((w, h, unix, Surface { px, side: side as usize }, Rpc { mb, len, seq: 0, inflight: None, queue: VecDeque::new(), done: Vec::new(), stash: Vec::new(), tag }))
}
