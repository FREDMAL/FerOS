//! **Motor JavaScript do navegador do Fer** (no_std): léxico, parser (ES5 + o ES2015-2020 mais usado),
//! interpretador de árvore com heap de objetos, biblioteca padrão, expressões regulares, DOM com seletores CSS e as
//! APIs de página (`document`, `window`, eventos, timers, `localStorage`). Escrito para o Fer — não há motor JS
//! sem `std` para portar — e testado no host.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod ast;
pub mod bigint;
pub mod builtins;
pub mod dom;
pub mod lexer;
pub mod module;
pub mod page;
pub mod parser;
pub mod regex;
pub mod rt;
pub mod stack;
pub mod typed;
pub mod value;
pub mod vm;

pub use page::{Nav, Page, Step};
pub use rt::{set_clock, Rt};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_c29;
#[cfg(test)]
mod tests_c31;
