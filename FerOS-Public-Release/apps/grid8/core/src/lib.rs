//! **GRID8 para o FerOS** — a sinuca 8-ball em pixel art do Godot 4.7, portada para Rust sem a engine.
//!
//! Tudo que o jogo fazia continua: abertura animada, menu, partida contra a IA (fácil, médio, difícil), 2 jogadores
//! no mesmo aparelho, treino livre, 24 skins, opções, desfazer, sons e música sintetizados. A mesa, as bolas e os
//! tacos, que no Godot eram modelos 3D na placa de vídeo, aqui são desenhados em 3D por software, vistos de cima.
//! O modo online fica para uma próxima versão.
//!
//! O núcleo não depende do sistema: recebe tamanho, toques, teclas e tempo; devolve pixels e pedidos. Os testes
//! rodam no computador de desenvolvimento.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod ai;
pub mod app;
pub mod art;
pub mod ball3d;
pub mod cue3d;
pub mod font;
pub mod game;
pub mod gfx;
pub mod math;
pub mod physics;
pub mod settings;
pub mod skins;
pub mod sound;
pub mod table;

#[cfg(test)]
mod tests;

pub use app::{App, Request, SceneId};
pub use settings::Settings;
pub use sound::{Sfx, SoundCmd};
