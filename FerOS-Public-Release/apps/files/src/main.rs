//! **App Arquivos do Fer em processo próprio** (C3.185). Listar pastas, copiar, recortar, colar, excluir, criar
//! pastas e arquivos e fazer as miniaturas das imagens rodam aqui, num processo isolado (CR3 próprio, sem acesso a
//! tela, toque, PCI ou DMA). A janela "Arquivos" continua sendo da interface: ela mostra o quadro que este processo
//! escreve numa superfície compartilhada e manda o toque e as teclas para cá (`fer_core::webproto`).
//!
//! As pastas do sistema este processo lê e grava sozinho (permissão de arquivos). Os pendrives são da interface (o
//! driver USB mora lá): para eles o pedido vai pela caixa de correio no fim da superfície (`fer_core::filesproto`) e a
//! interface executa como tarefa de USB. Abrir um arquivo pede o app certo da interface pelo mesmo caminho.
//!
//! Se uma pasta enorme, uma imagem estragada ou um erro aqui derrubar este processo, só ele para: a interface segue
//! respondendo, avisa e reabre com um toque.
#![no_std]
#![no_main]
extern crate alloc;

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use fer_core::filesproto::{self as fp, Op};
use fer_core::fsjobs::{Entry, Vfs};
use fer_core::shell::{FilesApp, FsEntry};
use fer_core::webproto::{FromApp, ToApp, MAX_SIDE};
use fer_rt::{app_protocol, println, sys};

fer_rt::entry!(main);

/// C3.189: o app nunca disputa o processador de igual para igual com a interface: prioridade 5 visível, 1 escondido
/// (a interface fica com 15, mais o empurrão do toque). Os pesos do escalonador dão a ela uns 9 vezes mais tempo que um app visível e uns 28 vezes mais que um escondido.
fn prio(visible: bool) { let _ = fer_rt::kernel_kit::set_thread_priority(0, if visible { 5 } else { 1 }); }
/// C3.189: no máximo um quadro a cada 16 ms (antes desenhava e avisava a cada volta: a interface copiava dezenas de
/// quadros por volta). C3.190: escondido e sem trabalho, o app fica pausado (espera mensagem no kernel).
const FRAME_MS: u64 = 16;

/// Endpoint da interface: aprendido na primeira mensagem dela (C3.185; o kernel a numera na partida).
fn parent() -> u32 { app_protocol::parent_endpoint() }
/// Esperando a interface responder um pedido de pendrive (ela faz como tarefa de USB; um pendrive lento demora).
const CALL_WAIT_MS: u64 = 20_000;
/// Miniaturas: mesmos limites da interface (C3.150).
const THUMB_MAX_FILE: u64 = 8 * 1024 * 1024;
const THUMB_PNG_MAX_FILE: u64 = 3 * 1024 * 1024;
const THUMB_HEAD: usize = 128 * 1024;
const THUMB_PX: u32 = fer_core::shell::THUMB_SIDE as u32;
const JPEG_PIXEL_CAP: u64 = 60_000_000;

fn send(to: u32, kind: u16, p: &[u8]) -> bool {
    // C27: comando à interface pela IDA dela (os eventos dela vêm pela nossa volta)
    for _ in 0..50 { if fer_rt::rodovia::mandar(to, kind, p) >= 0 { return true; } sys::sleep_ms(0); }
    false
}
fn to_parent(m: &FromApp) { let (k, p) = m.encode(); let _ = send(parent(), k, &p); }

