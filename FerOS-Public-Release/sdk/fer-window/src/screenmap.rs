//! C3.176 — **mapa da tela**: o App Server (dono da tela) publica numa área de uma página, que a GUI clona só para
//! leitura, onde estão as janelas dos aplicativos e se o vídeo da GUI está coberto. A GUI lê sem pedir nada (seqlock):
//! um toque dentro de uma janela vai para o servidor; fora, fica com ela; o vídeo só vai direto à tela se nada o cobre.
//!
//! Página (palavras de 32 bits): `[0]` sequência (ímpar = escrevendo), `[1]` sinais, `[2]` quantos retângulos,
//! `[3..]` retângulos (x, y, largura, altura em i16, dois por palavra).
use crate::region::Rect;
use core::sync::atomic::{AtomicU32, Ordering};

pub const WORDS: usize = 1024;
pub const MAX_RECTS: usize = (WORDS - 3) / 2;
/// O servidor está compondo a tela (a GUI é a camada de baixo).
pub const F_OWNER: u32 = 1;
/// O foco do teclado está numa janela de aplicativo.
pub const F_APP_FOCUS: u32 = 2;
/// Alguma janela cobre o retângulo do vídeo da GUI: o vídeo vai pelo canvas (RGB), não direto à tela.
pub const F_OVERLAY_COVERED: u32 = 4;
/// C22.8: nenhuma janela de aplicativo: a GUI escreve direto na tela (zero cópia extra) e o servidor não compõe.
pub const F_DIRECT: u32 = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot { pub flags: u32, pub rects: alloc::vec::Vec<Rect> }

impl Snapshot {
    pub fn owner(&self) -> bool { self.flags & F_OWNER != 0 }
    pub fn app_focus(&self) -> bool { self.flags & F_APP_FOCUS != 0 }
    pub fn overlay_covered(&self) -> bool { self.flags & F_OVERLAY_COVERED != 0 }
    /// C22.8: a GUI pode apresentar direto na tela (o servidor está sem janelas de aplicativo).
    pub fn direct(&self) -> bool { self.flags & F_DIRECT != 0 }
    pub fn hit(&self, x: i32, y: i32) -> bool { self.rects.iter().any(|r| r.contains(x, y)) }
}

/// Vista do mapa sobre a memória da área (`WORDS` palavras alinhadas).
pub struct Map<'a> { w: &'a [AtomicU32] }

impl<'a> Map<'a> {
    pub fn new(w: &'a [AtomicU32]) -> Option<Map<'a>> { (w.len() >= WORDS).then_some(Map { w }) }
    /// # Safety
    /// `p` aponta para `WORDS` palavras alinhadas que vivem por `'a` (a área mapeada).
    pub unsafe fn from_ptr(p: *mut u32) -> Map<'a> { Map { w: core::slice::from_raw_parts(p as *const AtomicU32, WORDS) } }

    /// Escritor (só o servidor).
    pub fn publish(&self, flags: u32, rects: &[Rect]) {
        let seq = self.w[0].load(Ordering::Relaxed);
        self.w[0].store(seq.wrapping_add(1) | 1, Ordering::Release);
        core::sync::atomic::fence(Ordering::Release);
        let n = rects.len().min(MAX_RECTS);
        self.w[1].store(flags, Ordering::Relaxed);
        self.w[2].store(n as u32, Ordering::Relaxed);
        for (i, r) in rects[..n].iter().enumerate() {
            let pack = |a: i32, b: i32| (a.clamp(-32768, 32767) as i16 as u16 as u32) | (b.clamp(-32768, 32767) as i16 as u16 as u32) << 16;
            self.w[3 + 2 * i].store(pack(r.x, r.y), Ordering::Relaxed);
            self.w[4 + 2 * i].store(pack(r.w, r.h), Ordering::Relaxed);
        }
        core::sync::atomic::fence(Ordering::Release);
        self.w[0].store((seq | 1).wrapping_add(1) & !1, Ordering::Release);
    }

    /// Leitor (a GUI). `None` = o servidor está escrevendo agora (tente de novo).
    pub fn read(&self) -> Option<Snapshot> {
        let s0 = self.w[0].load(Ordering::Acquire);
        if s0 & 1 == 1 { return None; }
        let flags = self.w[1].load(Ordering::Relaxed);
        let n = (self.w[2].load(Ordering::Relaxed) as usize).min(MAX_RECTS);
        let mut rects = alloc::vec::Vec::with_capacity(n);
        let un = |v: u32| (v as u16 as i16 as i32, (v >> 16) as u16 as i16 as i32);
        for i in 0..n {
            let ((x, y), (w, h)) = (un(self.w[3 + 2 * i].load(Ordering::Relaxed)), un(self.w[4 + 2 * i].load(Ordering::Relaxed)));
            rects.push(Rect::new(x, y, w, h));
        }
        core::sync::atomic::fence(Ordering::Acquire);
        (self.w[0].load(Ordering::Relaxed) == s0).then_some(Snapshot { flags, rects })
    }
    pub fn read_retry(&self) -> Snapshot {
        for _ in 0..64 { if let Some(s) = self.read() { return s; } core::hint::spin_loop(); }
        Snapshot::default()
    }
}

/// Para onde vai um evento de ponteiro na GUI quando o servidor é dono da tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Para o servidor (está numa janela de aplicativo, ou o arrasto começou numa).
    Server,
    /// Para o shell da GUI.
    Shell,
    /// Para o shell, e o servidor tira o foco das janelas (toque no fundo).
    ShellUnfocus,
}

