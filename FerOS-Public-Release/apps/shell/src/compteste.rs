//! C22.8: teste do compositor (`fer.test.compositor=1`, usado por tools/qemu/test-compositor.py).
//! Com o display-svc dono da tela e em modo direto (sem janelas), abre uma janela de aplicativo por 5 s: o servidor
//! volta a compor, a interface vai para a camada e manda dano por retângulo; ao fechar, tudo volta ao modo direto.
use alloc::string::String;
use fer_rt::{println, sys};
use fer_window::client::Window;
use fer_window::desktop::Edge;

pub fn cmdline_has(word: &str) -> bool {
    let mut b = [0u8; 1024];
    let n = sys::boot_info(&mut b);
    n > 0 && String::from_utf8_lossy(&b[..(n as usize).min(b.len())]).lines()
        .any(|l| l.strip_prefix("cmdline=").is_some_and(|c| c.split_whitespace().any(|w| w == word)))
}

pub fn on() -> bool { cmdline_has("fer.test.compositor=1") }

pub struct CompTest { stage: u8, at: u64, win: Option<Window>, frames0: u64 }

impl CompTest {
    pub fn start(now: u64) -> Option<CompTest> { on().then(|| CompTest { stage: 0, at: now + 6000, win: None, frames0: 0 }) }

    /// `desk`: (modo direto?, quadros com dano mandados, pixels de dano somados, quadros de dano por retângulo).
    pub fn tick(&mut self, desk: Option<(bool, u64, u64, u64)>, shell: &mut fer_core::shell::Shell, now: u64) {
        if now < self.at { return; }
        let Some((direct, frames, px, rects)) = desk else { self.at = now + 500; return };
        match self.stage {
            0 => {
                if !direct { self.at = now + 500; return; }
                println!("[cteste] compositor em modo direto; abrindo uma janela de aplicativo");
                match Window::open("Teste do compositor", 320, 200, Edge::Right) {
                    Ok(mut w) => {
                        for (i, p) in w.pixels().iter_mut().enumerate() { *p = 0x0030_6090 + (i as u32 % 320); }
                        w.invalidate_all();
                        self.win = Some(w);
                        self.frames0 = frames;
                        self.stage = 1;
                        self.at = now + 5000;
                    }
                    Err(e) => { println!("[cteste] janela recusada: {:?}", e); self.stage = 9; }
                }
            }
            1 => {
                println!("[cteste] com a janela: modo direto={} quadros de dano={} (por retangulo {}), pixels de dano={}", direct, frames - self.frames0, rects, px);
                self.win = None; // fecha
                println!("[cteste] janela fechada");
                shell.request_redraw();
                self.stage = 2;
                self.at = now + 3000;
            }
            2 => { println!("[cteste] depois de fechar: modo direto={}", direct); self.stage = 9; }
            _ => {}
        }
    }
}
