//! # FerMedia Engine
//!
//! A camada de mídia do Fer: o mesmo mecanismo para o player de vídeos, o navegador e qualquer aplicativo. A ideia é a
//! do VA-API/Media Foundation: quem quer vídeo **pede** quadros e **apresenta** superfícies prontas. Quem decodifica é o
//! motor, num processo próprio (`media-svc`), e a interface nunca faz o trabalho pesado.
//!
//! ```text
//!   Navegador / Player de Vídeos / Aplicativos
//!                    │  proto (IPC: abrir, tocar, pular, quadro pronto, devolver)
//!   ┌────────────────┴──────────────── FerMedia Engine (media-svc) ─────────────────────────┐
//!   │  caps: escolhe o motor por codec/perfil      Hardware Decoder (Intel VDBox/MFX)        │
//!   │        (GPU primeiro; CPU de reserva)          gen9: anel do VCS, GGTT, comandos MFX   │
//!   │                                                h264: SPS/PPS/slice, POC, DPB, listas   │
//!   │                                              Software Decoder (mp3core: H.264, VP8,    │
//!   │                                                VP9, AV1 em Rust)                       │
//!   │  surface: pool fixo de superfícies NV12/I420, posse e cercas (o que a GPU já escreveu) │
//!   └────────────────┬───────────────────────────────────────────────────────────────────────┘
//!                    │  memória compartilhada (as superfícies, sem cópia entre processos)
//!   Video Processing (tile: Tile-Y → linhas; escala e BT.601 na passada do plano)
//!   Video Presenter (plano no framebuffer, sincronia pelo relógio de áudio, vsync)
//! ```
//!
//! Tudo aqui é lógica pura, sem `std`, testada no host. Quem toca o hardware é o `media-svc` (pelos traços de
//! `gpucore`), e o kernel só entrega o BAR0 da GPU e as páginas compartilhadas.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod arena;
pub mod bits;
pub mod caps;
pub mod gen9;
pub mod h264;
pub mod h265;
pub mod probe;
pub mod proto;
pub mod surface;
/// C3.179: sincronia com o audio (pular antes de decodificar, saltar ao quadro-chave).
pub mod sync;
pub mod tile;
pub mod vpe;
pub mod vp9;
pub mod vp9_tables;
