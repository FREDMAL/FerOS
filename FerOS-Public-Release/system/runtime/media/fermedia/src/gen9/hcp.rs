//! Comandos do **HCP** (o pipeline do VDBox que decodifica HEVC e VP9 no Gen9/Gen9.5). Layouts conferidos com o
//! `gen9_mfd.c` do driver VA-API da Intel, incluindo o que muda no Kaby Lake (o `HCP_PIPE_MODE_SELECT` tem 6 dwords
//! e o VP9 liga o bit 6 do dword 4).
use super::cmd::{len_field, MOCS};
use alloc::vec::Vec;

const fn hcp(c: u32) -> u32 { (3 << 29) | (2 << 27) | (7 << 23) | (c << 16) }
pub const HCP_PIPE_MODE_SELECT: u32 = hcp(0x00);
pub const HCP_SURFACE_STATE: u32 = hcp(0x01);
pub const HCP_PIPE_BUF_ADDR_STATE: u32 = hcp(0x02);
pub const HCP_IND_OBJ_BASE_ADDR_STATE: u32 = hcp(0x03);
pub const HCP_QM_STATE: u32 = hcp(0x04);
pub const HCP_PIC_STATE: u32 = hcp(0x10);
pub const HCP_TILE_STATE: u32 = hcp(0x11);
pub const HCP_REF_IDX_STATE: u32 = hcp(0x12);
pub const HCP_WEIGHTOFFSET: u32 = hcp(0x13);
pub const HCP_SLICE_STATE: u32 = hcp(0x14);
pub const HCP_BSD_OBJECT: u32 = hcp(0x20);
pub const HCP_VP9_PIC_STATE: u32 = hcp(0x30);
pub const HCP_VP9_SEGMENT_STATE: u32 = hcp(0x32);

pub const HCP_CODEC_HEVC: u32 = 0;
pub const HCP_CODEC_VP9: u32 = 1;
pub const SURFACE_FORMAT_PLANAR_420_8: u32 = 4;
/// C27.6: NV12 de 16 bits por amostra (os 10 bits de cima valem).
pub const SURFACE_FORMAT_P010: u32 = 13;

fn addr(b: &mut Vec<u32>, a: Option<u64>) { let a = a.unwrap_or(0); b.push(a as u32); b.push((a >> 32) as u32); }
/// Endereço + atributos de memória (3 dwords).
fn ma(b: &mut Vec<u32>, a: Option<u64>) { addr(b, a); b.push(MOCS); }

/// Kaby Lake: 6 dwords; o VP9 liga o bit 6 do dword 4 (como o i965 faz no KBL/GLK).
pub fn pipe_mode_select(b: &mut Vec<u32>, codec: u32) {
    b.push(HCP_PIPE_MODE_SELECT | len_field(6));
    b.push(codec << 5);
    b.push(0);
    b.push(0);
    b.push(if codec == HCP_CODEC_VP9 { 1 << 6 } else { 0 });
    b.push(0);
}

/// `id` 0 = destino; no VP9, 2..=4 = referências LAST/GOLDEN/ALTREF.
pub fn surface_state(b: &mut Vec<u32>, id: u32, pitch: u32, y_cb_rows: u32) { surface_state_fmt(b, id, pitch, y_cb_rows, SURFACE_FORMAT_PLANAR_420_8); }
pub fn surface_state_fmt(b: &mut Vec<u32>, id: u32, pitch: u32, y_cb_rows: u32, formato: u32) {
    b.push(HCP_SURFACE_STATE | len_field(3));
    b.push((id << 28) | (pitch - 1));
    b.push((formato << 28) | y_cb_rows);
}

/// Buffers do HCP (95 dwords). Os campos que o VP9 não usa (SAO) ficam vazios; os de HEVC também cabem aqui.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BufAddrs {
    pub dst: u64,
    pub deblock_line: u64,
    pub deblock_tile_line: u64,
    pub deblock_tile_col: u64,
    pub meta_line: u64,
    pub meta_tile_line: u64,
    pub meta_tile_col: u64,
    pub sao_line: Option<u64>,
    pub sao_tile_line: Option<u64>,
    pub sao_tile_col: Option<u64>,
    pub mv_cur: u64,
    pub refs: [Option<u64>; 8],
    pub mv_refs: [Option<u64>; 8],
    pub vp9_prob: Option<u64>,
    pub vp9_seg_id: Option<u64>,
    pub hvd_line: Option<u64>,
    pub hvd_tile: Option<u64>,
}

