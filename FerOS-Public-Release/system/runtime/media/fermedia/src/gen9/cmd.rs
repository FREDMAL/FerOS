//! Comandos do anel de vídeo (VCS/VDBox) do Gen9: MI_* e o pipeline MFX. Layouts conferidos com o driver VA-API da
//! Intel (`intel-vaapi-driver`, `gen8_mfd.c`/`i965_decoder_utils.c`, que o Gen9 usa para AVC e VP8) e com o i915
//! (submissão no anel legado: `MI_FLUSH_DW` com escrita na página de status).
//!
//! Cada função escreve um comando completo (cabeçalho + campos) em `b`; o tamanho é sempre o que o cabeçalho declara
//! (campo de comprimento = total − 2), e os testes conferem isso para todos.
use alloc::vec::Vec;

// ───── MI ─────
pub const MI_NOOP: u32 = 0;
pub const MI_BATCH_BUFFER_END: u32 = 0xA << 23;
/// C3.130: "avise a CPU" (interrupcao de usuario do motor), um dword. Vai logo depois da cerca.
pub const MI_USER_INTERRUPT: u32 = 0x02 << 23;
/// Gen8+: 3 dwords; bit 8 = espaço PPGTT (0 = GGTT, lote "seguro").
pub const MI_BATCH_BUFFER_START_GEN8: u32 = (0x31 << 23) | 1;
/// Gen8+: 4 dwords (cabeçalho, endereço baixo, alto, dado).
pub const MI_FLUSH_DW_GEN8: u32 = (0x26 << 23) | 2;
pub const MI_FLUSH_DW_STORE_INDEX: u32 = 1 << 21;
pub const MI_FLUSH_DW_OP_STOREDW: u32 = 1 << 14;
pub const MI_INVALIDATE_TLB: u32 = 1 << 18;
pub const MI_INVALIDATE_BSD: u32 = 1 << 7;
pub const MI_FLUSH_DW_USE_GTT: u32 = 1 << 2;
/// Gen8+: 4 dwords (cabeçalho, endereço baixo, alto, dado). Bit 22 = endereço GGTT.
pub const MI_STORE_DATA_IMM_GEN8: u32 = (0x20 << 23) | 2 | (1 << 22);

/// Dword da página de status onde o anel escreve o número de sequência (o mesmo do i915: `I915_GEM_HWS_INDEX`).
pub const HWS_SEQNO_INDEX: u32 = 0x30;

// ───── MFX ─────
const fn mfx(pipeline: u32, op: u32, a: u32, b: u32) -> u32 { (3 << 29) | (pipeline << 27) | (op << 24) | (a << 21) | (b << 16) }
pub const MFX_PIPE_MODE_SELECT: u32 = mfx(2, 0, 0, 0);
pub const MFX_SURFACE_STATE: u32 = mfx(2, 0, 0, 1);
pub const MFX_PIPE_BUF_ADDR_STATE: u32 = mfx(2, 0, 0, 2);
pub const MFX_IND_OBJ_BASE_ADDR_STATE: u32 = mfx(2, 0, 0, 3);
pub const MFX_BSP_BUF_BASE_ADDR_STATE: u32 = mfx(2, 0, 0, 4);
pub const MFX_QM_STATE: u32 = mfx(2, 0, 0, 7);
pub const MFX_AVC_IMG_STATE: u32 = mfx(2, 1, 0, 0);
pub const MFX_AVC_DIRECTMODE_STATE: u32 = mfx(2, 1, 0, 2);
pub const MFX_AVC_SLICE_STATE: u32 = mfx(2, 1, 0, 3);
pub const MFX_AVC_REF_IDX_STATE: u32 = mfx(2, 1, 0, 4);
pub const MFX_AVC_WEIGHTOFFSET_STATE: u32 = mfx(2, 1, 0, 5);
pub const MFD_AVC_PICID_STATE: u32 = mfx(2, 1, 1, 5);
pub const MFD_AVC_BSD_OBJECT: u32 = mfx(2, 1, 1, 8);
pub const MFX_VP8_PIC_STATE: u32 = mfx(2, 4, 0, 0);
pub const MFD_VP8_BSD_OBJECT: u32 = mfx(2, 4, 1, 8);

