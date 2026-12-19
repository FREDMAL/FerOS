//! **GRID8** (C30): o jogo de sinuca GRID8 (Godot 4.7) portado como app `.fer` nativo do FerOS.
//!
//! Tudo do jogo mora em `grid8core` (regras, física, IA, cenas, 3D por software, sons sintetizados). Este binário é a
//! cola com o sistema:
//! * janela: superfície própria (`app_surface_alloc`), publicada à interface; o app pede tela cheia ou janela
//!   (`KIND_WINDOW`) e a interface responde com o tamanho exato a desenhar (`KIND_RESIZE`): o quadro sai 1:1, sem escala;
//! * som: os 16 sons do jogo vão uma vez, numa área clonável (`G8BK`), ao serviço de áudio; depois cada som é só um
//!   número (`KIND_SOUND`), mixado lá com o volume certo (a música toca em loop);
//! * opções, skins e vitórias: `/cache/grid8.cfg` (o app roda em sandbox: só alcança `/cache`).
#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::app_protocol::{self as ap, AppInput};
use fer_rt::kernel_kit::{self as kk, Area};
use fer_rt::{println, sys};
use grid8core::{App, Request, Settings, SoundCmd};

fer_rt::entry!(main);

const CFG: &str = "/cache/grid8.cfg";
const MUSIC_SLOT: u8 = 15;
/// tamanho inicial (antes de a interface dizer o tamanho da janela ou da tela)
const START: (u32, u32) = (960, 540);
const FRAME_MS: u64 = 16;
const MAX_SIDE: u32 = 2048;

fn read_file(path: &str, max: usize) -> Option<Vec<u8>> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = sys::read(fd as u64, &mut buf);
        if n <= 0 { break; }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() >= max { out.truncate(max); break; }
    }
    sys::close(fd as u64);
    Some(out)
}

fn write_file(path: &str, b: &[u8]) -> bool {
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { return false; }
    let ok = sys::write(fd as u64, b) == b.len() as i64;
    sys::close(fd as u64);
    ok
}

/// A superfície onde o jogo desenha (memória compartilhada com a interface). O kernel dá UMA por processo, então ela
/// nasce no maior tamanho possível (2048x2048, 16 MiB) e cada tamanho novo usa o começo dela (linhas de `w` pixels).
struct Surface { px: *mut u32, cap: usize, w: u32, h: u32 }
impl Surface {
    fn alloc(w: u32, h: u32) -> Option<Surface> {
        match sys::app_surface_alloc(MAX_SIDE, MAX_SIDE) {
            Ok((px, n)) => Some(Surface { px, cap: n, w, h }),
            Err(e) => { println!("[grid8] superficie recusada: {}", e); None }
        }
    }
    fn set_size(&mut self, w: u32, h: u32) -> bool {
        if w as usize * h as usize > self.cap { return false; }
        self.w = w; self.h = h;
        true
    }
    fn publish(&self) -> bool { ap::publish_surface(self.px as u64, self.w, self.h).is_ok() }
    /// Entrega um quadro pronto. O jogo desenha em camadas (fundo, mesa, bolas, textos) num buffer daqui: desenhando
    /// direto na área, a interface podia copiar no meio de um quadro (só a mesa, sem o menu por cima).
    fn put(&mut self, frame: &[u32]) {
        let n = (self.w as usize * self.h as usize).min(frame.len()).min(self.cap);
        // SEGURANCA: a área tem `cap` pixels (n <= cap) e só este processo escreve nela (a interface só lê)
        unsafe { core::ptr::copy_nonoverlapping(frame.as_ptr(), self.px, n); }
    }
}

/// Os sons do jogo numa área que o serviço de áudio clona (só leitura). Fica viva enquanto o app viver.
fn send_sound_bank() -> Option<Area> {
    let bank = App::sound_bank();
    let pages = bank.len().div_ceil(4096) as u32;
    let area = match Area::create("grid8:sons", pages, kk::B_READ_AREA | kk::B_WRITE_AREA | kk::B_CLONEABLE_AREA) {
        Ok(a) => a,
        Err(e) => { println!("[grid8] sem area para os sons: {:?}", e); return None; }
    };
    // SEGURANCA: a área acabou de ser criada com `pages` páginas (>= bank.len() bytes) e é só nossa até ir ao serviço
    unsafe { core::ptr::copy_nonoverlapping(bank.as_ptr(), area.address(), bank.len()); }
    let r = ap::send_sound_bank(area.id());
    println!("[grid8] banco de sons: {} KiB (area {}, envio {})", bank.len() / 1024, area.id(), r);
    Some(area)
}