/// Pasta do sistema (os mesmos registros de 64 bytes que a interface lê).
fn list_dir(path: &str) -> Result<Vec<FsEntry>, i64> {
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

/// O que fazer quando a resposta de um pedido sem espera chegar.
enum After { List { tab: u32, path: String }, Drives, Nothing }

/// Pedidos à interface pela caixa de correio. Um de cada vez: os sem espera (listar um pendrive, a lista de
/// pendrives, abrir um arquivo) entram numa fila; os com espera (copiar, criar, miniatura de pendrive) terminam o que
/// estava em voo e esperam a resposta, sempre respondendo ao pulso da interface.
struct Rpc {
    mb: *mut u8,
    len: usize,
    seq: u32,
    inflight: Option<(u32, After, u64)>,
    queue: VecDeque<(Op, After)>,
    /// Respostas de pedidos sem espera que chegaram durante uma espera (aplicadas no laço principal).
    done: Vec<(After, i64, Vec<u8>)>,
    /// Mensagens da interface que chegaram durante uma espera.
    stash: Vec<[u8; 72]>,
}
impl Rpc {
    fn ok(&self) -> bool { self.len >= fp::MIN }
    fn mb(&mut self) -> &mut [u8] {
        // SEGURANCA: `len` bytes depois do quadro, dentro da superficie que o kernel alocou e mapeou aqui e na interface
        unsafe { core::slice::from_raw_parts_mut(self.mb, self.len) }
    }
    fn cap(&self) -> usize { fp::data_cap(self.len) }
    fn issue(&mut self, op: &Op) -> Option<u32> {
        if !self.ok() { return None; }
        self.seq = self.seq.wrapping_add(1).max(1);
        let s = self.seq;
        if fp::write_request(self.mb(), s, op).is_err() { return None; }
        to_parent(&FromApp::FsCall(s));
        Some(s)
    }
    fn submit(&mut self, op: Op, after: After) { if self.queue.len() < 64 { self.queue.push_back((op, after)); } }
    /// Sem nada em voo: manda o próximo da fila. Em voo há tempo demais: desiste (a interface pode ter parado).
    fn pump(&mut self, now: u64) {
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
    /// `FsDone(seq)` chegou no laço principal.
    fn on_done(&mut self, seq: u32) {
        if self.inflight.as_ref().is_some_and(|f| f.0 == seq) {
            let (_, after, _) = self.inflight.take().unwrap();
            let (r, d) = fp::read_reply(self.mb(), seq).unwrap_or((-fp::EIO, Vec::new()));
            self.done.push((after, r, d));
        }
    }
    /// Espera a resposta ao pedido `seq` (respondendo ao pulso e guardando o resto das mensagens).
    fn wait(&mut self, seq: u32) -> (i64, Vec<u8>) {
        let t0 = sys::time_ms();
        let mut buf = [0u8; 72];
        loop {
            while sys::recv_nowait(&mut buf) >= 0 {
                if u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) != parent() { continue; }
                let (k, len) = (u16::from_le_bytes([buf[4], buf[5]]), (buf[6] as usize).min(64));
                match ToApp::decode(k, &buf[8..8 + len]) {
                    Some(ToApp::FsDone(s)) if s == seq => return fp::read_reply(self.mb(), seq).unwrap_or((-fp::EIO, Vec::new())),
                    Some(ToApp::FsDone(_)) => {}
                    Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                    _ => if self.stash.len() < 256 { self.stash.push(buf); },
                }
            }
            if sys::time_ms().saturating_sub(t0) > CALL_WAIT_MS { println!("[arquivos] a interface nao respondeu o pedido {}", seq); return (-fp::EIO, Vec::new()); }
            sys::sleep_ms(1);
        }
    }
    /// Pedido com espera.
    fn call(&mut self, op: Op) -> Result<(i64, Vec<u8>), i64> {
        if let Some((s, after, _)) = self.inflight.take() { let (r, d) = self.wait(s); self.done.push((after, r, d)); }
        let s = self.issue(&op).ok_or(fp::EIO)?;
        let (r, d) = self.wait(s);
        if r < 0 { Err(-r) } else { Ok((r, d)) }
    }
}

/// `Vfs` do motor de copiar/mover/excluir deste processo: o sistema direto nos syscalls; `/usb/...` pela interface.
/// Arquivos abertos num pendrive têm número ≥ 2³² (é como a interface os numera).
struct AppVfs<'a> { rpc: &'a mut Rpc }
fn kerr(r: i64) -> Result<(), i64> { if r < 0 { Err(-r) } else { Ok(()) } }
impl AppVfs<'_> {
    fn path_call(&mut self, op: Op) -> Result<i64, i64> { self.rpc.call(op).map(|(r, _)| r) }
}
impl Vfs for AppVfs<'_> {
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, i64> {
        let v = if fp::is_usb_path(path) { let (_, d) = self.rpc.call(Op::List(path.into()))?; fp::decode_list(&d).ok_or(fp::EIO)? } else { list_dir(path)? };
        Ok(v.into_iter().map(|e| Entry { name: e.name, dir: e.dir, size: e.size }).collect())
    }
    fn stat(&mut self, path: &str) -> Result<(bool, u64), i64> {
        if fp::is_usb_path(path) { let (_, d) = self.rpc.call(Op::Stat(path.into()))?; return fp::decode_stat(&d).ok_or(fp::EIO); }
        sys::stat(path).map(|(k, s)| (k == 2, s)).map_err(|e| e.abs())
    }
    fn open_read(&mut self, path: &str) -> Result<u64, i64> {
        if fp::is_usb_path(path) { return self.path_call(Op::OpenRead(path.into())).map(|h| h as u64); }
        let fd = sys::open(path, fer_rt::abi::O_READ); if fd < 0 { Err(-fd) } else { Ok(fd as u64) }
    }
    fn open_write(&mut self, path: &str) -> Result<u64, i64> {
        if fp::is_usb_path(path) { return self.path_call(Op::OpenWrite(path.into())).map(|h| h as u64); }
        let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
        if fd < 0 { Err(-fd) } else { Ok(fd as u64) }
    }
    fn read(&mut self, h: u64, buf: &mut [u8]) -> Result<usize, i64> {
        if h >= 1 << 32 {
            let want = buf.len().min(self.rpc.cap());
            let (_, d) = self.rpc.call(Op::Read { h, len: want as u32 })?;
            let n = d.len().min(want);
            buf[..n].copy_from_slice(&d[..n]);
            return Ok(n);
        }
        let n = sys::read(h, buf); if n < 0 { Err(-n) } else { Ok(n as usize) }
    }
    fn write(&mut self, h: u64, buf: &[u8]) -> Result<usize, i64> {
        if h >= 1 << 32 {
            let n = buf.len().min(self.rpc.cap());
            return self.path_call(Op::Write { h, data: buf[..n].into() }).map(|w| w as usize);
        }
        let n = sys::write(h, buf); if n < 0 { Err(-n) } else { Ok(n as usize) }
    }
    fn close(&mut self, h: u64) { if h >= 1 << 32 { let _ = self.rpc.call(Op::Close(h)); } else { sys::close(h); } }
    fn mkdir(&mut self, path: &str) -> Result<(), i64> { if fp::is_usb_path(path) { self.path_call(Op::Mkdir(path.into())).map(|_| ()) } else { kerr(sys::mkdir(path)) } }
    fn unlink(&mut self, path: &str) -> Result<(), i64> { if fp::is_usb_path(path) { self.path_call(Op::Unlink(path.into())).map(|_| ()) } else { kerr(sys::unlink(path)) } }
    fn rmdir(&mut self, path: &str) -> Result<(), i64> { if fp::is_usb_path(path) { self.path_call(Op::Rmdir(path.into())).map(|_| ()) } else { kerr(sys::rmdir(path)) } }
}

