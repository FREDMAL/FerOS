//! **App Imagens do Fer em processo próprio** (C3.187). Ler e decodificar o JPEG ou o PNG (até 48 MB, fotos de
//! dezenas de megapixels) roda aqui, num processo isolado (sem tela, toque, PCI ou DMA). A janela "Imagens" continua
//! sendo da interface: ela mostra o quadro que este processo escreve na superfície compartilhada.
//!
//! Uma foto estragada ou gigante que derrube o decodificador derruba só este processo: a interface avisa e reabre com
//! um toque. As pastas do sistema este processo lê sozinho; os pendrives, pela caixa de correio da interface.
#![no_std]
#![no_main]
extern crate alloc;

#[path = "../../shared/remote.rs"]
mod remote;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, Ordering};
use fer_core::filesproto::{self as fp, Op};
use fer_core::shell::{PhotoData, PhotoReq, PhotosApp};
use fer_core::webproto::{self as wp, FromApp, ToApp};
use fer_rt::{println, sys};
use remote::*;

fer_rt::entry!(main);

/// C3.188: 96 MB (era 48, o limite de quando a foto era aberta dentro da interface).
const MAX_IMAGE_FILE: u64 = 96 * 1024 * 1024;
const JPEG_PIXEL_CAP: u64 = 60_000_000;
const PNG_PIXEL_CAP: u64 = 120_000_000;

fn jpeg_err(e: jpegcore::Error) -> String {
    match e {
        jpegcore::Error::NotJpeg => "não é um JPEG".into(),
        jpegcore::Error::Corrupt => "o arquivo JPEG está corrompido".into(),
        jpegcore::Error::Unsupported => "este tipo de JPEG (aritmético/sem perdas/CMYK) não é suportado".into(),
        jpegcore::Error::TooBig => "a imagem é grande demais para a memória".into(),
    }
}

/// Lê o arquivo (no laço principal: o pendrive passa pela caixa de correio).
fn read_photo(rpc: &mut Rpc<()>, req: &PhotoReq) -> Result<Vec<u8>, String> {
    if fp::is_usb_path(&req.path) && !rpc.ok() { return Err("sem caixa de correio para ler o pendrive".into()); }
    let bytes = read_any(rpc, &req.path, MAX_IMAGE_FILE as usize + 1).ok_or_else(|| String::from("não consegui ler o arquivo"))?;
    if bytes.len() as u64 > MAX_IMAGE_FILE { return Err("arquivo grande demais (mais de 96 MB)".into()); }
    Ok(bytes)
}

/// Decodifica (numa thread à parte: o laço principal continua respondendo à interface e desenhando).
fn decode_photo(bytes: Vec<u8>, req: &PhotoReq) -> Result<PhotoData, String> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let inf = jpegcore::info(&bytes).map_err(jpeg_err)?;
        let (ow, oh) = if (5..=8).contains(&inf.orientation) { (inf.h, inf.w) } else { (inf.w, inf.h) };
        let img = jpegcore::decode(&bytes, req.max_w, req.max_h, JPEG_PIXEL_CAP).map_err(jpeg_err)?;
        return Ok(PhotoData { w: img.w as u32, h: img.h as u32, px: img.px, orig_w: ow as u32, orig_h: oh as u32 });
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let (ow, oh) = netcore::image::dimensions(&bytes).unwrap_or((0, 0));
        let (img, _) = netcore::image::decode_png_fit(&bytes, req.max_w, req.max_h, PNG_PIXEL_CAP).map_err(|e| match e {
            netcore::image::ImgError::TooBig => String::from("a imagem PNG é grande demais (mais de 120 megapixels)"),
            netcore::image::ImgError::Unsupported => String::from("este tipo de PNG (entrelaçado) não é suportado"),
            netcore::image::ImgError::Corrupt => String::from("o arquivo PNG está corrompido"),
        })?;
        return Ok(PhotoData { w: img.w, h: img.h, px: img.px, orig_w: ow, orig_h: oh });
    }
    Err("formato de imagem não suportado (só JPEG e PNG)".into())
}

