//! **Sensores** do Surface Go 1 (rotação automática da tela). O acelerômetro não fica num I2C comum: ele mora atrás do
//! **Intel Integrated Sensor Hub** (ISH, PCI 8086:9D35 no chipset Sunrise Point-LP), um processador do próprio chipset
//! com firmware que já vem no BIOS. O caminho até a gravidade tem quatro camadas, cada uma num módulo:
//!
//! * [`ish`]    — IPC por registradores (campainhas e 32 registradores de mensagem de cada lado), a partida do firmware
//!                (pronto do host, acordar, aviso de reset) e o transporte ISHTP: mensagens de barramento (HBM) para
//!                enumerar e conectar clientes, fragmentos de até 124 bytes e créditos de controle de fluxo.
//! * [`hidc`]   — o cliente "HID sobre ISH": lista os dispositivos, lê os descritores, lê/escreve relatórios de
//!                propriedade (ligar o sensor, intervalo) e recebe os relatórios de entrada.
//! * [`sensor`] — descritor HID de sensores (página 0x20): acha o acelerômetro 3D, os eixos e as propriedades.
//! * [`orient`] — da gravidade para a rotação da tela (0/90/180/270), com histerese, tempo de confirmação e o
//!                tablet deitado ignorado.
//!
//! Nada aqui toca hardware: os registradores entram pelo trait [`ish::Regs`]. Os testes rodam o driver inteiro contra
//! um firmware simulado ([`sim`], só nos testes) que fala o mesmo protocolo.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod hidc;
pub mod ish;
pub mod orient;
pub mod sensor;

#[cfg(test)]
mod sim;
#[cfg(test)]
mod tests;
