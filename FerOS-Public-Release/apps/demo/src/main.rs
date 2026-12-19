//! C3.165: aplicativo .fer demonstrativo para validar janela, pixels, toque e teclado.
//!
//! C3.175: se o App Server estiver rodando (porta `fer:app_server`), a janela é dele: os pixels vão numa área do
//! kernel e os eventos chegam por porta (com aba na borda, empilhável). Sem ele, o caminho antigo pela GUI.
#![no_std]
#![no_main]

use fer_window::client::Window;
use fer_window::desktop::Edge;
use fer_window::proto::ToClient;
use fer_rt::{app_protocol, println, sys};

fer_rt::entry!(main);

const W: u32 = 640;
const H: u32 = 400;
const BG: u32 = 0x00101827;
const PANEL: u32 = 0x001B2940;
const WHITE: u32 = 0x00F4F7FF;
const MUTED: u32 = 0x00AAB8CC;
const CYAN: u32 = 0x002BC4D9;
const GREEN: u32 = 0x0037B879;
const RED: u32 = 0x00D65B69;

struct Canvas { pixels: *mut u32 }
impl Canvas {
    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        let x1 = x.saturating_add(w).min(W as usize);
        let y1 = y.saturating_add(h).min(H as usize);
        for yy in y.min(H as usize)..y1 {
            for xx in x.min(W as usize)..x1 {
                unsafe { self.pixels.add(yy * W as usize + xx).write_volatile(color); }
            }
        }
    }
    fn clear(&mut self, color: u32) { self.rect(0, 0, W as usize, H as usize, color); }
    fn glyph(&mut self, x: usize, y: usize, ch: u8, color: u32, scale: usize) {
        let rows = glyph_rows(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if bits & (1 << (4 - rx)) != 0 { self.rect(x + rx * scale, y + ry * scale, scale, scale, color); }
            }
        }
    }
    fn text(&mut self, x: usize, y: usize, s: &str, color: u32, scale: usize) {
        let mut px = x;
        for b in s.bytes() {
            if b == b'\n' { continue; }
            self.glyph(px, y, b.to_ascii_uppercase(), color, scale);
            px += 6 * scale;
        }
    }
}

fn glyph_rows(c: u8) -> [u8; 7] {
    match c {
        b'A' => [14,17,17,31,17,17,17], b'B' => [30,17,17,30,17,17,30],
        b'C' => [14,17,16,16,16,17,14], b'D' => [30,17,17,17,17,17,30],
        b'E' => [31,16,16,30,16,16,31], b'F' => [31,16,16,30,16,16,16],
        b'G' => [14,17,16,23,17,17,15], b'H' => [17,17,17,31,17,17,17],
        b'I' => [14,4,4,4,4,4,14], b'J' => [7,2,2,2,18,18,12],
        b'K' => [17,18,20,24,20,18,17], b'L' => [16,16,16,16,16,16,31],
        b'M' => [17,27,21,21,17,17,17], b'N' => [17,25,21,19,17,17,17],
        b'O' => [14,17,17,17,17,17,14], b'P' => [30,17,17,30,16,16,16],
        b'Q' => [14,17,17,17,21,18,13], b'R' => [30,17,17,30,20,18,17],
        b'S' => [15,16,16,14,1,1,30], b'T' => [31,4,4,4,4,4,4],
        b'U' => [17,17,17,17,17,17,14], b'V' => [17,17,17,17,17,10,4],
        b'W' => [17,17,17,21,21,21,10], b'X' => [17,17,10,4,10,17,17],
        b'Y' => [17,17,10,4,4,4,4], b'Z' => [31,1,2,4,8,16,31],
        b'0' => [14,17,19,21,25,17,14], b'1' => [4,12,4,4,4,4,14],
        b'2' => [14,17,1,2,4,8,31], b'3' => [30,1,1,14,1,1,30],
        b'4' => [2,6,10,18,31,2,2], b'5' => [31,16,16,30,1,1,30],
        b'6' => [14,16,16,30,17,17,14], b'7' => [31,1,2,4,8,8,8],
        b'8' => [14,17,17,14,17,17,14], b'9' => [14,17,17,15,1,1,14],
        b':' => [0,4,4,0,4,4,0], b'.' => [0,0,0,0,0,12,12],
        b'!' => [4,4,4,4,4,0,4], b'-' => [0,0,0,31,0,0,0],
        b'/' => [1,2,2,4,8,8,16], b' ' => [0; 7],
        _ => [31,17,5,4,4,0,4],
    }
}

fn draw(canvas: &mut Canvas, clicks: u32, pressed: bool, keyboard_count: u32) {
    canvas.clear(BG);
    canvas.rect(0, 0, W as usize, 9, CYAN);
    canvas.text(34, 30, "FEROS - APP DE DEMONSTRACAO", WHITE, 3);
    canvas.text(36, 66, "SUPERFICIE XRGB8888 COMPARTILHADA", MUTED, 1);
    canvas.rect(28, 100, 584, 1, 0x00394B65);

    canvas.rect(30, 122, 580, 78, PANEL);
    canvas.text(48, 140, "JANELA NATIVA DE APLICATIVO", WHITE, 2);
    canvas.text(48, 174, "PIXELS DESENHADOS PELO PROCESSO .FER", MUTED, 1);

    canvas.rect(30, 218, 280, 94, if pressed { 0x00239AAE } else { GREEN });
    canvas.text(65, 245, "CLIQUE AQUI", WHITE, 2);
    canvas.text(65, 278, "CONTADOR +1", WHITE, 1);
    canvas.rect(330, 218, 280, 94, RED);
    canvas.text(374, 245, "FECHAR APP", WHITE, 2);
    canvas.text(374, 278, "ENCERRAR JANELA", WHITE, 1);

    canvas.text(34, 337, "CLIQUES:", MUTED, 1);
    draw_number(canvas, 112, 330, clicks, CYAN, 2);
    canvas.text(250, 337, "TECLAS ENTER:", MUTED, 1);
    draw_number(canvas, 360, 330, keyboard_count, CYAN, 2);
    canvas.text(34, 375, "ENTER SOMA  |  ESC FECHA", WHITE, 1);
}

