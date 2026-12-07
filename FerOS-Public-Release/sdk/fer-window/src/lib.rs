//! C3.175 — **App Server** do FerOS no modelo do BeOS.
//!
//! As janelas moram num processo próprio (`app-server`), não nos aplicativos nem na GUI. Cada aplicativo desenha numa
//! **área** do kernel que ele cria e o servidor clona só para leitura; tudo o mais são **mensagens assíncronas por
//! portas**: o cliente pede ("crie a janela", "redesenhe este retângulo") sem esperar, o servidor manda eventos
//! (toque, tecla, "feche", "redimensionada") sem nunca bloquear num cliente lento.
//!
//! O que é lógica pura fica aqui e é testado no host: regiões e recorte ([`region`]), a pilha de janelas com as
//! **abas nas bordas** (em cima, à direita, embaixo, à esquerda, deslizáveis ao longo da borda) e o **empilhamento por
//! abas** ([`desktop`]), o desenho das decorações ([`decor`]), o compositor que só redesenha o dano e nunca pinta um
//! pixel duas vezes ([`compose`]) e o protocolo ([`proto`]). O cliente no estilo `BWindow` fica em [`client`]
//! (feature `rt`).
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod compose;
pub mod decor;
pub mod desktop;
pub mod font;
pub mod proto;
pub mod region;
pub mod screenmap;
#[cfg(all(feature = "rt", not(test)))]
pub mod client;
