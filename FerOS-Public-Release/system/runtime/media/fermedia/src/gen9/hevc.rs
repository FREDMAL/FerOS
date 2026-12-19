//! C27.6: o programa HCP de uma imagem **HEVC** (Main e Main 10), comando a comando como o `gen9_hcpd_hevc_decode_picture`
//! do driver VA-API da Intel (MIT): modo, superfície (NV12 ou P010), os 95 dwords de endereços, matrizes de quantização,
//! estado da imagem, tiles e, por fatia, estado + listas de referência + pesos + dados.
use super::cmd::{len_field, mi_flush};
use super::hcp::{self, BufAddrs, HCP_PIC_STATE, HCP_QM_STATE, HCP_REF_IDX_STATE, HCP_SLICE_STATE, HCP_TILE_STATE, HCP_WEIGHTOFFSET};
use crate::h265::{Fatia, Plano};
use crate::surface::SurfDesc;
use alloc::vec::Vec;
use filmcraft_hevc::dpb::Ref;
use filmcraft_hevc::params::{Layout, ScalingList};
use filmcraft_hevc::slice::SliceType;

/// Endereços (GGTT) dos buffers de trabalho, na ordem de [`buf_sizes`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HevcBufs { pub deblock_line: u64, pub deblock_tile_line: u64, pub deblock_tile_col: u64, pub meta_line: u64, pub meta_tile_line: u64, pub meta_tile_col: u64, pub sao_line: u64, pub sao_tile_line: u64, pub sao_tile_col: u64 }
impl HevcBufs { pub fn de(g: &[u64]) -> HevcBufs { HevcBufs { deblock_line: g[0], deblock_tile_line: g[1], deblock_tile_col: g[2], meta_line: g[3], meta_tile_line: g[4], meta_tile_col: g[5], sao_line: g[6], sao_tile_line: g[7], sao_tile_col: g[8] } } }

const fn al(v: u32, a: u32) -> u32 { (v + a - 1) / a * a }
/// Tamanhos (bytes) dos 9 buffers de trabalho (fórmulas do i965): `ctb` = lado do bloco, `alto` = mais de 8 bits.
pub fn buf_sizes(w: u32, h: u32, ctb: u32, alto: bool) -> [u32; 9] {
    let (wc, hc) = (w.div_ceil(ctb), h.div_ceil(ctb));
    let sh = if alto { 2 } else { 3 };
    let (wm, hm) = (w.div_ceil(16), h.div_ceil(16));
    [
        (al(w, 32) >> sh) * 64, (al(w, 32) >> sh) * 64, (al(h + 6 * hc, 32) >> sh) * 64,
        ((wm * 188 + 9 * wc + 1023) >> 9) * 64, ((wm * 172 + 9 * wc + 1023) >> 9) * 64, ((hm * 176 + 89 * hc + 1023) >> 9) * 64,
        (al((w >> 1) + 3 * wc, 16) >> sh) * 64, (al((w >> 1) + 6 * wc, 16) >> sh) * 64, (al((h >> 1) + 6 * hc, 16) >> sh) * 64,
    ]
}
/// Vetores de movimento guardados de cada superfície (a predição temporal das imagens seguintes os lê).
pub fn mv_size(w: u32, h: u32, ctb: u32) -> u32 { (if ctb == 16 { w.div_ceil(64) * h.div_ceil(16) } else { w.div_ceil(32) * h.div_ceil(32) }) * 64 }

/// Endereço gráfico de uma superfície e do buffer de vetores dela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HevcSurf { pub addr: u64, pub mv: u64 }

fn bytes(b: &mut Vec<u32>, d: &[u8]) { for c in d.chunks(4) { let mut w = [0u8; 4]; w[..c.len()].copy_from_slice(c); b.push(u32::from_le_bytes(w)); } }

