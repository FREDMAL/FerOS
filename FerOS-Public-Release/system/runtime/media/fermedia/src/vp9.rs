//! VP9: o que o aplicativo VA-API entrega pronto ao driver e que o HCP da Intel precisa receber do FerMedia.
//!
//! * superquadros (o alt-ref escondido + o quadro mostrado num pacote só do WebM);
//! * o **cabeçalho não comprimido** inteiro (o comprimido o próprio HCP lê e aplica nas probabilidades);
//! * o estado que atravessa quadros: os 8 espaços de referência (superfície e tamanho), os deltas do filtro de laço e
//!   os dados de segmentação;
//! * os parâmetros por segmento que o HCP recebe já calculados: quantizadores (tabelas do VP9) e níveis do filtro por
//!   referência e modo (como o libvpx/ffmpeg calculam).
use crate::bits::{Bits, Eof};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { Bitstream, Unsupported(&'static str) }
impl From<Eof> for Error { fn from(_: Eof) -> Self { Error::Bitstream } }

/// Divide um pacote em quadros (índice de superquadro no fim, se houver).
pub fn split_superframe(d: &[u8]) -> Vec<&[u8]> {
    let Some(&marker) = d.last() else { return Vec::new() };
    if marker & 0xE0 == 0xC0 {
        let frames = (marker & 7) as usize + 1;
        let mag = ((marker >> 3) & 3) as usize + 1;
        let idx = 2 + mag * frames;
        if d.len() >= idx && d[d.len() - idx] == marker {
            let mut out = Vec::new();
            let mut off = 0usize;
            let base = d.len() - idx + 1;
            for k in 0..frames {
                let mut sz = 0usize;
                for b in 0..mag { sz |= (d[base + k * mag + b] as usize) << (8 * b); }
                if off + sz > d.len() - idx { break; }
                if sz > 0 { out.push(&d[off..off + sz]); }
                off += sz;
            }
            return out;
        }
    }
    alloc::vec![d]
}

pub const INTRA_FRAME: usize = 0;
pub const LAST_FRAME: usize = 1;
pub const GOLDEN_FRAME: usize = 2;
pub const ALTREF_FRAME: usize = 3;

/// Dados de um segmento (recursos ALT_Q, ALT_LF, REF, SKIP).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SegFeature { pub alt_q: Option<i32>, pub alt_lf: Option<i32>, pub ref_frame: Option<u8>, pub skip: bool }

/// Segmentação (persiste entre quadros).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segmentation {
    pub enabled: bool,
    pub update_map: bool,
    pub temporal_update: bool,
    pub abs_delta: bool,
    pub tree_probs: [u8; 7],
    pub pred_probs: [u8; 3],
    pub features: [SegFeature; 8],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameHeader {
    pub profile: u8,
    pub show_existing_frame: bool,
    pub frame_to_show: u8,
    /// 0 = quadro-chave.
    pub frame_type: u8,
    pub show_frame: bool,
    pub error_resilient: bool,
    pub intra_only: bool,
    pub reset_frame_context: u8,
    pub bit_depth: u8,
    pub refresh_frame_flags: u8,
    pub ref_frame_idx: [u8; 3],
    pub sign_bias: [bool; 4],
    pub width: u32,
    pub height: u32,
    pub allow_high_precision_mv: bool,
    /// Filtro de interpolação no código do libvpx/VA-API (0 normal, 1 suave, 2 nítido, 3 bilinear, 4 alternável).
    pub interp_filter: u8,
    pub refresh_frame_context: bool,
    pub frame_parallel: bool,
    pub frame_context_idx: u8,
    pub filter_level: u8,
    pub sharpness: u8,
    pub lf_delta_enabled: bool,
    pub base_q_idx: u8,
    pub delta_q_y_dc: i8,
    pub delta_q_uv_dc: i8,
    pub delta_q_uv_ac: i8,
    pub lossless: bool,
    pub log2_tile_cols: u8,
    pub log2_tile_rows: u8,
    /// Tamanho do cabeçalho comprimido (`first_partition_size` no VA-API).
    pub compressed_size: u16,
    /// Bytes do cabeçalho não comprimido (com os bits de alinhamento).
    pub uncompressed_bytes: u32,
}

impl FrameHeader { pub fn key(&self) -> bool { self.frame_type == 0 } pub fn intra(&self) -> bool { self.key() || self.intra_only } }

/// Um espaço de referência: superfície e tamanho do quadro que está nela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefSlot { pub surface: Option<usize>, pub width: u32, pub height: u32 }

/// O que atravessa os quadros.
#[derive(Clone, Debug)]
pub struct State {
    pub slots: [RefSlot; 8],
    pub ref_deltas: [i8; 4],
    pub mode_deltas: [i8; 2],
    pub seg: Segmentation,
}
impl Default for State { fn default() -> Self { State { slots: [RefSlot::default(); 8], ref_deltas: [1, 0, -1, -1], mode_deltas: [0, 0], seg: Segmentation::default() } } }

fn su(b: &mut Bits, n: u32) -> Result<i32, Error> { let v = b.u(n)? as i32; Ok(if b.u1()? { -v } else { v }) }
fn delta_q(b: &mut Bits) -> Result<i8, Error> { Ok(if b.u1()? { su(b, 4)? as i8 } else { 0 }) }

/// Lê o cabeçalho não comprimido e atualiza o estado persistente (deltas, segmentação). Não mexe nos espaços de
/// referência (isso é depois de decodificar: [`State::refresh`]).
pub fn parse_header(d: &[u8], st: &mut State) -> Result<FrameHeader, Error> {
    let mut b = Bits::new(d);
    let mut h = FrameHeader { bit_depth: 8, ..Default::default() };
    if b.u(2)? != 2 { return Err(Error::Bitstream); }
    let lo = b.u1()? as u8;
    let hi = b.u1()? as u8;
    h.profile = (hi << 1) | lo;
    if h.profile == 3 { b.u1()?; }
    h.show_existing_frame = b.u1()?;
    if h.show_existing_frame { h.frame_to_show = b.u(3)? as u8; h.uncompressed_bytes = 1; return Ok(h); }
    h.frame_type = b.u1()? as u8;
    h.show_frame = b.u1()?;
    h.error_resilient = b.u1()?;
    let color_config = |b: &mut Bits, h: &mut FrameHeader| -> Result<(), Error> {
        if h.profile >= 2 { h.bit_depth = if b.u1()? { 12 } else { 10 }; }
        let cs = b.u(3)?;
        if cs != 7 {
            b.u1()?; // color_range
            if h.profile == 1 || h.profile == 3 { let (sx, sy) = (b.u1()?, b.u1()?); b.u1()?; if sx && sy { return Err(Error::Unsupported("VP9 4:2:0 declarado no perfil 1/3")); } return Err(Error::Unsupported("VP9 4:2:2/4:4:4")); }
        } else {
            if h.profile == 1 || h.profile == 3 { b.u1()?; }
            return Err(Error::Unsupported("VP9 RGB"));
        }
        Ok(())
    };
    let frame_size = |b: &mut Bits, h: &mut FrameHeader| -> Result<(), Error> {
        h.width = b.u(16)? + 1;
        h.height = b.u(16)? + 1;
        Ok(())
    };
    let render_size = |b: &mut Bits| -> Result<(), Error> { if b.u1()? { b.u(16)?; b.u(16)?; } Ok(()) };
    if h.frame_type == 0 {
        if b.u(24)? != 0x49_83_42 { return Err(Error::Bitstream); }
        color_config(&mut b, &mut h)?;
        frame_size(&mut b, &mut h)?;
        render_size(&mut b)?;
        h.refresh_frame_flags = 0xFF;
    } else {
        if !h.show_frame { h.intra_only = b.u1()?; }
        if !h.error_resilient { h.reset_frame_context = b.u(2)? as u8; }
        if h.intra_only {
            if b.u(24)? != 0x49_83_42 { return Err(Error::Bitstream); }
            if h.profile > 0 { color_config(&mut b, &mut h)?; }
            h.refresh_frame_flags = b.u(8)? as u8;
            frame_size(&mut b, &mut h)?;
            render_size(&mut b)?;
        } else {
            h.refresh_frame_flags = b.u(8)? as u8;
            for i in 0..3 { h.ref_frame_idx[i] = b.u(3)? as u8; h.sign_bias[LAST_FRAME + i] = b.u1()?; }
            let mut found = false;
            for i in 0..3 {
                if b.u1()? { let s = st.slots[h.ref_frame_idx[i] as usize]; h.width = s.width; h.height = s.height; found = true; break; }
            }
            if !found { frame_size(&mut b, &mut h)?; }
            if h.width == 0 || h.height == 0 { return Err(Error::Bitstream); }
            render_size(&mut b)?;
            h.allow_high_precision_mv = b.u1()?;
            // literal_to_filter do VP9: [suave, normal, nítido, bilinear] no código do libvpx
            h.interp_filter = if b.u1()? { 4 } else { [1u8, 0, 2, 3][b.u(2)? as usize] };
        }
    }
    if !h.error_resilient { h.refresh_frame_context = b.u1()?; h.frame_parallel = b.u1()?; } else { h.frame_parallel = true; }
    h.frame_context_idx = b.u(2)? as u8;
    if h.intra() || h.error_resilient {
        // setup_past_independence
        st.ref_deltas = [1, 0, -1, -1];
        st.mode_deltas = [0, 0];
        st.seg.features = [SegFeature::default(); 8];
        st.seg.abs_delta = false;
    }
    // loop_filter_params
    h.filter_level = b.u(6)? as u8;
    h.sharpness = b.u(3)? as u8;
    h.lf_delta_enabled = b.u1()?;
    if h.lf_delta_enabled && b.u1()? {
        for i in 0..4 { if b.u1()? { st.ref_deltas[i] = su(&mut b, 6)? as i8; } }
        for i in 0..2 { if b.u1()? { st.mode_deltas[i] = su(&mut b, 6)? as i8; } }
    }
    // quantization_params
    h.base_q_idx = b.u(8)? as u8;
    h.delta_q_y_dc = delta_q(&mut b)?;
    h.delta_q_uv_dc = delta_q(&mut b)?;
    h.delta_q_uv_ac = delta_q(&mut b)?;
    h.lossless = h.base_q_idx == 0 && h.delta_q_y_dc == 0 && h.delta_q_uv_dc == 0 && h.delta_q_uv_ac == 0;
    // segmentation_params
    st.seg.enabled = b.u1()?;
    st.seg.update_map = false;
    st.seg.temporal_update = false;
    if st.seg.enabled {
        st.seg.update_map = b.u1()?;
        if st.seg.update_map {
            for p in st.seg.tree_probs.iter_mut() { *p = if b.u1()? { b.u(8)? as u8 } else { 255 }; }
            st.seg.temporal_update = b.u1()?;
            for p in st.seg.pred_probs.iter_mut() { *p = if st.seg.temporal_update && b.u1()? { b.u(8)? as u8 } else { 255 }; }
        }
        if b.u1()? {
            st.seg.abs_delta = b.u1()?;
            for f in st.seg.features.iter_mut() {
                *f = SegFeature::default();
                if b.u1()? { f.alt_q = Some(su(&mut b, 8)?); }
                if b.u1()? { f.alt_lf = Some(su(&mut b, 6)?); }
                if b.u1()? { f.ref_frame = Some(b.u(2)? as u8); }
                f.skip = b.u1()?;
            }
        }
    }
    // tile_info
    let sb_cols = h.width.div_ceil(64);
    let mut min_log2 = 0u8;
    while (64u32 << min_log2) < sb_cols { min_log2 += 1; }
    let mut max_log2 = 1u8;
    while (sb_cols >> max_log2) >= 4 { max_log2 += 1; }
    max_log2 -= 1;
    h.log2_tile_cols = min_log2;
    while h.log2_tile_cols < max_log2 { if b.u1()? { h.log2_tile_cols += 1; } else { break; } }
    h.log2_tile_rows = b.u1()? as u8;
    if h.log2_tile_rows == 1 { h.log2_tile_rows += b.u1()? as u8; }
    h.compressed_size = b.u(16)? as u16;
    h.uncompressed_bytes = b.pos().div_ceil(8) as u32;
    if h.compressed_size == 0 { return Err(Error::Bitstream); }
    Ok(h)
}

impl State {
    /// Depois de decodificar: os espaços marcados em `refresh_frame_flags` passam a apontar para `surface`.
    /// Devolve as superfícies que deixaram de estar em qualquer espaço (o chamador solta a referência).
    pub fn refresh(&mut self, h: &FrameHeader, surface: usize) -> Vec<usize> {
        let before: Vec<usize> = self.slots.iter().filter_map(|s| s.surface).collect();
        for i in 0..8 { if h.refresh_frame_flags & (1 << i) != 0 { self.slots[i] = RefSlot { surface: Some(surface), width: h.width, height: h.height }; } }
        let mut gone = Vec::new();
        for s in before { if !self.slots.iter().any(|x| x.surface == Some(s)) && !gone.contains(&s) { gone.push(s); } }
        gone
    }
    /// Quantos espaços usam a superfície (para contar referências).
    pub fn uses(&self, surface: usize) -> usize { self.slots.iter().filter(|s| s.surface == Some(surface)).count() }
    /// Pulo: esquece tudo.
    pub fn reset(&mut self) -> Vec<usize> {
        let mut v: Vec<usize> = Vec::new();
        for s in self.slots.iter().filter_map(|s| s.surface) { if !v.contains(&s) { v.push(s); } }
        *self = State::default();
        v
    }
}

/// Parâmetros de um segmento como o `HCP_VP9_SEGMENT_STATE` recebe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SegParams {
    pub ref_enabled: bool,
    pub ref_frame: u8,
    pub skip: bool,
    /// `[ref][modo]` (ref 0 = intra).
    pub filter_level: [[u8; 2]; 4],
    pub luma_dc: u16,
    pub luma_ac: u16,
    pub chroma_dc: u16,
    pub chroma_ac: u16,
}

fn q(t: &[u16; 256], i: i32) -> u16 { t[i.clamp(0, 255) as usize] }

/// Calcula os parâmetros de cada segmento (1 sem segmentação, 8 com). Só 8 bits (perfil 0).
pub fn segment_params(h: &FrameHeader, st: &State) -> Vec<SegParams> {
    use crate::vp9_tables::{QUANT_AC_10, QUANT_AC_8, QUANT_DC_10, QUANT_DC_8};
    let (dc, ac) = if h.bit_depth == 10 { (&QUANT_DC_10, &QUANT_AC_10) } else { (&QUANT_DC_8, &QUANT_AC_8) };
    let n = if st.seg.enabled { 8 } else { 1 };
    (0..n).map(|s| {
        let f = if st.seg.enabled { st.seg.features[s] } else { SegFeature::default() };
        let qidx = match f.alt_q { Some(v) if st.seg.abs_delta => v, Some(v) => h.base_q_idx as i32 + v, None => h.base_q_idx as i32 }.clamp(0, 255);
        let lvl = match f.alt_lf { Some(v) if st.seg.abs_delta => v, Some(v) => h.filter_level as i32 + v, None => h.filter_level as i32 }.clamp(0, 63);
        let mut fl = [[lvl as u8; 2]; 4];
        if h.lf_delta_enabled {
            let scale = 1 << (lvl >> 5);
            let intra = (lvl + st.ref_deltas[INTRA_FRAME] as i32 * scale).clamp(0, 63) as u8;
            fl[INTRA_FRAME] = [intra, intra];
            for r in LAST_FRAME..=ALTREF_FRAME {
                for m in 0..2 { fl[r][m] = (lvl + st.ref_deltas[r] as i32 * scale + st.mode_deltas[m] as i32 * scale).clamp(0, 63) as u8; }
            }
        }
        SegParams {
            ref_enabled: f.ref_frame.is_some(), ref_frame: if h.intra() { 0 } else { f.ref_frame.unwrap_or(0) }, skip: f.skip,
            filter_level: if h.filter_level == 0 { [[0; 2]; 4] } else { fl },
            luma_dc: q(dc, qidx + h.delta_q_y_dc as i32), luma_ac: q(ac, qidx),
            chroma_dc: q(dc, qidx + h.delta_q_uv_dc as i32), chroma_ac: q(ac, qidx + h.delta_q_uv_ac as i32),
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    fn field(line: &str, k: &str) -> Option<i64> { line.split(' ').find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('='))).and_then(|v| v.parse().ok()) }

    /// Todos os quadros dos WebM de teste (com superquadros e alt-ref escondido) iguais ao `trace_headers` do ffmpeg.
    #[test]
    fn vp9_headers_match_ffmpeg_trace_headers() {
        for name in ["vid_vp9", "vid_vp9odd"] {
            let dir = env!("CARGO_MANIFEST_DIR");
            let data = std::fs::read(std::format!("{dir}/../mp3core/testdata/{name}.webm")).unwrap();
            let expect: std::vec::Vec<String> = std::fs::read_to_string(std::format!("{dir}/testdata/{name}.vp9frames")).unwrap().lines().map(String::from).collect();
            let mut src = mp3core::Mem(&data);
            let m = mp3core::mkv::probe(&mut src).unwrap();
            let t = m.video().unwrap().clone();
            let idx = mp3core::mkv::index(&mut src, t.number).unwrap();
            let mut st = State::default();
            let mut k = 0;
            let mut surf = 0usize;
            for fr in idx.frames.iter() {
                let pkt = &data[fr.off as usize..fr.off as usize + fr.len as usize];
                for f in split_superframe(pkt) {
                    let h = parse_header(f, &mut st).unwrap_or_else(|e| panic!("{name} #{k}: {e:?}"));
                    let e = &expect[k];
                    let chk = |key: &str, got: i64| { if let Some(v) = field(e, key) { assert_eq!(got, v, "{name} #{k} {key}"); } };
                    chk("show_existing_frame", h.show_existing_frame as i64);
                    if !h.show_existing_frame {
                        chk("frame_type", h.frame_type as i64);
                        chk("show_frame", h.show_frame as i64);
                        chk("error_resilient_mode", h.error_resilient as i64);
                        chk("intra_only", h.intra_only as i64);
                        chk("reset_frame_context", h.reset_frame_context as i64);
                        chk("refresh_frame_flags", h.refresh_frame_flags as i64);
                        chk("refresh_frame_context", h.refresh_frame_context as i64);
                        chk("frame_parallel_decoding_mode", h.frame_parallel as i64);
                        chk("frame_context_idx", h.frame_context_idx as i64);
                        chk("loop_filter_level", h.filter_level as i64);
                        chk("loop_filter_sharpness", h.sharpness as i64);
                        chk("base_q_idx", h.base_q_idx as i64);
                        chk("segmentation_enabled", st.seg.enabled as i64);
                        chk("tile_rows_log2", h.log2_tile_rows as i64);
                        chk("header_size_in_bytes", h.compressed_size as i64);
                        chk("allow_high_precision_mv", h.allow_high_precision_mv as i64);
                        chk("w", h.width as i64);
                        chk("h", h.height as i64);
                        let refs: String = h.ref_frame_idx.iter().map(|r| std::format!("{r}")).collect::<std::vec::Vec<_>>().join(",");
                        if !h.intra() { assert!(e.ends_with(&std::format!("refs={refs}")), "{name} #{k}: refs {refs} / {e}"); }
                        let _ = st.refresh(&h, surf);
                        surf += 1;
                    }
                    chk("uncomp_bytes", h.uncompressed_bytes as i64);
                    k += 1;
                }
            }
            assert_eq!(k, expect.len(), "{name}: todos os quadros");
        }
    }

    #[test]
    fn segment_parameters_follow_libvpx() {
        let h = FrameHeader { base_q_idx: 60, filter_level: 40, lf_delta_enabled: true, delta_q_y_dc: -2, delta_q_uv_ac: 3, frame_type: 1, ..Default::default() };
        let mut st = State::default();
        let p = segment_params(&h, &st);
        assert_eq!(p.len(), 1);
        use crate::vp9_tables::{QUANT_AC_8, QUANT_DC_8};
        assert_eq!((p[0].luma_dc, p[0].luma_ac, p[0].chroma_ac), (QUANT_DC_8[58], QUANT_AC_8[60], QUANT_AC_8[63]));
        // nível 40 >= 32: deltas valem em dobro. intra: 40 + 1*2; last: 40 + 0; golden: 40 - 2; modo 1 (delta 0)
        assert_eq!(p[0].filter_level[INTRA_FRAME], [42, 42]);
        assert_eq!(p[0].filter_level[LAST_FRAME], [40, 40]);
        assert_eq!(p[0].filter_level[GOLDEN_FRAME], [38, 38]);
        st.seg.enabled = true;
        st.seg.features[3].alt_q = Some(-100);
        st.seg.features[3].alt_lf = Some(30);
        st.seg.features[5].ref_frame = Some(2);
        st.seg.features[5].skip = true;
        let p = segment_params(&h, &st);
        assert_eq!(p.len(), 8);
        assert_eq!(p[3].luma_ac, QUANT_AC_8[0], "60 - 100 fica em 0");
        assert_eq!(p[3].filter_level[LAST_FRAME], [63, 63], "40 + 30 fica em 63");
        assert!(p[5].ref_enabled && p[5].skip && p[5].ref_frame == 2);
        // quadros-chave: um superquadro fica separado e os espaços de referência seguem `refresh_frame_flags`
        let mut s = State::default();
        let kf = FrameHeader { refresh_frame_flags: 0xFF, width: 64, height: 48, ..Default::default() };
        assert!(s.refresh(&kf, 4).is_empty());
        let pf = FrameHeader { refresh_frame_flags: 0b0000_0001, frame_type: 1, width: 64, height: 48, ..Default::default() };
        assert!(s.refresh(&pf, 5).is_empty(), "4 continua nos espaços 1..7");
        let all = FrameHeader { refresh_frame_flags: 0xFE, frame_type: 1, width: 64, height: 48, ..Default::default() };
        assert_eq!(s.refresh(&all, 6), std::vec![4]);
        let sf = [1u8, 2, 3, 9, 9, 0b1100_0001, 3, 2, 0b1100_0001];
        assert_eq!(split_superframe(&sf), std::vec![&sf[0..3], &sf[3..5]]);
    }
}