pub const MFX_FORMAT_AVC: u32 = 2;
pub const MFX_FORMAT_VP8: u32 = 5;
pub const MFX_LONG_MODE: u32 = 1;
pub const MFD_MODE_VLD: u32 = 0;
pub const MFX_SURFACE_PLANAR_420_8: u32 = 4;
pub const MFX_SURFACE_MONOCHROME: u32 = 12;
pub const MFX_QM_AVC_4X4_INTRA: u32 = 0;
pub const MFX_QM_AVC_4X4_INTER: u32 = 1;
pub const MFX_QM_AVC_8X8_INTRA: u32 = 2;
pub const MFX_QM_AVC_8X8_INTER: u32 = 3;

/// MOCS dos endereços: índice 0 (com a tabela MOCS sem programar = "usa o cache da PTE"). O FerMedia não mexe na
/// tabela de cache (PPAT/MOCS) da GPU: a coerência com a CPU é garantida por `clflush` dos dois lados.
pub const MOCS: u32 = 0;

/// Tamanho declarado no cabeçalho (`dwords` totais).
pub fn len_field(dwords: usize) -> u32 { (dwords - 2) as u32 }

fn addr(b: &mut Vec<u32>, a: Option<u64>) {
    let a = a.unwrap_or(0);
    b.push(a as u32);
    b.push((a >> 32) as u32);
}

pub fn mi_flush_seqno(b: &mut Vec<u32>, seq: u32) {
    b.push(MI_FLUSH_DW_GEN8 | MI_FLUSH_DW_OP_STOREDW | MI_FLUSH_DW_STORE_INDEX | MI_INVALIDATE_TLB | MI_INVALIDATE_BSD);
    b.push((HWS_SEQNO_INDEX << 2) | MI_FLUSH_DW_USE_GTT);
    b.push(0);
    b.push(seq);
}

/// Descarga simples (sem escrita) com invalidação do cache do pipeline de vídeo, como o VA-API faz no começo do lote.
pub fn mi_flush(b: &mut Vec<u32>) { b.extend_from_slice(&[MI_FLUSH_DW_GEN8 | MI_INVALIDATE_BSD, 0, 0, 0]); }

pub fn mi_batch_start(b: &mut Vec<u32>, ggtt: u64) {
    b.push(MI_BATCH_BUFFER_START_GEN8);
    addr(b, Some(ggtt));
}

/// Fecha um lote (e alinha a 8 bytes).
pub fn mi_batch_end(b: &mut Vec<u32>) {
    b.push(MI_BATCH_BUFFER_END);
    if b.len() % 2 == 1 { b.push(MI_NOOP); }
}

pub fn pipe_mode_select(b: &mut Vec<u32>, format: u32, post_deblock: bool, pre_deblock: bool) {
    b.push(MFX_PIPE_MODE_SELECT | len_field(5));
    b.push((MFX_LONG_MODE << 17) | (MFD_MODE_VLD << 15) | ((post_deblock as u32) << 9) | ((pre_deblock as u32) << 8) | format);
    b.push(0);
    b.push(0);
    b.push(0);
}

/// `pitch` em bytes; `y_cb_rows` = linhas do Y antes do UV. Superfície NV12 em Tile-Y (obrigatório no MFX).
pub fn surface_state(b: &mut Vec<u32>, width: u32, height: u32, pitch: u32, y_cb_rows: u32, mono: bool) {
    b.push(MFX_SURFACE_STATE | len_field(6));
    b.push(0);
    b.push(((height - 1) << 18) | ((width - 1) << 4));
    let fmt = if mono { MFX_SURFACE_MONOCHROME } else { MFX_SURFACE_PLANAR_420_8 };
    b.push((fmt << 28) | (1 << 27) | ((pitch - 1) << 3) | (1 << 1) | 1);
    b.push(y_cb_rows);
    b.push(0);
}