/// Até `max` bytes do começo do arquivo (sistema ou pendrive).
fn read_head(v: &mut AppVfs, path: &str, max: usize) -> Option<Vec<u8>> {
    let h = v.open_read(path).ok()?;
    let mut out: Vec<u8> = Vec::new();
    let mut buf = alloc::vec![0u8; 64 * 1024];
    let mut ok = true;
    while out.len() < max {
        let want = (max - out.len()).min(buf.len());
        match v.read(h, &mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => { if out.try_reserve(n).is_err() { ok = false; break; } out.extend_from_slice(&buf[..n]); }
            Err(_) => { ok = false; break; }
        }
    }
    v.close(h);
    ok.then_some(out)
}
/// Miniatura (a mesma conta da interface): JPEG com miniatura EXIF lê só o começo; senão decodifica a foto reduzida.
fn make_thumb(v: &mut AppVfs, path: &str, size: u64) -> Option<(u32, u32, Vec<u32>)> {
    if size == 0 || size > THUMB_MAX_FILE { return None; }
    if path.to_ascii_lowercase().ends_with(".png") {
        if size > THUMB_PNG_MAX_FILE { return None; }
        let b = read_head(v, path, size as usize)?;
        let img = netcore::image::decode_png_cap(&b, THUMB_PX, THUMB_PX, 4_000_000).ok()?;
        return Some((img.w, img.h, img.px));
    }
    let head = read_head(v, path, THUMB_HEAD.min(size as usize))?;
    if let Ok(inf) = jpegcore::info(&head) {
        if inf.thumb.is_some_and(|(o, n)| o + n <= head.len()) {
            if let Ok(img) = jpegcore::thumbnail(&head, THUMB_PX, JPEG_PIXEL_CAP) { return Some((img.w as u32, img.h as u32, img.px)); }
        }
    }
    let all = if head.len() as u64 >= size { head } else { read_head(v, path, size as usize)? };
    let img = jpegcore::thumbnail(&all, THUMB_PX, JPEG_PIXEL_CAP).ok()?;
    Some((img.w as u32, img.h as u32, img.px))
}