fn qm(b: &mut Vec<u32>, tam: u32, cor: u32, inter: u32, dc: u32, m: &[u8]) {
    b.push(HCP_QM_STATE | len_field(18));
    b.push(dc << 5 | cor << 3 | tam << 1 | inter);
    let mut q = [0u8; 64];
    q[..m.len()].copy_from_slice(m);
    bytes(b, &q);
}
/// As 20 matrizes (planas em 16 quando o fluxo não usa listas de escala).
fn qms(b: &mut Vec<u32>, l: Option<&ScalingList>) {
    let plana = [16u8; 64];
    for tam in 0..4usize {
        for i in 0..if tam == 3 { 2usize } else { 6 } {
            let m = if tam == 3 { i * 3 } else { i };
            let (cor, inter) = if tam == 3 { (0, i as u32) } else { ((i % 3) as u32, (i / 3) as u32) };
            let dc = if tam < 2 { 0 } else { l.map_or(16, |l| l.dc[tam - 2][m] as u32) };
            let q = l.map_or(&plana, |l| &l.lists[tam][m]);
            qm(b, tam as u32, cor, inter, dc, &q[..if tam == 0 { 16 } else { 64 }]);
        }
    }
}

fn pic_state(b: &mut Vec<u32>, p: &Plano) {
    let (s, q) = (&p.sps, &p.pps);
    let cb = 1 << s.log2_min_cb;
    let f = |v: bool, n: u32| (v as u32) << n;
    let (pmax, pmin, py, pc) = if s.pcm { (s.log2_max_pcm - 3, s.log2_min_pcm - 3, s.pcm_bit_depth_luma - 1, s.pcm_bit_depth_chroma - 1) } else { ((s.log2_ctb - 3).min(2), 0, 7, 7) };
    let at = b.len();
    b.push(HCP_PIC_STATE | len_field(19));
    b.push((s.height / cb - 1) << 16 | (s.width / cb - 1));
    b.push(pmax << 10 | pmin << 8 | (s.log2_max_tb - 2) << 6 | (s.log2_min_tb - 2) << 4 | (s.log2_ctb - 3) << 2 | (s.log2_min_cb - 3));
    b.push(0);
    b.push(f(s.strong_intra_smoothing, 26) | f(q.transquant_bypass, 25) | f(s.amp, 23) | f(q.transform_skip, 22)
        | 1 << 21 // imagem inteira (não é campo)
        | f(q.weighted_pred, 19) | f(q.weighted_bipred, 18) | f(q.tiles_enabled, 17) | f(q.entropy_coding_sync, 16)
        | f(!q.tiles_enabled || q.loop_filter_across_tiles, 15) | f(q.sign_data_hiding, 13) | (q.log2_parallel_merge_level - 2) << 10
        | f(q.constrained_intra_pred, 9) | f(s.pcm_loop_filter_disabled, 8) | (q.diff_cu_qp_delta_depth & 3) << 6 | f(q.cu_qp_delta_enabled, 5)
        | f(s.pcm, 4) | f(s.sao, 3));
    b.push((s.bit_depth_luma - 8) << 27 | (s.bit_depth_chroma - 8) << 24 | py << 20 | pc << 16 | s.max_th_depth_inter << 13 | s.max_th_depth_intra << 10
        | (q.cr_qp_offset as u32 & 0x1f) << 5 | (q.cb_qp_offset as u32 & 0x1f));
    b.resize(at + 19, 0);
}

fn tile_state(b: &mut Vec<u32>, p: &Plano, l: &Layout) {
    // começo de cada coluna e linha de tiles, em blocos
    let (mut c, mut r) = ([0u8; 20], [0u8; 24]);
    for (d, &s) in c.iter_mut().zip(&l.col_bd) { *d = s as u8; }
    for (d, &s) in r.iter_mut().zip(&l.row_bd) { *d = s as u8; }
    b.push(HCP_TILE_STATE | len_field(13));
    b.push((p.pps.num_tile_columns - 1) << 5 | (p.pps.num_tile_rows - 1));
    bytes(b, &c);
    bytes(b, &r);
}

