//! Toque (Surface Go 1): a tela e um painel ELAN (04F3:261A) ligado por **I2C-HID** a um controlador I2C DesignWare
//! do chipset (LPSS, PCI 8086:9D60..9D65). Nada aqui toca hardware de verdade: o acesso aos registradores entra pelo
//! trait [`dw::Bus`], entao toda a logica roda (e e testada) no host com um controlador/dispositivo simulados.
//!
//! * [`dw`]    - controlador I2C mestre (polling, 100 kHz, 7 bits): varredura do barramento e transacoes.
//! * [`hid`]   - parser de descritor de relatorio HID + extracao de contatos (dedo primario).
//! * [`ihid`]  - protocolo I2C-HID (descritor, reset, power-on, leitura de relatorios).
//! * [`probe`] - orquestracao: acha o painel num controlador e produz o relatorio de diagnostico.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod dw;
pub mod hid;
pub mod ihid;
pub mod probe;
pub mod watch;

#[cfg(test)]
mod tests;