/// Endereços do pipeline (61 dwords). `refs` = frame store (até 16).
#[allow(clippy::too_many_arguments)]
pub fn pipe_buf_addr_state(b: &mut Vec<u32>, pre: Option<u64>, post: Option<u64>, intra_row: u64, deblock_row: u64, refs: &[u64]) {
    let start = b.len();
    b.push(MFX_PIPE_BUF_ADDR_STATE | len_field(61));
    addr(b, pre); b.push(MOCS);              // 1-3
    addr(b, post); b.push(MOCS);             // 4-6
    b.extend_from_slice(&[0; 6]);            // 7-12
    addr(b, Some(intra_row)); b.push(MOCS);  // 13-15
    addr(b, Some(deblock_row)); b.push(MOCS); // 16-18
    for i in 0..16 { addr(b, refs.get(i).copied()); } // 19-50
    b.push(MOCS);                            // 51
    b.extend_from_slice(&[0; 9]);            // 52-60
    debug_assert_eq!(b.len() - start, 61);
}

pub fn ind_obj_base_addr_state(b: &mut Vec<u32>, bitstream: u64) {
    let start = b.len();
    b.push(MFX_IND_OBJ_BASE_ADDR_STATE | len_field(26));
    addr(b, Some(bitstream)); b.push(MOCS); // 1-3
    b.extend_from_slice(&[0; 22]);          // 4-25 (limite superior, MV, IT_COFF, IT_DBLK, PAK)
    debug_assert_eq!(b.len() - start, 26);
}

pub fn bsp_buf_base_addr_state(b: &mut Vec<u32>, bsd_mpc_row: u64, mpr_row: u64) {
    b.push(MFX_BSP_BUF_BASE_ADDR_STATE | len_field(10));
    addr(b, Some(bsd_mpc_row)); b.push(MOCS);
    addr(b, Some(mpr_row)); b.push(MOCS);
    addr(b, None); b.push(MOCS); // bitplane (VC-1)
}

/// `qm` em ordem raster, até 64 bytes (16 dwords).
pub fn qm_state(b: &mut Vec<u32>, kind: u32, qm: &[u8]) {
    b.push(MFX_QM_STATE | len_field(18));
    b.push(kind);
    let mut buf = [0u8; 64];
    buf[..qm.len().min(64)].copy_from_slice(&qm[..qm.len().min(64)]);
    for c in buf.chunks(4) { b.push(u32::from_le_bytes([c[0], c[1], c[2], c[3]])); }
}

/// Identificadores das imagens do frame store (remapeamento ligado), 16 × u16.
pub fn avc_picid_state(b: &mut Vec<u32>, ids: &[u16]) {
    b.push(MFD_AVC_PICID_STATE | len_field(10));
    b.push(0);
    let mut v = [0u16; 16];
    for (i, &id) in ids.iter().take(16).enumerate() { v[i] = id; }
    for k in 0..8 { b.push(v[2 * k] as u32 | (v[2 * k + 1] as u32) << 16); }
}

/// Campos do `MFX_AVC_IMG_STATE` (quadro progressivo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AvcImg {
    pub width_mbs: u32,
    pub height_mbs: u32,
    pub chroma_qp_offset: i32,
    pub second_chroma_qp_offset: i32,
    pub weighted_pred: bool,
    pub weighted_bipred_idc: u32,
    pub chroma_format_idc: u32,
    pub cabac: bool,
    pub reference: bool,
    pub constrained_intra: bool,
    pub direct_8x8: bool,
    pub transform_8x8: bool,
    pub frame_mbs_only: bool,
}

