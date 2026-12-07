//! Lote MFX de uma imagem H.264 (modo VLD, formato longo), na ordem do `gen8_mfd_avc_decode_picture` do VA-API:
//! descarga → modo do pipeline → superfície → endereços → listas de escala → ids das imagens → estado da imagem →
//! bitstream → (slice fantasma) → por slice: modo direto, listas de referência, pesos, estado do slice, dados.
use super::cmd::*;
use crate::h264::{PicPlan, SliceType};
use crate::surface::SurfDesc;
use alloc::vec::Vec;

/// Buffers de trabalho do MFX para uma largura (em macroblocos): tamanhos do i965.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowStores { pub intra: u64, pub deblock: u64, pub bsd_mpc: u64, pub mpr: u64 }

impl RowStores {
    /// Bytes de cada um: intra = w×64, deblocking = w×64×4, BSD/MPC = w×64×2, MPR = w×64×2.
    pub fn sizes(width_mbs: u32) -> [u32; 4] { let w = width_mbs * 64; [w, w * 4, w * 2, w * 2] }
}

/// Vetores de movimento diretos por superfície: w×h×128 bytes (quadro inteiro, como o i965).
pub fn dmv_size(width_mbs: u32, height_mbs: u32) -> u32 { width_mbs * height_mbs * 128 }

/// Endereços (GGTT) de uma superfície de decodificação e do buffer de vetores diretos dela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfGpu { pub addr: u64, pub dmv: u64 }

/// Monta o lote da imagem. `desc` = geometria das superfícies de decodificação (Tile-Y, tamanho codificado).
pub fn build(plan: &PicPlan, desc: &SurfDesc, surf: &dyn Fn(usize) -> SurfGpu, rows: &RowStores, bitstream: u64, b: &mut Vec<u32>) {
    let sps = &plan.sps;
    let pps = &plan.pps;
    let (wm, hm) = (sps.width_mbs as u32, sps.height_mbs() as u32);
    let cur = surf(plan.surface);
    let ildb = plan.slices.iter().any(|s| s.hdr.disable_deblocking_filter_idc != 1);
    let refs: Vec<SurfGpu> = plan.store.iter().map(|r| surf(r.0)).collect();

    mi_flush(b);
    pipe_mode_select(b, MFX_FORMAT_AVC, ildb, !ildb);
    // monocromático vai como 4:2:0 com o croma neutro já preenchido (como o VA-API faz com Y800 sobre NV12)
    surface_state(b, wm * 16, hm * 16, desc.pitch, desc.y_cb_offset_rows(), false);
    let addrs: Vec<u64> = refs.iter().map(|r| r.addr).collect();
    pipe_buf_addr_state(b, (!ildb).then_some(cur.addr), ildb.then_some(cur.addr), rows.intra, rows.deblock, &addrs);
    bsp_buf_base_addr_state(b, rows.bsd_mpc, rows.mpr);
    let qm = plan.scaling();
    let flat4: Vec<u8> = qm.l4[0..3].iter().flatten().copied().collect();
    let inter4: Vec<u8> = qm.l4[3..6].iter().flatten().copied().collect();
    qm_state(b, MFX_QM_AVC_4X4_INTRA, &flat4);
    qm_state(b, MFX_QM_AVC_4X4_INTER, &inter4);
    if pps.transform_8x8_mode {
        qm_state(b, MFX_QM_AVC_8X8_INTRA, &qm.l8[0]);
        qm_state(b, MFX_QM_AVC_8X8_INTER, &qm.l8[1]);
    }
    let ids: Vec<u16> = plan.store.iter().map(|r| r.0 as u16 + 1).collect();
    avc_picid_state(b, &ids);
    avc_img_state(b, &AvcImg {
        width_mbs: wm, height_mbs: hm, chroma_qp_offset: pps.chroma_qp_index_offset, second_chroma_qp_offset: pps.second_chroma_qp_index_offset,
        weighted_pred: pps.weighted_pred, weighted_bipred_idc: pps.weighted_bipred_idc as u32, chroma_format_idc: sps.chroma_format_idc as u32,
        cabac: pps.cabac, reference: plan.reference, constrained_intra: pps.constrained_intra_pred, direct_8x8: sps.direct_8x8_inference,
        transform_8x8: pps.transform_8x8_mode, frame_mbs_only: sps.frame_mbs_only,
    });
    ind_obj_base_addr_state(b, bitstream);
    if let Some(first) = plan.slices.first() {
        if first.hdr.first_mb != 0 { avc_phantom_slice(b, wm, first.hdr.first_mb); }
    }
    let dmv: Vec<u64> = refs.iter().map(|r| r.dmv).collect();
    let pocs: Vec<(i32, i32)> = plan.store.iter().map(|r| (r.1, r.2)).collect();
    let have_refs = !plan.store.is_empty();
    for (k, s) in plan.slices.iter().enumerate() {
        let h = &s.hdr;
        let next = plan.slices.get(k + 1).map(|n| n.hdr.first_mb);
        avc_directmode_state(b, &dmv, cur.dmv, &pocs, (plan.top_poc, plan.bottom_poc));
        let (n0, n1) = if have_refs { (s.list[0].len() as u32, s.list[1].len() as u32) } else { (0, 0) };
        if !h.slice_type.is_intra() && have_refs {
            let e0: Vec<u8> = s.list[0].iter().map(|e| e.mfx()).collect();
            avc_ref_idx_state(b, 0, &e0);
            if h.slice_type == SliceType::B {
                let e1: Vec<u8> = s.list[1].iter().map(|e| e.mfx()).collect();
                avc_ref_idx_state(b, 1, &e1);
            }
        }
        let tables = match h.slice_type {
            SliceType::P | SliceType::Sp if pps.weighted_pred => 1,
            SliceType::B if pps.weighted_bipred_idc == 1 => 2,
            _ => 0,
        };
        for t in 0..tables { avc_weightoffset_state(b, t as u32, &h.weights[t]); }
        avc_slice_state(b, &AvcSlice {
            slice_type: h.slice_type.mfx(), num_ref_l0: n0, num_ref_l1: n1, luma_log2_denom: h.luma_log2_weight_denom as u32, chroma_log2_denom: h.chroma_log2_weight_denom as u32,
            direct_spatial: h.direct_spatial_mv_pred, disable_deblocking: h.disable_deblocking_filter_idc as u32, cabac_init_idc: h.cabac_init_idc as u32,
            qp: (26 + pps.pic_init_qp_minus26 + h.slice_qp_delta).clamp(0, 51) as u32, beta_div2: h.beta_offset_div2 as i32, alpha_div2: h.alpha_offset_div2 as i32,
            first_mb: h.first_mb, width_mbs: wm, next_first_mb: next, height_mbs: hm,
        });
        avc_bsd_object(b, s.nal_len, s.nal_offset, h.data_bit_offset, next.is_none());
    }
}
