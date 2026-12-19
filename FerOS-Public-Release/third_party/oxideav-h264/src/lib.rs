//! Decodificador H.264 completo do `oxideav-h264` (8 a 14 bits, 4:2:0/4:2:2/4:4:4, entrelaçado), adaptado para o Fer.
//! O Fer o usa só para o que o decodificador rápido de 8 bits (`rusty_h264`) não faz. A entrada é [`Decodificador`].
#![no_std]
#![allow(dead_code)]
extern crate alloc;
/// Testes no host (vários fios): travas de verdade.
#[cfg(feature = "std")]
extern crate std;
#[allow(unused_imports)]
mod prelude { pub use alloc::{borrow::ToOwned, boxed::Box, format, string::{String, ToString}, vec, vec::Vec}; }
use prelude::*;
/// Os rastros de depuração do original iam para o terminal.
#[allow(unused_macros)]
macro_rules! eprintln { ($($t:tt)*) => { if false { let _ = alloc::format!($($t)*); } } }
pub(crate) mod padrao;
pub mod nucleo;

pub(crate) mod bitstream;
pub(crate) mod cabac;
pub(crate) mod cabac_ctx;
pub(crate) mod cavlc;
pub mod deblock;
pub mod decoder;
pub mod dpb_output;
pub mod frame_thread;
pub mod inter_pred;
pub mod intra_pred;
pub mod macroblock_layer;
pub mod mb_address;
pub mod mb_grid;
pub(crate) mod mc;
pub mod mv_deriv;
pub mod nal;
pub mod non_vcl;
pub(crate) mod out_shape;
pub mod picture;
pub mod poc;
pub mod pps;
pub mod reconstruct;
pub mod ref_list;
pub mod ref_store;
pub mod sample_plane;
pub mod scaling_list;
pub mod simd;
pub mod slice_data;
pub mod slice_header;
pub mod sp_transform;
pub mod sps;
pub mod sps_extension;
pub mod subset_sps;
pub mod transform;
pub mod vui;
pub mod h264_decoder;

/// §D.2.8 — recovery_point (o único SEI que o decodificador lê).
pub(crate) fn recovery_frame_cnt(payload: &[u8]) -> Option<u32> { bitstream::BitReader::new(payload).ue().ok() }

/// Um quadro pronto, em ordem de exibição. Acima de 8 bits as amostras são `u16` little-endian. Sem cor: só o plano Y.
pub struct Quadro { pub pts: i64, pub largura: u32, pub altura: u32, pub bits: u32, /// Subamostragem da cor: 4:2:0 = (1, 1), 4:2:2 = (1, 0), 4:4:4 = (0, 0).
    pub sub: (u32, u32), pub planos: Vec<nucleo::VideoPlane> }

pub struct Decodificador(h264_decoder::H264CodecDecoder);
impl Default for Decodificador { fn default() -> Self { Decodificador(h264_decoder::H264CodecDecoder::new(nucleo::CodecId)) } }
impl Decodificador {
    /// `avcc` = o registro `avcC` do MP4 ou do Matroska.
    pub fn novo(avcc: &[u8]) -> Result<Decodificador, nucleo::Error> {
        let mut d = h264_decoder::H264CodecDecoder::new(nucleo::CodecId);
        d.consume_extradata(avcc)?;
        Ok(Decodificador(d))
    }
    /// Uma amostra do contêiner (NALs com prefixo de tamanho); devolve os quadros que ficaram prontos.
    pub fn decodifica(&mut self, amostra: &[u8], pts: i64) -> Result<Vec<Quadro>, nucleo::Error> {
        let r = self.0.manda(amostra, pts);
        let q = self.prontos();
        r.map(|_| q)
    }
    /// Fim do fluxo: os que esperavam a vez.
    pub fn esvazia(&mut self) -> Vec<Quadro> { let _ = self.0.acaba(); self.prontos() }
    fn prontos(&mut self) -> Vec<Quadro> {
        use nucleo::PixelFormat::*;
        let mut v = Vec::new();
        while let Ok((f, s)) = self.0.receive_shaped() {
            let (bits, sub) = match s.pixel_format {
                Some(Gray8 | Yuv420P) => (8, (1, 1)), Some(Yuv422P) => (8, (1, 0)), Some(Yuv444P) => (8, (0, 0)),
                Some(Gray10Le | Yuv420P10Le) => (10, (1, 1)), Some(Yuv422P10Le) => (10, (1, 0)), Some(Yuv444P10Le) => (10, (0, 0)),
                Some(Gray12Le | Yuv420P12Le) => (12, (1, 1)), Some(Yuv422P12Le) => (12, (1, 0)), Some(Yuv444P12Le) => (12, (0, 0)),
                None => continue, // 9/11/13/14 bits ou luz e cor com profundidades diferentes: não existe em vídeo de gente
            };
            v.push(Quadro { pts: f.pts.unwrap_or(0), largura: s.width, altura: s.height, bits, sub, planos: f.planes });
        }
        v
    }
}
