//! Nucleo grafico do shell Fer portado para `no_std` (+ `alloc`).
//! Entrada: ponteiro/teclas/tempo; saida: framebuffer ARGB. Sem I/O, sem std, sem relogio.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod vpace;
/// C22.10: o relógio de quadros único da interface (prazo, alvo da animação, cadência, regra do feixe, dano).
pub mod compasso;
pub mod pacer;
pub mod anim;
pub mod bootanim;
pub mod calendar;
pub mod display;
pub mod fileicons;
pub mod fsjobs;
/// C21: regra de recriação dos serviços que caem (auto-recuperação).
pub mod supervisor;
pub mod fmath;
pub mod gfx;
pub mod theme;
pub mod icons;
pub mod keymap;
pub mod present;
/// C22.4: brilho e volume guardados no disco e quando gravar.
pub mod prefs;
/// C22.6: Wi-Fi ligado/desligado e a rede guardados entre um boot e outro.
pub mod wifi_auto;
/// C22.4: imagem sem perdas (QOI) para guardar no disco a foto do papel de parede.
pub mod qoi;
pub mod rotanim;
/// C3.183: a GUI injeta o relógio (ms) que dá prazo em tempo real aos scripts das páginas.
pub use jscore::set_clock as set_js_clock;
pub mod shell;
pub mod sound;
pub mod wallpaper;
pub mod webproto;
pub mod filesproto;