pub fn pipe_buf_addr_state(b: &mut Vec<u32>, a: &BufAddrs) {
    let start = b.len();
    b.push(HCP_PIPE_BUF_ADDR_STATE | len_field(95));
    ma(b, Some(a.dst));                  // 1-3
    ma(b, Some(a.deblock_line));         // 4-6
    ma(b, Some(a.deblock_tile_line));    // 7-9
    ma(b, Some(a.deblock_tile_col));     // 10-12
    ma(b, Some(a.meta_line));            // 13-15
    ma(b, Some(a.meta_tile_line));       // 16-18
    ma(b, Some(a.meta_tile_col));        // 19-21
    ma(b, a.sao_line);                   // 22-24
    ma(b, a.sao_tile_line);              // 25-27
    ma(b, a.sao_tile_col);               // 28-30
    ma(b, Some(a.mv_cur));               // 31-33
    ma(b, None);                         // 34-36
    for r in a.refs { addr(b, r); }      // 37-52
    b.push(MOCS);                        // 53
    ma(b, None);                         // 54-56
    ma(b, None);                         // 57-59
    ma(b, None);                         // 60-62
    ma(b, None);                         // 63-65
    for r in a.mv_refs { addr(b, r); }   // 66-81
    b.push(MOCS);                        // 82
    ma(b, a.vp9_prob);                   // 83-85
    ma(b, a.vp9_seg_id);                 // 86-88
    ma(b, a.hvd_line);                   // 89-91
    ma(b, a.hvd_tile);                   // 92-94
    debug_assert_eq!(b.len() - start, 95);
}

/// Bitstream (14 dwords): base, limite superior (base + tamanho alinhado a 4 KiB), CU e PAK ignorados.
pub fn ind_obj_base_addr_state(b: &mut Vec<u32>, bitstream: u64, size: u32) {
    b.push(HCP_IND_OBJ_BASE_ADDR_STATE | len_field(14));
    ma(b, Some(bitstream));
    addr(b, Some(bitstream + size.div_ceil(4096) as u64 * 4096));
    ma(b, None);
    ma(b, None);
    addr(b, None);
}

pub fn bsd_object(b: &mut Vec<u32>, size: u32, offset: u32) {
    b.push(HCP_BSD_OBJECT | len_field(3));
    b.push(size);
    b.push(offset);
}

pub fn vp9_segment_state(b: &mut Vec<u32>, id: u32, s: &crate::vp9::SegParams) {
    b.push(HCP_VP9_SEGMENT_STATE | len_field(7));
    b.push(id);
    b.push(((s.ref_enabled as u32) << 3) | ((s.ref_frame as u32) << 1) | s.skip as u32);
    let f = &s.filter_level;
    b.push((f[1][1] as u32) << 24 | (f[1][0] as u32) << 16 | (f[0][1] as u32) << 8 | f[0][0] as u32);
    b.push((f[3][1] as u32) << 24 | (f[3][0] as u32) << 16 | (f[2][1] as u32) << 8 | f[2][0] as u32);
    b.push((s.luma_ac as u32) << 16 | s.luma_dc as u32);
    b.push((s.chroma_ac as u32) << 16 | s.chroma_dc as u32);
}

/// Campos do `HCP_VP9_PIC_STATE` que vêm do estado entre quadros.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vp9Prev { pub frame_type: u8, pub width: u32, pub height: u32, pub show_frame: bool, pub intra_only: bool, pub valid: bool }