pub fn avc_img_state(b: &mut Vec<u32>, p: &AvcImg) {
    b.push(MFX_AVC_IMG_STATE | len_field(17));
    b.push(p.width_mbs * p.height_mbs - 1);
    b.push(((p.height_mbs - 1) << 16) | (p.width_mbs - 1));
    b.push((((p.second_chroma_qp_offset as u32) & 0x1f) << 24) | (((p.chroma_qp_offset as u32) & 0x1f) << 16) | ((p.weighted_pred as u32) << 12) | (p.weighted_bipred_idc << 10));
    b.push((p.chroma_format_idc << 10) | ((p.cabac as u32) << 7) | ((!p.reference as u32) << 6) | ((p.constrained_intra as u32) << 5)
        | ((p.direct_8x8 as u32) << 4) | ((p.transform_8x8 as u32) << 3) | ((p.frame_mbs_only as u32) << 2));
    b.extend_from_slice(&[0; 12]);
}

/// Vetores de movimento diretos (um buffer por referência + o atual) e POCs (topo, base) de cada referência e do atual.
pub fn avc_directmode_state(b: &mut Vec<u32>, ref_dmv: &[u64], cur_dmv: u64, ref_poc: &[(i32, i32)], cur_poc: (i32, i32)) {
    let start = b.len();
    b.push(MFX_AVC_DIRECTMODE_STATE | len_field(71));
    for i in 0..16 { addr(b, ref_dmv.get(i).copied()); } // 1-32
    b.push(MOCS);                                         // 33
    addr(b, Some(cur_dmv)); b.push(MOCS);                // 34-36
    for i in 0..16 { let (t, bt) = ref_poc.get(i).copied().unwrap_or((0, 0)); b.push(t as u32); b.push(bt as u32); } // 37-68
    b.push(cur_poc.0 as u32);                            // 69
    b.push(cur_poc.1 as u32);                            // 70
    debug_assert_eq!(b.len() - start, 71);
}

/// Lista de referência `list` (0/1): bytes do `ListEntry::mfx`, 0xFF nas posições vazias.
pub fn avc_ref_idx_state(b: &mut Vec<u32>, list: u32, entries: &[u8]) {
    b.push(MFX_AVC_REF_IDX_STATE | len_field(10));
    b.push(list);
    let mut v = [0xFFu8; 32];
    for (i, &e) in entries.iter().take(32).enumerate() { v[i] = e; }
    for c in v.chunks(4) { b.push(u32::from_le_bytes([c[0], c[1], c[2], c[3]])); }
}

/// Tabela de pesos `list`: 32 entradas × 6 valores i16 (peso/deslocamento Y, Cb, Cr) = 96 dwords.
pub fn avc_weightoffset_state(b: &mut Vec<u32>, list: u32, w: &[crate::h264::Weight]) {
    b.push(MFX_AVC_WEIGHTOFFSET_STATE | len_field(98));
    b.push(list);
    let mut v = [0i16; 32 * 6];
    for (j, e) in w.iter().take(32).enumerate() {
        v[j * 6..j * 6 + 6].copy_from_slice(&[e.luma.0, e.luma.1, e.chroma[0].0, e.chroma[0].1, e.chroma[1].0, e.chroma[1].1]);
    }
    for k in 0..96 { b.push((v[2 * k] as u16) as u32 | ((v[2 * k + 1] as u16) as u32) << 16); }
}

/// Campos do `MFX_AVC_SLICE_STATE`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AvcSlice {
    pub slice_type: u32,
    pub num_ref_l0: u32,
    pub num_ref_l1: u32,
    pub luma_log2_denom: u32,
    pub chroma_log2_denom: u32,
    pub direct_spatial: bool,
    pub disable_deblocking: u32,
    pub cabac_init_idc: u32,
    pub qp: u32,
    pub beta_div2: i32,
    pub alpha_div2: i32,
    pub first_mb: u32,
    pub width_mbs: u32,
    /// `None` = último slice da imagem.
    pub next_first_mb: Option<u32>,
    pub height_mbs: u32,
}