/// Pergunta à interface qual imagem abrir (e as irmãs da pasta).
fn open_args(rpc: &mut Rpc<()>, app: &mut PhotosApp) {
    let Ok((_, d)) = rpc.call(Op::Ctl { code: fp::CTL_PHOTO_ARGS, a0: 0, a1: 0, data: Vec::new() }) else { return };
    let t = String::from_utf8_lossy(&d).into_owned();
    let mut it = t.lines();
    let Some(path) = it.next().filter(|p| fp::path_ok(p)) else { return };
    let sib: Vec<String> = it.filter(|p| fp::path_ok(p)).map(String::from).collect();
    println!("[imagens] abrir {} ({} na pasta)", path, sib.len());
    app.open(path, sib);
}

/// Papel de parede: em pedaços pela caixa de correio (a interface monta e troca).
fn send_wallpaper(rpc: &mut Rpc<()>, c: &fer_core::gfx::Canvas) {
    let bytes: Vec<u8> = c.px.iter().flat_map(|p| p.to_le_bytes()).collect();
    let step = rpc.cap().saturating_sub(16).max(4096) & !3;
    let mut off = 0;
    for chunk in bytes.chunks(step) {
        if rpc.call(Op::Ctl { code: fp::CTL_WALL_CHUNK, a0: off as u64, a1: 0, data: chunk.into() }).is_err() { println!("[imagens] papel de parede recusado no byte {}", off); return; }
        off += chunk.len();
    }
    let _ = rpc.call(Op::Ctl { code: fp::CTL_WALL_DONE, a0: c.w as u64, a1: c.h as u64, data: Vec::new() });
}

/// Resultado da thread de decodificação: `(caminho, início, resultado)`. A thread põe, o laço principal tira.
type Done = (String, u64, Result<PhotoData, String>);
static RESULT: AtomicPtr<Done> = AtomicPtr::new(core::ptr::null_mut());
/// O trabalho da vez: `(pedido, bytes do arquivo, início)`.
static JOB: AtomicPtr<(PhotoReq, Vec<u8>, u64)> = AtomicPtr::new(core::ptr::null_mut());
/// Tira o trabalho e decodifica (na thread, ou no laço principal se não houve thread).
fn run_job() {
    let p = JOB.swap(core::ptr::null_mut(), Ordering::AcqRel);
    if p.is_null() { return; }
    // SEGURANCA: o ponteiro veio de `Box::into_raw` em `Worker::start` e so quem o troca por nulo o usa
    let (rq, bytes, t0) = *unsafe { Box::from_raw(p) };
    let r = decode_photo(bytes, &rq);
    let b = Box::into_raw(Box::new((rq.path.clone(), t0, r)));
    let old = RESULT.swap(b, Ordering::AcqRel);
    if !old.is_null() { drop(unsafe { Box::from_raw(old) }); }
}

/// A thread de decodificação (uma de cada vez).
struct Worker { handle: Option<fer_rt::thread::JoinHandle> }
impl Worker {
    fn busy(&self) -> bool { self.handle.is_some() }
    // (sem thread, `start` já deixou o resultado pronto: `take` o entrega na mesma volta)
    fn start(&mut self, rq: PhotoReq, bytes: Vec<u8>, t0: u64) {
        // o trabalho fica num lugar de onde a thread o tira; se o kernel recusar a thread, o laco o tira de volta e faz
        let j = Box::into_raw(Box::new((rq, bytes, t0)));
        let old = JOB.swap(j, Ordering::AcqRel);
        if !old.is_null() { drop(unsafe { Box::from_raw(old) }); }
        // 256 KiB de pilha: os decodificadores de JPEG/PNG usam a pilha com folga
        // a thread decodifica na prioridade mais baixa: a interface e o laço deste app passam na frente
        self.handle = fer_rt::thread::spawn_with_stack(256 * 1024, || { let _ = fer_rt::kernel_kit::set_thread_priority(0, 1); run_job(); 0 });
        if self.handle.is_none() {
            println!("[imagens] sem thread (o kernel recusou): decodifico no laco principal");
            run_job();
        }
    }
    /// O resultado, se a thread terminou.
    fn take(&mut self) -> Option<Done> {
        let p = RESULT.swap(core::ptr::null_mut(), Ordering::AcqRel);
        if p.is_null() { return None; }
        if let Some(h) = self.handle.take() { let _ = h.join(); }
        // SEGURANCA: o ponteiro veio de `Box::into_raw` na thread e so este laco o tira (troca atomica por nulo)
        Some(*unsafe { Box::from_raw(p) })
    }
}