/// `refs[i]` = tamanho do quadro na referência LAST/GOLDEN/ALTREF (`None` = vazia).
pub fn vp9_pic_state(b: &mut Vec<u32>, h: &crate::vp9::FrameHeader, seg: &crate::vp9::Segmentation, prev: &Vp9Prev, refs: [Option<(u32, u32)>; 3]) {
    let (w8, h8) = (h.width.div_ceil(8) * 8, h.height.div_ceil(8) * 8);
    let intra = h.intra();
    let seg_out = seg.enabled && seg.update_map;
    let temporal = if intra { false } else { seg.temporal_update };
    let seg_in = intra || h.error_resilient || (seg.enabled && (!seg.update_map || seg.temporal_update));
    let use_prev_mvs = prev.valid && !(h.error_resilient || h.width != prev.width || h.height != prev.height || intra || prev.intra_only || prev.frame_type == 0 || !prev.show_frame);
    let adapt = !(h.error_resilient || h.frame_parallel);
    b.push(HCP_VP9_PIC_STATE | len_field(12));
    b.push(((h8 - 1) << 16) | (w8 - 1));
    b.push((seg_in as u32) << 31 | (seg_out as u32) << 30 | (h.lossless as u32) << 29 | (temporal as u32) << 28 | (seg_out as u32) << 27
        | (seg.enabled as u32) << 26 | (h.sharpness as u32) << 23 | (h.filter_level as u32) << 17 | (h.frame_parallel as u32) << 16
        | (h.error_resilient as u32) << 15 | (h.refresh_frame_context as u32) << 14 | (prev.frame_type as u32 & 1) << 13
        | (use_prev_mvs as u32) << 10 | (h.sign_bias[3] as u32) << 9 | (h.sign_bias[2] as u32) << 8 | (h.sign_bias[1] as u32) << 7
        | (h.interp_filter as u32) << 4 | (h.allow_high_precision_mv as u32) << 3 | (h.intra_only as u32) << 2 | (adapt as u32) << 1 | h.frame_type as u32);
    b.push((h.profile as u32) << 28 | ((h.bit_depth.saturating_sub(8)) as u32) << 24 | (h.log2_tile_rows as u32) << 8 | h.log2_tile_cols as u32);
    for r in refs {
        b.push(match r {
            Some((rw, rh)) if 2 * h.width >= rw && 2 * h.height >= rh && h.width <= 16 * rw && h.height <= 16 * rh => (((rw << 14) / h.width) & 0xffff) << 16 | (((rh << 14) / h.height) & 0xffff),
            Some(_) => 0xFFFF_FFFF,
            None => 0,
        });
    }
    for r in refs { b.push(r.map_or(0, |(rw, rh)| ((rh - 1) & 0x3fff) << 16 | ((rw - 1) & 0x3fff))); }
    b.push((h.compressed_size as u32) << 16 | h.uncompressed_bytes);
    b.push(1 << 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hcp_opcodes_and_lengths() {
        assert_eq!(HCP_PIPE_MODE_SELECT, 0x7380_0000);
        assert_eq!(HCP_PIPE_BUF_ADDR_STATE, 0x7382_0000);
        assert_eq!(HCP_BSD_OBJECT, 0x73A0_0000);
        assert_eq!(HCP_VP9_PIC_STATE, 0x73B0_0000);
        assert_eq!(HCP_VP9_SEGMENT_STATE, 0x73B2_0000);
        let mut b = Vec::new();
        pipe_mode_select(&mut b, HCP_CODEC_VP9);
        assert_eq!(b[4], 1 << 6, "KBL: VP9 liga o bit 6 do DW4");
        surface_state(&mut b, 2, 384, 256);
        pipe_buf_addr_state(&mut b, &BufAddrs { dst: 0x1000, ..Default::default() });
        ind_obj_base_addr_state(&mut b, 0x8000, 5000);
        vp9_segment_state(&mut b, 0, &Default::default());
        vp9_pic_state(&mut b, &crate::vp9::FrameHeader { width: 320, height: 240, compressed_size: 77, uncompressed_bytes: 10, ..Default::default() }, &Default::default(), &Default::default(), [None; 3]);
        bsd_object(&mut b, 100, 10);
        let w = super::super::cmd::walk(&b).unwrap();
        assert_eq!(w.iter().map(|x| x.1).collect::<Vec<_>>(), alloc::vec![6, 3, 95, 14, 7, 12, 3]);
        let ind = 6 + 3 + 95;
        assert_eq!((b[ind + 4], b[ind + 5]), (0x8000 + 4096 * 2, 0), "limite superior = base + tamanho alinhado a 4 KiB");
    }
}