pub fn avc_slice_state(b: &mut Vec<u32>, s: &AvcSlice) {
    let (hor, ver) = (s.first_mb % s.width_mbs, s.first_mb / s.width_mbs);
    let (nh, nv) = match s.next_first_mb { Some(n) => (n % s.width_mbs, n / s.width_mbs), None => (0, s.height_mbs) };
    b.push(MFX_AVC_SLICE_STATE | len_field(11));
    b.push(s.slice_type);
    b.push((s.num_ref_l1 << 24) | (s.num_ref_l0 << 16) | (s.chroma_log2_denom << 8) | s.luma_log2_denom);
    b.push(((s.direct_spatial as u32) << 29) | (s.disable_deblocking << 27) | (s.cabac_init_idc << 24) | (s.qp << 16)
        | (((s.beta_div2 as u32) & 0xf) << 8) | ((s.alpha_div2 as u32) & 0xf));
    b.push((ver << 24) | (hor << 16) | s.first_mb);
    b.push((nv << 16) | nh);
    b.push((s.next_first_mb.is_none() as u32) << 19);
    b.extend_from_slice(&[0; 4]);
}

/// Slice "fantasma" quando o 1º slice da imagem não começa no macrobloco 0 (como o VA-API faz).
pub fn avc_phantom_slice(b: &mut Vec<u32>, width_mbs: u32, next_first_mb: u32) {
    b.push(MFX_AVC_SLICE_STATE | len_field(11));
    b.extend_from_slice(&[0, 0, 0, 0]);
    b.push(((next_first_mb / width_mbs) << 16) | (next_first_mb % width_mbs));
    b.extend_from_slice(&[0; 5]);
    b.push(MFD_AVC_BSD_OBJECT | len_field(6));
    b.extend_from_slice(&[0; 5]);
}

/// Dados do slice: `size`/`offset` em bytes da NAL no buffer de bitstream; `bit_offset` = começo do 1º macrobloco
/// contado do byte da NAL, sem os bytes de prevenção de emulação (o MFX os remove: bit 7).
pub fn avc_bsd_object(b: &mut Vec<u32>, size: u32, offset: u32, bit_offset: u32, last: bool) {
    b.push(MFD_AVC_BSD_OBJECT | len_field(6));
    b.push(size);
    b.push(offset);
    b.push(0);
    b.push(((bit_offset >> 3) << 16) | (1 << 7) | ((last as u32) << 3) | (bit_offset & 7));
    b.push(0);
}