fn main() -> u8 {
    let (w, h, unix, mut surf, mut rpc) = match boot::<()>("imagens", "Imagens") { Ok(b) => b, Err(c) => return c };
    let mut app = PhotosApp::new(w, h);
    let (mut unix0, mut mono0) = (unix, sys::time_ms());
    app.set_time(unix0);
    open_args(&mut rpc, &mut app);
    let mut worker = Worker { handle: None };
    let mut next: Option<PhotoReq> = None;
    let (mut visible, mut force, mut last) = (true, true, sys::time_ms());
    let mut last_frame = 0u64;
    prio(true);
    let mut buf = [0u8; 72];
    loop {
        let mut got = 0;
        let mut inbox = core::mem::take(&mut rpc.stash);
        while got < 64 && sys::recv_nowait(&mut buf) >= 0 { got += 1; inbox.push(buf); }
        for m in inbox {
            let (from, k, p) = parts(&m);
            if from != parent() { continue; }
            match ToApp::decode(k, p) {
                Some(ToApp::Config { w, h, unix, .. }) => {
                    app.resize((w as usize).min(surf.side), (h as usize).min(surf.side));
                    unix0 = unix; mono0 = sys::time_ms();
                    force = true;
                }
                Some(ToApp::Pointer { x, y, down }) => app.pointer(x as f32, y as f32, down),
                Some(ToApp::Key(key)) => app.key(key),
                Some(ToApp::CloseStep) => app.close_step(),
                Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                Some(ToApp::Visible(v)) => { visible = v; if v { force = true; } prio(v); }
                Some(ToApp::FsDone(s)) => rpc.on_done(s),
                Some(ToApp::Event { code: wp::EV_OPEN_PENDING, .. }) => open_args(&mut rpc, &mut app),
                Some(ToApp::Event { code: wp::EV_STYLE, arg }) => { app.shell.set_style(arg as u8); force = true; println!("[imagens] estilo: {}", fer_core::theme::key(arg as u8)); } // C32
                Some(ToApp::DrivesChanged | ToApp::Event { .. }) | None => {}
            }
        }
        let now = sys::time_ms();
        let dt = now.saturating_sub(last) as f32 / 1000.0;
        last = now;
        app.set_time(unix0 + now.saturating_sub(mono0) / 1000);
        app.update(dt.min(0.1));
        // C3.188: a decodificação roda numa thread; uma de cada vez (a próxima espera, e a mais nova vence)
        if let Some(rq) = app.shell.take_photo_request() { next = Some(rq); }
        if let Some((path, t0, r)) = worker.take() {
            println!("[imagens] {} -> {} ({} ms)", path, match &r { Ok(d) => alloc::format!("{}x{} (original {}x{})", d.w, d.h, d.orig_w, d.orig_h), Err(e) => e.clone() }, sys::time_ms().saturating_sub(t0));
            app.shell.set_photo(&path, r);
        }
        if !worker.busy() {
            if let Some(rq) = next.take() {
                let t0 = sys::time_ms();
                match read_photo(&mut rpc, &rq) {
                    Ok(bytes) => worker.start(rq, bytes, t0),
                    Err(e) => app.shell.set_photo(&rq.path, Err(e)),
                }
            }
        }
        if let Some(c) = app.take_wallpaper() { send_wallpaper(&mut rpc, &c); }
        rpc.pump(sys::time_ms());
        rpc.done.clear();
        for m in app.take_out() { to_parent(&m); }
        if visible && (force || (app.needs_redraw() && sys::time_ms().saturating_sub(last_frame) >= FRAME_MS)) {
            last_frame = sys::time_ms();
            let (cv, b) = app.render();
            surf.present(cv, b, force);
            force = false;
        }
        // C3.190: escondido e sem trabalho = PAUSADO: fica parado no kernel esperando a proxima mensagem (zero processador,
        // sem acordar a cada 50 ms). `Visible(true)` da interface acorda na hora; um pedido respondido tambem.
        if !visible && !worker.busy() && !rpc.busy() && rpc.stash.is_empty() {
            let mut m = [0u8; 72];
            if sys::recv(&mut m) >= 0 { rpc.stash.push(m); }
            continue;
        }
        sys::sleep_ms(if app.busy() || worker.busy() { 1 } else if got > 0 { 2 } else { 8 });
    }
}