fn draw_number(canvas: &mut Canvas, x: usize, y: usize, mut n: u32, color: u32, scale: usize) {
    let mut digits = [0u8; 10]; let mut len = 0;
    if n == 0 { digits[0] = b'0'; len = 1; }
    while n != 0 && len < digits.len() { digits[len] = b'0' + (n % 10) as u8; len += 1; n /= 10; }
    for i in 0..len { canvas.glyph(x + i * 6 * scale, y, digits[len - i - 1], color, scale); }
}

fn request_close() -> ! {
    let _ = app_protocol::send_parent(app_protocol::KIND_CLOSE_REQUEST, &[]);
    // O pai encerra o processo e limpa a janela depois de validar o pedido.
    // Permanecer vivo evita uma corrida entre exit local e o broker IPC.
    loop { sys::sleep_ms(1000); }
}

/// C3.175: a janela mora no App Server; eventos por porta, desenho na área compartilhada.
fn run_in_app_server(mut win: Window) -> u8 {
    println!("[fer-demo] janela {} no App Server ({}x{})", win.id, win.w, win.h);
    let mut canvas = Canvas { pixels: win.pixels().as_mut_ptr() };
    let (mut clicks, mut keyboard_count, mut button_down) = (0u32, 0u32, false);
    draw(&mut canvas, clicks, false, keyboard_count);
    win.invalidate_all();
    loop {
        let mut changed = false;
        let mut timeout = Some(100_000);
        while let Some(ev) = win.next_event(timeout) {
            timeout = Some(0);
            match ev {
                ToClient::Mouse { x, y, buttons, transit, .. } => {
                    let (x, y) = (x.max(0) as usize, y.max(0) as usize);
                    if transit == 0 && buttons & 1 != 0 && (218..312).contains(&y) {
                        if (30..310).contains(&x) { clicks = clicks.saturating_add(1); button_down = true; changed = true; }
                        else if (330..610).contains(&x) { drop(win); request_close(); }
                    }
                    if transit == 2 && button_down { button_down = false; changed = true; }
                }
                ToClient::Key { code, pressed: true, .. } => {
                    if code == 0x01 { drop(win); request_close(); }
                    if code == 0x1C || code == 0x39 { keyboard_count = keyboard_count.saturating_add(1); changed = true; }
                }
                ToClient::QuitRequested { .. } => { drop(win); request_close(); }
                _ => {}
            }
        }
        if changed {
            draw(&mut canvas, clicks, button_down, keyboard_count);
            win.invalidate_all();
        }
    }
}

fn main() -> u8 {
    println!("[fer-demo] iniciando aplicativo grafico de demonstracao");
    match Window::open("FerOS - App Demo", W, H, Edge::Top) {
        Ok(win) => return run_in_app_server(win),
        Err(e) => println!("[fer-demo] sem App Server ({:?}): janela pela GUI", e),
    }
    let (pixels, count) = match sys::app_surface_alloc(W, H) {
        Ok(v) => v,
        Err(e) => { println!("[fer-demo] falha ao alocar superficie: {}", e); return 2; }
    };
    let mut canvas = Canvas { pixels };
    if app_protocol::send_parent(app_protocol::KIND_HELLO, &[app_protocol::VERSION]) != 0 {
        println!("[fer-demo] aviso: HELLO IPC nao enviado");
    }
    let title = b"FerOS - App Demo";
    let _ = app_protocol::send_parent(app_protocol::KIND_TITLE, title);
    if app_protocol::publish_surface(pixels as u64, W, H).is_err() {
        println!("[fer-demo] compositor recusou registro da superficie"); return 3;
    }

    let mut clicks = 0u32;
    let mut keyboard_count = 0u32;
    let mut last_buttons = 0u8;
    let mut button_down = false;
    draw(&mut canvas, clicks, false, keyboard_count);
    if app_protocol::present_surface().is_err() { return 4; }
    println!("[fer-demo] superficie {}x{} ({} pixels) publicada", W, H, count);

    loop {
        let mut changed = false;
        while let Some(event) = app_protocol::poll_input() {
            match event {
                app_protocol::AppInput::Pointer { x, y, buttons } => {
                    let rising = buttons & 1 != 0 && last_buttons & 1 == 0;
                    last_buttons = buttons;
                    if rising && (218..312).contains(&(y as usize)) {
                        if (30..310).contains(&(x as usize)) { clicks = clicks.saturating_add(1); button_down = true; changed = true; }
                        else if (330..610).contains(&(x as usize)) { request_close(); }
                    }
                    if buttons & 1 == 0 && button_down { button_down = false; changed = true; }
                }
                app_protocol::AppInput::Key { code, pressed: true } => {
                    if code == 0x01 { request_close(); }
                    if code == 0x1C || code == 0x39 { keyboard_count = keyboard_count.saturating_add(1); changed = true; }
                }
                app_protocol::AppInput::Key { .. } => {}
                app_protocol::AppInput::Resize { .. } => {}
            }
        }
        if changed {
            draw(&mut canvas, clicks, button_down, keyboard_count);
            if app_protocol::present_surface().is_err() { println!("[fer-demo] erro ao apresentar quadro"); return 5; }
        }
        sys::sleep_ms(16);
    }
}