/// Percorre um lote e devolve (opcode-chave, dwords) de cada comando: `opcode-chave` = cabeçalho sem o comprimento.
/// Usado pelos testes e pelo dispositivo simulado; também confere que nada passa do fim.
pub fn walk(b: &[u32]) -> Option<Vec<(u32, usize)>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let h = b[i];
        let n = match h >> 29 {
            0 => {
                let op = (h >> 23) & 0x3f;
                match op { 0 | 0xA => 1, _ => (h & 0x3f) as usize + 2 }
            }
            3 => (h & 0xfff) as usize + 2,
            _ => return None,
        };
        if i + n > b.len() { return None; }
        let key = if h >> 29 == 0 { h & !0x3f } else { h & 0xffff_0000 };
        out.push((key, n));
        i += n;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opcodes_match_the_intel_definitions() {
        // valores de i965_defines.h (MFX(2,0,0,0) etc.) calculados à mão
        assert_eq!(MFX_PIPE_MODE_SELECT, 0x7000_0000);
        assert_eq!(MFX_SURFACE_STATE, 0x7001_0000);
        assert_eq!(MFX_PIPE_BUF_ADDR_STATE, 0x7002_0000);
        assert_eq!(MFX_IND_OBJ_BASE_ADDR_STATE, 0x7003_0000);
        assert_eq!(MFX_BSP_BUF_BASE_ADDR_STATE, 0x7004_0000);
        assert_eq!(MFX_QM_STATE, 0x7007_0000);
        assert_eq!(MFX_AVC_IMG_STATE, 0x7100_0000);
        assert_eq!(MFX_AVC_DIRECTMODE_STATE, 0x7102_0000);
        assert_eq!(MFX_AVC_SLICE_STATE, 0x7103_0000);
        assert_eq!(MFX_AVC_REF_IDX_STATE, 0x7104_0000);
        assert_eq!(MFX_AVC_WEIGHTOFFSET_STATE, 0x7105_0000);
        assert_eq!(MFD_AVC_PICID_STATE, 0x7125_0000);
        assert_eq!(MFD_AVC_BSD_OBJECT, 0x7128_0000);
        assert_eq!(MI_FLUSH_DW_GEN8, 0x1300_0002);
        assert_eq!(MI_BATCH_BUFFER_START_GEN8, 0x1880_0001);
        assert_eq!(MI_BATCH_BUFFER_END, 0x0500_0000);
    }

    #[test]
    fn every_command_has_the_length_its_header_declares() {
        let mut b = Vec::new();
        mi_flush(&mut b);
        pipe_mode_select(&mut b, MFX_FORMAT_AVC, true, false);
        surface_state(&mut b, 1920, 1088, 1920, 1088, false);
        pipe_buf_addr_state(&mut b, None, Some(0x1000_0000), 0x2000_0000, 0x2001_0000, &[0x3000_0000, 0x3100_0000]);
        ind_obj_base_addr_state(&mut b, 0x4000_0000);
        bsp_buf_base_addr_state(&mut b, 0x2002_0000, 0x2003_0000);
        qm_state(&mut b, MFX_QM_AVC_4X4_INTRA, &[16; 48]);
        avc_picid_state(&mut b, &[1, 2]);
        avc_img_state(&mut b, &AvcImg { width_mbs: 120, height_mbs: 68, ..Default::default() });
        avc_directmode_state(&mut b, &[0x5000_0000], 0x5100_0000, &[(0, 0)], (4, 4));
        avc_ref_idx_state(&mut b, 0, &[0x20]);
        avc_weightoffset_state(&mut b, 0, &[]);
        avc_slice_state(&mut b, &AvcSlice { width_mbs: 120, height_mbs: 68, ..Default::default() });
        avc_phantom_slice(&mut b, 120, 240);
        avc_bsd_object(&mut b, 1000, 0, 37, true);
        mi_flush_seqno(&mut b, 7);
        mi_batch_end(&mut b);
        let w = walk(&b).expect("lote bem formado");
        let lens: Vec<usize> = w.iter().map(|x| x.1).collect();
        assert_eq!(lens, alloc::vec![4, 5, 6, 61, 26, 10, 18, 10, 17, 71, 10, 98, 11, 11, 6, 6, 4, 1, 1]);
        assert_eq!(b.len() % 2, 0, "lote alinhado a 8 bytes");
    }

    #[test]
    fn bsd_object_and_slice_state_fields() {
        let mut b = Vec::new();
        avc_bsd_object(&mut b, 5000, 64, 8 * 5 + 3, false);
        assert_eq!(b[1], 5000);
        assert_eq!(b[2], 64);
        assert_eq!(b[4], (5 << 16) | (1 << 7) | 3, "byte 5, bit 3, sem 'último', EPB removido pelo hardware");
        let mut s = Vec::new();
        avc_slice_state(&mut s, &AvcSlice { slice_type: 1, num_ref_l0: 2, num_ref_l1: 1, qp: 30, beta_div2: -2, alpha_div2: 1, first_mb: 125, width_mbs: 120, height_mbs: 68, next_first_mb: Some(250), ..Default::default() });
        assert_eq!(s[1], 1);
        assert_eq!(s[2], (1 << 24) | (2 << 16));
        assert_eq!(s[3] & 0xff_ffff, (30 << 16) | (0xe << 8) | 1, "deslocamentos negativos em 4 bits");
        assert_eq!(s[4], (1 << 24) | (5 << 16) | 125);
        assert_eq!(s[5], (2 << 16) | 10);
        assert_eq!(s[6], 0, "não é o último");
    }
}