/// O número da referência no HCP (posição em `Plano::refs`).
fn num(p: &Plano, r: &Ref<usize>) -> u32 { p.refs.iter().position(|x| x.frame == r.frame && x.poc == r.poc).unwrap_or(0) as u32 }

fn ref_idx(b: &mut Vec<u32>, p: &Plano, lista: usize, l: &[Ref<usize>]) {
    b.push(HCP_REF_IDX_STATE | len_field(18));
    b.push((l.len() as u32 - 1) << 1 | lista as u32);
    for i in 0..16 {
        b.push(l.get(i).filter(|_| i < 15).map_or(0, |r| 1 << 15 | (r.long_term as u32) << 13 | num(p, r) << 8 | ((p.poc - r.poc).clamp(-128, 127) as u32 & 0xff)));
    }
}

/// Predição ponderada: o HCP quer a diferença do peso para 1 (`peso − 2^denominador`) e o deslocamento em 8 bits.
fn pesos(b: &mut Vec<u32>, f: &Fatia, lista: usize) {
    let Some(t) = &f.sh.pwt else { return };
    let l = &t.l[lista];
    let d8 = |v: i32| v as u32 & 0xff;
    b.push(HCP_WEIGHTOFFSET | len_field(34));
    b.push(lista as u32);
    for i in 0..16 { b.push(l.get(i).map_or(0, |e| d8(e.luma.1) << 8 | d8(e.luma.0 - (1 << t.luma_log2_denom)))); }
    for i in 0..16 { b.push(l.get(i).map_or(0, |e| { let c = |k: usize| d8(e.chroma[k].1) << 8 | d8(e.chroma[k].0 - (1 << t.chroma_log2_denom)); c(1) << 16 | c(0) })); }
}

/// O que a primeira fatia inter com predição temporal fixa para as que não têm (exigência do HCP).
#[derive(Default)]
struct Colocada(Option<(u32, bool)>);

fn slice_state(b: &mut Vec<u32>, p: &Plano, f: &Fatia, prox: Option<&Fatia>, col: &mut Colocada) {
    let s = &f.sh;
    let wc = p.sps.pic_width_in_ctbs();
    let pos = |a: u32| (a / wc) << 16 | (a % wc);
    let intra = s.is_intra();
    let mut c = (0, s.collocated_from_l0);
    if !intra && s.temporal_mvp {
        let l = &f.listas[if s.is_b() && !s.collocated_from_l0 { 1 } else { 0 }];
        c.0 = l.get(s.collocated_ref_idx as usize).map_or(0, |r| num(p, r));
        if col.0.is_none() { col.0 = Some(c); }
    } else if let Some(x) = col.0 { c = x; }
    // "baixo atraso": nenhuma referência vem depois na ordem de exibição
    let baixo = !intra && f.listas.iter().flatten().all(|r| r.poc <= p.poc);
    let qp = p.pps.init_qp + s.qp_delta;
    let bit = |v: bool, n: u32| (v as u32) << n;
    let (ld, cd) = s.pwt.as_ref().map_or((0, 0), |t| (t.luma_log2_denom, t.chroma_log2_denom));
    b.push(HCP_SLICE_STATE | len_field(9));
    b.push(pos(s.segment_address));
    b.push(prox.map_or(0, |n| pos(n.sh.segment_address)));
    b.push((s.cr_qp_offset as u32 & 0x1f) << 17 | (s.cb_qp_offset as u32 & 0x1f) << 12 | qp.unsigned_abs() << 6 | bit(s.temporal_mvp, 5) | bit(s.dependent, 4)
        | bit(qp < 0, 3) | bit(prox.is_none(), 2) | match s.slice_type { SliceType::B => 0, SliceType::P => 1, SliceType::I => 2 });
    b.push(c.0 << 26 | (s.max_num_merge_cand.max(1) - 1) << 23 | bit(s.cabac_init_flag, 22) | ld << 19 | (cd & 7) << 16 | bit(c.1, 15) | bit(baixo, 14)
        | bit(s.mvd_l1_zero, 13) | bit(s.sao_luma, 12) | bit(s.sao_chroma, 11) | bit(s.loop_filter_across_slices, 10)
        | (s.beta_offset_div2 as u32 & 0xf) << 5 | (s.tc_offset_div2 as u32 & 0xf) << 1 | bit(s.deblocking_disabled, 0));
    // onde começam os dados da fatia: cabeçalho da NAL (2) + cabeçalho da fatia, sem contar os bytes de escape
    b.push(2 + s.data_offset as u32);
    b.push(0);
    b.push(0);
    b.push(0);
}