/// Superfície compartilhada: `side`×`side` de quadro e, depois, a caixa de correio.
struct Surface { px: *mut u32, side: usize }
impl Surface {
    /// Copia o corpo da janela; só as linhas que mudaram. Devolve `(y0, y1)` mudadas (vazio = nada mudou).
    fn put(&mut self, cv: &fer_core::gfx::Canvas, bx: usize, by: usize, bw: usize, bh: usize, force: bool) -> (usize, usize) {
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
}

/// Linhas extras da superfície para a caixa de correio (1 MiB se couber; dentro dos limites do kernel).
fn mailbox_rows(side: u32) -> u32 {
    let row = side as usize * 4;
    let want = fp::WANT.div_ceil(row) as u32;
    let by_side = MAX_SIDE.saturating_sub(side);
    let by_bytes = ((16usize << 20) / row) as u32 - side.min(((16usize << 20) / row) as u32);
    want.min(by_side).min(by_bytes)
}

fn main() -> u8 {
    let mut buf = [0u8; 72];
    let t0 = sys::time_ms();
    let cfg = loop {
        // so a interface alcanca este processo (o kernel fixou isso quando ela o lancou): quem mandou a configuracao e ela
        if sys::recv_nowait(&mut buf) >= 0 && !app_protocol::note_parent(&buf) {
            let (k, len) = (u16::from_le_bytes([buf[4], buf[5]]), (buf[6] as usize).min(64));
            if let Some(ToApp::Config { w, h, unix, .. }) = ToApp::decode(k, &buf[8..8 + len]) { app_protocol::set_parent_endpoint(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])); break (w as usize, h as usize, unix); }
        }
        if sys::time_ms().saturating_sub(t0) > 10_000 { println!("[arquivos] a interface nao mandou a configuracao"); return 2; }
        sys::sleep_ms(2);
    };
    let (w, h, unix) = cfg;
    println!("[arquivos] a interface esta no endpoint {}", parent());
    let _ = fer_rt::rodovia::mandar(parent(), app_protocol::KIND_HELLO, &[app_protocol::VERSION]);
    let _ = fer_rt::rodovia::mandar(parent(), app_protocol::KIND_TITLE, "Arquivos".as_bytes());
    let side = (w.max(h) as u32).min(MAX_SIDE);
    let extra = mailbox_rows(side);
    let (px, _) = match sys::app_surface_alloc(side, side + extra) {
        Ok(s) => s,
        Err(e) => { println!("[arquivos] superficie {}x{} recusada (errno {})", side, side + extra, -e); return 3; }
    };
    let mut surf = Surface { px, side: side as usize };
    if let Err(e) = app_protocol::publish_surface(px as u64, side, side + extra) { println!("[arquivos] a interface recusou a superficie ({})", e); return 4; }
    let mb_len = side as usize * extra as usize * 4;
    // SEGURANCA: a caixa comeca logo depois das `side` linhas do quadro, dentro da mesma superficie
    let mut rpc = Rpc { mb: unsafe { (px as *mut u8).add(side as usize * side as usize * 4) }, len: mb_len, seq: 0, inflight: None, queue: VecDeque::new(), done: Vec::new(), stash: Vec::new() };
    println!("[arquivos] processo proprio: tela {}x{}, superficie {}x{}, caixa de {} KiB{}", w, h, side, side + extra, mb_len / 1024, if rpc.ok() { "" } else { " (pequena demais: sem pendrives)" });

    let mut app = FilesApp::new(w, h);
    let (mut unix0, mut mono0) = (unix, sys::time_ms());
    app.set_time(unix0);
    rpc.submit(Op::Drives, After::Drives);
    let (mut visible, mut force, mut last, mut thumb_next) = (true, true, sys::time_ms(), 0u64);
    let mut last_frame = 0u64;
    let mut take_clip = true;
    prio(true);
    loop {
        // mensagens da interface (as guardadas durante uma espera primeiro)
        let mut got = 0;
        let mut inbox = core::mem::take(&mut rpc.stash);
        while got < 64 && sys::recv_nowait(&mut buf) >= 0 { got += 1; inbox.push(buf); }
        for m in inbox {
            if u32::from_le_bytes([m[0], m[1], m[2], m[3]]) != parent() { continue; }
            let (k, len) = (u16::from_le_bytes([m[4], m[5]]), (m[6] as usize).min(64));
            match ToApp::decode(k, &m[8..8 + len]) {
                Some(ToApp::Config { w, h, unix, .. }) => {
                    app.resize((w as usize).min(side as usize), (h as usize).min(side as usize));
                    unix0 = unix; mono0 = sys::time_ms();
                    app.set_time(unix);
                    force = true;
                }
                Some(ToApp::Pointer { x, y, down }) => app.pointer(x as f32, y as f32, down),
                Some(ToApp::Key(key)) => app.key(key),
                Some(ToApp::CloseStep) => app.close_step(),
                Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                Some(ToApp::Visible(v)) => { visible = v; if v { force = true; } prio(v); }
                Some(ToApp::FsDone(s)) => rpc.on_done(s),
                Some(ToApp::DrivesChanged) => rpc.submit(Op::Drives, After::Drives),
                Some(ToApp::Event { code: fer_core::webproto::EV_CLIP, .. }) => take_clip = true, // C27.5
                Some(ToApp::Event { code: fer_core::webproto::EV_STYLE, arg }) => { app.shell.set_style(arg as u8); force = true; println!("[arquivos] estilo: {}", fer_core::theme::key(arg as u8)); } // C32
                Some(ToApp::Event { .. }) | None => {}
            }
        }
        // C27.5: "Copiar" do Vídeos: os caminhos entram na área de transferência daqui (ao abrir e a cada aviso)
        if core::mem::take(&mut take_clip) {
            if let Ok((_, d)) = rpc.call(Op::Ctl { code: fp::CTL_CLIP_TAKE, a0: 0, a1: 0, data: Vec::new() }) { app.clip_in(&String::from_utf8_lossy(&d)); }
        }
        let now = sys::time_ms();
        let dt = now.saturating_sub(last) as f32 / 1000.0;
        last = now;
        app.set_time(unix0 + now.saturating_sub(mono0) / 1000);
        app.update(dt.min(0.1));

        // pedidos do Arquivos: pastas do sistema aqui mesmo; as de pendrive vão para a interface
        while let Some((tab, path)) = app.shell.take_fs_request() {
            if fp::is_usb_path(&path) { rpc.submit(Op::List(path.clone()), After::List { tab, path }); continue; }
            let r = list_dir(&path);
            app.shell.fs_listing(tab, &path, r);
        }
        if let Some(p) = app.shell.take_create_request() {
            let r = if fp::is_usb_path(&p) {
                rpc.call(Op::OpenWrite(p.clone())).map(|(hd, _)| { let _ = rpc.call(Op::Close(hd as u64)); })
            } else {
                let fd = sys::open(&p, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE);
                if fd < 0 { Err(-fd) } else { sys::close(fd as u64); Ok(()) }
            };
            app.shell.file_created(&p, r);
        }
        // ⏏: a interface ejeta e mostra o resultado
        while let Some(n) = app.shell.take_eject_request() { let _ = rpc.call(Op::Eject(n)); }
        for op in app.take_open() { rpc.submit(op, After::Nothing); }
        if app.shell.fs_busy() {
            app.shell.fs_work(&mut AppVfs { rpc: &mut rpc }, 64 * 1024);
        }
        // uma miniatura por vez, com o dedo fora da tela (decodificar é demorado)
        if visible && !app.busy() && now >= thumb_next && rpc.queue.is_empty() {
            if let Some((p, sz)) = app.shell.take_thumb_request() {
                let t = sys::time_ms();
                let img = if fp::is_usb_path(&p) && !rpc.ok() { None } else { make_thumb(&mut AppVfs { rpc: &mut rpc }, &p, sz) };
                app.shell.set_thumb(&p, sz, img);
                thumb_next = sys::time_ms() + 3 * sys::time_ms().saturating_sub(t).max(10);
            }
        }
        rpc.pump(sys::time_ms());
        for (after, r, d) in core::mem::take(&mut rpc.done) {
            match after {
                After::List { tab, path } => {
                    let res = if r < 0 { Err(-r) } else { fp::decode_list(&d).ok_or(fp::EIO) };
                    app.shell.fs_listing(tab, &path, res);
                }
                After::Drives if r >= 0 => {
                    let names: Vec<String> = core::str::from_utf8(&d).unwrap_or("").lines().filter(|l| !l.is_empty()).map(String::from).collect();
                    app.shell.set_usb_drives(names);
                }
                _ => {}
            }
        }
        for m in app.take_out() { to_parent(&m); }
        if visible && (force || (app.needs_redraw() && sys::time_ms().saturating_sub(last_frame) >= FRAME_MS)) {
            last_frame = sys::time_ms();
            let (cv, b) = app.render();
            let (bx, by, bw, bh) = (b.x as usize, b.y as usize, b.w as usize, b.h as usize);
            let (y0, y1) = surf.put(cv, bx, by, bw, bh, force);
            if y1 > y0 || force {
                let bw = bw.min(surf.side);
                let bh = bh.min(surf.side);
                to_parent(&FromApp::Frame { w: bw as u16, h: bh as u16, stride: surf.side as u16, y0: y0.min(bh) as u16, y1: if force { bh as u16 } else { y1 as u16 } });
            }
            force = false;
        }
        // C3.190: escondido e sem trabalho = PAUSADO: fica parado no kernel esperando a proxima mensagem (zero processador,
        // sem acordar a cada 50 ms). `Visible(true)` da interface acorda na hora; um pedido respondido tambem.
        if !visible && !app.shell.fs_busy() && !rpc.inflight.is_some() && rpc.queue.is_empty() && rpc.stash.is_empty() {
            let mut m = [0u8; 72];
            if sys::recv(&mut m) >= 0 { rpc.stash.push(m); }
            continue;
        }
        sys::sleep_ms(if app.busy() || rpc.inflight.is_some() { 1 } else if got > 0 { 2 } else { 8 });
    }
}