fn play(cmds: Vec<SoundCmd>) {
    for c in cmds {
        let _ = match c {
            SoundCmd::Play(s, g) => ap::sound(s as u8, g, ap::SOUND_PLAY),
            SoundCmd::MusicOn(g) => { let _ = ap::sound(MUSIC_SLOT, 0.0, ap::SOUND_STOP); ap::sound(MUSIC_SLOT, g, ap::SOUND_LOOP) }
            SoundCmd::MusicOff => ap::sound(MUSIC_SLOT, 0.0, ap::SOUND_STOP),
        };
    }
}

fn quit() -> ! {
    let _ = ap::sound(0, 0.0, ap::SOUND_STOP_ALL);
    let _ = ap::send_parent(ap::KIND_CLOSE_REQUEST, &[]);
    // a interface encerra o processo e tira a janela; ficar vivo evita corrida com o broker IPC
    loop { sys::sleep_ms(1000); }
}

fn main() -> u8 {
    let settings = read_file(CFG, 4096).map(|b| Settings::from_text(&String::from_utf8_lossy(&b))).unwrap_or_default();
    println!("[grid8] iniciando (tela cheia: {}, mesa {}, taco {}, bolas {})", settings.fullscreen, settings.table_skin, settings.cue_skin, settings.ball_skin);
    let _ = ap::send_parent(ap::KIND_HELLO, &[ap::VERSION]);
    let _ = ap::send_parent(ap::KIND_TITLE, b"GRID8");
    // antes da superfície: a interface já abre do jeito certo (tela cheia ou janela)
    let _ = ap::request_window(settings.fullscreen);

    let Some(mut surf) = Surface::alloc(START.0, START.1) else { return 2 };
    let mut app = App::new(settings, surf.w as usize, surf.h as usize, sys::time_ms() ^ 0x6d2b_79f5);
    let mut frame: Vec<u32> = alloc::vec![0; surf.w as usize * surf.h as usize];
    app.render(&mut frame);
    surf.put(&frame);
    if !surf.publish() { println!("[grid8] a interface recusou a superficie"); return 3; }
    let _ = ap::present_surface();
    let _bank = send_sound_bank();

    let mut last = sys::time_ms();
    let mut pending_size: Option<(u32, u32)> = None;
    let mut frames = 0u64;
    loop {
        let t0 = sys::time_ms();
        while let Some(ev) = ap::poll_input() {
            match ev {
                AppInput::Pointer { x, y, buttons } => app.pointer(x as f32, y as f32, buttons & 1 != 0),
                AppInput::Key { code, pressed } => app.key(code, pressed),
                AppInput::Resize { w, h, .. } => pending_size = Some((w.clamp(320, 2048) as u32, h.clamp(200, 2048) as u32)),
            }
        }
        // novo tamanho: a mesma memória, publicada de novo com as medidas novas
        if let Some((w, h)) = pending_size.take() {
            if (w, h) != (surf.w, surf.h) {
                if surf.set_size(w, h) {
                    app.resize(w as usize, h as usize);
                    frame = alloc::vec![0; w as usize * h as usize];
                    app.render(&mut frame);
                    surf.put(&frame);
                    if !surf.publish() { println!("[grid8] superficie {}x{} recusada pela interface", w, h); }
                    println!("[grid8] desenhando em {}x{}", w, h);
                }
            }
        }
        let dt = (t0.saturating_sub(last) as f32 / 1000.0).clamp(0.0, 0.1);
        last = t0;
        app.update(dt);
        play(app.take_sounds());
        for r in app.take_requests() {
            match r {
                Request::Save => { if !write_file(CFG, app.settings().to_text().as_bytes()) { println!("[grid8] nao gravei {}", CFG); } }
                Request::Fullscreen(on) => { let _ = ap::request_window(on); }
                Request::Quit => { let _ = write_file(CFG, app.settings().to_text().as_bytes()); quit(); }
            }
        }
        app.render(&mut frame);
        surf.put(&frame);
        if ap::present_surface().is_err() { println!("[grid8] a interface parou de receber quadros"); return 5; }
        frames += 1;
        if frames == 120 { println!("[grid8] 120 quadros; ultimo em {} ms", sys::time_ms().saturating_sub(t0)); }
        let spent = sys::time_ms().saturating_sub(t0);
        sys::sleep_ms(FRAME_MS.saturating_sub(spent).max(1));
    }
}