/// O lote inteiro de uma imagem. `alvo` = onde escrever, `surf(i)` = endereços da superfície `i`.
pub fn build(p: &Plano, d: &SurfDesc, alvo: HevcSurf, surf: &dyn Fn(usize) -> HevcSurf, bufs: &HevcBufs, bitstream: u64, b: &mut Vec<u32>) -> Result<(), &'static str> {
    let alto = p.sps.bit_depth_luma > 8 || p.sps.bit_depth_chroma > 8;
    if p.pps.tiles_enabled && (p.pps.num_tile_columns > 20 || p.pps.num_tile_rows > 22) { return Err("HEVC com tiles demais para a GPU"); }
    mi_flush(b);
    hcp::pipe_mode_select(b, hcp::HCP_CODEC_HEVC);
    hcp::surface_state_fmt(b, 0, d.pitch, d.y_cb_offset_rows(), if alto { hcp::SURFACE_FORMAT_P010 } else { hcp::SURFACE_FORMAT_PLANAR_420_8 });
    // as posições sem referência apontam para uma válida: a GPU não deveria olhar, mas se olhar não sai da nossa memória
    let padrao = p.refs.first().map_or(alvo, |r| surf(r.frame));
    let r8: [HevcSurf; 8] = core::array::from_fn(|i| p.refs.get(i).map_or(padrao, |r| surf(r.frame)));
    hcp::pipe_buf_addr_state(b, &BufAddrs {
        dst: alvo.addr, deblock_line: bufs.deblock_line, deblock_tile_line: bufs.deblock_tile_line, deblock_tile_col: bufs.deblock_tile_col,
        meta_line: bufs.meta_line, meta_tile_line: bufs.meta_tile_line, meta_tile_col: bufs.meta_tile_col,
        sao_line: Some(bufs.sao_line), sao_tile_line: Some(bufs.sao_tile_line), sao_tile_col: Some(bufs.sao_tile_col),
        mv_cur: alvo.mv, refs: r8.map(|s| Some(s.addr)), mv_refs: r8.map(|s| Some(s.mv)), ..Default::default()
    });
    qms(b, if p.sps.scaling_list_enabled { p.pps.scaling_list.as_ref().or(p.sps.scaling_list.as_ref()) } else { None });
    pic_state(b, p);
    if p.pps.tiles_enabled { tile_state(b, p, &Layout::new(&p.sps, &p.pps).map_err(|_| "HEVC com tiles inválidos")?); }
    hcp::ind_obj_base_addr_state(b, bitstream, p.bitstream.len() as u32);
    let mut col = Colocada::default();
    for (i, f) in p.fatias.iter().enumerate() {
        slice_state(b, p, f, p.fatias.get(i + 1), &mut col);
        for l in 0..2 { if !f.listas[l].is_empty() { ref_idx(b, p, l, &f.listas[l]); } }
        for l in 0..2 { if !f.listas[l].is_empty() { pesos(b, f, l); } }
        hcp::bsd_object(b, f.tam, f.pos);
    }
    Ok(())
}