/// Captura: um arrasto que começou numa janela continua indo ao servidor até soltar, mesmo saindo dela.
#[derive(Clone, Copy, Debug, Default)]
pub struct Router { captured: bool, down: bool }

impl Router {
    pub fn pointer(&mut self, map: &Snapshot, x: i32, y: i32, buttons: u8) -> Route {
        let pressed = buttons & 3 != 0;
        let rising = pressed && !self.down;
        self.down = pressed;
        if !map.owner() { self.captured = false; return Route::Shell; }
        if rising { self.captured = map.hit(x, y); return if self.captured { Route::Server } else if map.app_focus() { Route::ShellUnfocus } else { Route::Shell }; }
        if self.captured { if !pressed { self.captured = false; } return Route::Server; }
        Route::Shell
    }
    pub fn captured(&self) -> bool { self.captured }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn seqlock_round_trip_and_routing_with_capture() {
        let mem: Vec<AtomicU32> = (0..WORDS).map(|_| AtomicU32::new(0)).collect();
        let m = Map::new(&mem).unwrap();
        assert_eq!(m.read(), Some(Snapshot::default()));
        let rects = [Rect::new(100, 80, 300, 200), Rect::new(-10, 700, 60, 20)];
        m.publish(F_OWNER | F_APP_FOCUS, &rects);
        let s = m.read().unwrap();
        assert_eq!(s.rects, rects.to_vec());
        assert!(s.owner() && s.app_focus() && !s.overlay_covered());
        mem[0].fetch_or(1, Ordering::Relaxed);
        assert_eq!(m.read(), None, "escrevendo: o leitor tenta de novo");
        mem[0].fetch_add(1, Ordering::Relaxed);
        let mut r = Router::default();
        assert_eq!(r.pointer(&s, 150, 100, 1), Route::Server, "toque na janela");
        assert_eq!(r.pointer(&s, 900, 600, 1), Route::Server, "arrasto que saiu da janela continua no servidor");
        assert_eq!(r.pointer(&s, 900, 600, 0), Route::Server, "o soltar tambem");
        assert_eq!(r.pointer(&s, 900, 600, 1), Route::ShellUnfocus, "toque no fundo tira o foco do app");
        assert_eq!(r.pointer(&s, 910, 600, 1), Route::Shell);
        assert_eq!(r.pointer(&s, 910, 600, 0), Route::Shell);
        let off = Snapshot::default();
        assert_eq!(r.pointer(&off, 150, 100, 1), Route::Shell, "sem servidor dono da tela, tudo e da GUI");
    }
}
