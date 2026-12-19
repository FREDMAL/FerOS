//! Decodificador **AC-3** (Dolby Digital) e **E-AC-3** (Dolby Digital Plus) do `oxideav-ac3`, adaptado para o Fer.
//! A entrada é [`Decodificador`]: um pacote do contêiner → amostras `f32` intercaladas.
#![cfg_attr(not(feature = "std"), no_std)]
#![allow(dead_code, clippy::needless_range_loop)]
extern crate alloc;
#[allow(unused_imports)]
mod prelude {
    pub use alloc::{borrow::ToOwned, boxed::Box, format, string::{String, ToString}, vec, vec::Vec};
    #[cfg(not(feature = "std"))]
    pub use crate::nucleo::Mat;
}
use prelude::*;
#[allow(unused_macros)]
macro_rules! eprintln { () => {}; ($($t:tt)*) => { if false { let _ = alloc::format!($($t)*); } } }
#[allow(unused_macros)]
macro_rules! eprint { ($($t:tt)*) => { if false { let _ = alloc::format!($($t)*); } } }
pub(crate) mod padrao;
pub mod nucleo;
pub mod audblk;
pub mod bsi;
pub mod crc;
pub mod drc;
pub mod eac3;
pub mod imdct;
pub mod syncinfo;
pub mod tables;

use audblk::{Ac3State, MAX_CHANNELS, SAMPLES_PER_BLOCK};

/// O que saiu de um pacote. Canais na ordem do fluxo: pela disposição `acmod` (1 = C; 2 = L R; 3 = L C R; 4 = L R S;
/// 5 = L C R S; 6 = L R Ls Rs; 7 = L C R Ls Rs; 0 = dois monos), o LFE depois deles e, no E-AC-3 7.1, os extras no fim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bloco { pub taxa: u32, pub canais: usize, pub plenos: usize, pub acmod: u8, pub lfe: bool, /// Amostras por canal.
    pub amostras: usize }

#[derive(Default)]
pub struct Decodificador { ac3: Option<Box<Ac3State>>, eac3: eac3::Eac3DecoderState }

/// Cabeçalho de um pacote: (taxa, amostras por canal, é E-AC-3). `None` = não é AC-3.
pub fn cabeca(d: &[u8]) -> Option<(u32, usize, bool)> {
    if d.len() < 6 || d[0] != 0x0B || d[1] != 0x77 { return None; }
    if d[5] >> 3 <= bsi::MAX_BSID_BASE { return syncinfo::parse(d).ok().map(|s| (s.sample_rate, 1536, false)); }
    let mut br = nucleo::bits::BitReader::new(&d[2..]);
    let b = eac3::bsi::parse_with(&mut br).ok()?;
    Some((b.sample_rate, b.num_blocks as usize * SAMPLES_PER_BLOCK, true))
}

impl Decodificador {
    pub fn novo() -> Decodificador { let mut d = Decodificador::default(); d.eac3.set_s16_output(false); d }
    /// Depois de um salto.
    pub fn zera(&mut self) { *self = Decodificador::novo(); }
    /// Um pacote (um quadro AC-3, ou o independente e os dependentes do E-AC-3) → `out` (trocado, intercalado).
    pub fn decodifica(&mut self, d: &[u8], out: &mut Vec<f32>) -> Option<Bloco> {
        if d.len() < 6 { return None; }
        if d[5] >> 3 <= bsi::MAX_BSID_BASE {
            let si = syncinfo::parse(d).ok()?;
            let q = d.get(..si.frame_length as usize)?;
            let b = bsi::parse(&q[5..]).ok()?;
            let n = audblk::BLOCKS_PER_FRAME * SAMPLES_PER_BLOCK;
            let st = self.ac3.get_or_insert_with(|| Box::new(Ac3State::new()));
            let sobra: [[f32; SAMPLES_PER_BLOCK]; MAX_CHANNELS] = core::array::from_fn(|c| st.channels[c].delay);
            out.clear();
            out.resize(n * b.nchans as usize, 0.0);
            if audblk::decode_frame(st, &si, &b, q, out).is_err() {
                // quadro estragado: o original repete o anterior sumindo aos poucos
                for (c, s) in sobra.iter().enumerate() { st.channels[c].delay = *s; }
                audblk::conceal_frame(st, b.nfchans as usize, b.lfeon, out);
            }
            return Some(Bloco { taxa: si.sample_rate, canais: b.nchans as usize, plenos: b.nfchans as usize, acmod: b.acmod, lfe: b.lfeon, amostras: n });
        }
        let f = eac3::decode_eac3_packet_with_next(&mut self.eac3, d, None).ok()?;
        out.clear();
        out.extend_from_slice(self.eac3.indep_pcm_f32());
        (f.channels > 0 && out.len() == f.samples as usize * f.channels as usize)
            .then_some(Bloco { taxa: f.sample_rate, canais: f.channels as usize, plenos: f.nfchans as usize, acmod: f.acmod, lfe: f.lfeon, amostras: f.samples as usize })
    }
}
