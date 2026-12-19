//! H.264: o "lado de controle" que o VA-API recebe pronto do aplicativo e que o MFX da Intel precisa receber pronto do
//! FerMedia. O hardware faz entropia (CAVLC/CABAC), resíduo, predição e deblocking; aqui ficam:
//!
//! * SPS/PPS (com listas de escala e as regras de reserva A/B),
//! * cabeçalho de slice com a **posição do primeiro macrobloco** (em bits, no domínio RBSP, contando o byte da NAL),
//! * POC (tipos 0, 1 e 2), lacunas de `frame_num`,
//! * DPB e marcação de referências (janela deslizante e MMCO 1–6),
//! * listas de referência (inicialização de P e B + modificações) e o mapeamento para o "frame store" do MFX.
//!
//! O caminho de hardware começa pelos casos que cobrem os vídeos comuns: quadros progressivos (`frame_mbs_only`),
//! 4:2:0/monocromático 8 bits, um grupo de slices. Fora disso, [`Error::Unsupported`] e o motor volta para o software.
use crate::bits::{unescape, Bits, Eof};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Fluxo estragado/cortado.
    Bitstream,
    /// Válido, mas fora do caminho de hardware (o texto vai para a serial).
    Unsupported(&'static str),
    /// Slice antes de SPS/PPS, ou referência a um id que não chegou.
    MissingParams,
}
impl From<Eof> for Error { fn from(_: Eof) -> Self { Error::Bitstream } }

// ───────────────────────── listas de escala ─────────────────────────

/// Ordem zigue-zague 4×4 e 8×8 (quadro): índice no fluxo → posição raster.
pub const ZIGZAG4: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
pub const ZIGZAG8: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// Tabelas 7-3 e 7-4 (na ordem do fluxo, zigue-zague).
const DEFAULT_4X4_INTRA: [u8; 16] = [6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42];
const DEFAULT_4X4_INTER: [u8; 16] = [10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34];
const DEFAULT_8X8_INTRA: [u8; 64] = [
    6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27,
    27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31, 31, 31, 31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
];
const DEFAULT_8X8_INTER: [u8; 64] = [
    9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22, 22, 22, 22, 22, 22, 24, 24, 24, 24,
    24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
];

fn raster4(zz: &[u8; 16]) -> [u8; 16] { let mut r = [0; 16]; for i in 0..16 { r[ZIGZAG4[i] as usize] = zz[i]; } r }
fn raster8(zz: &[u8; 64]) -> [u8; 64] { let mut r = [0; 64]; for i in 0..64 { r[ZIGZAG8[i] as usize] = zz[i]; } r }

/// Listas de escala em ordem **raster** (o que o `MFX_QM_STATE` recebe, como o VA-API): 6 de 4×4 (intra Y/Cb/Cr,
/// inter Y/Cb/Cr) e 2 de 8×8 (intra Y, inter Y; 4:4:4 não entra no MFX).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scaling { pub l4: [[u8; 16]; 6], pub l8: [[u8; 64]; 2] }

impl Scaling {
    pub const FLAT: Scaling = Scaling { l4: [[16; 16]; 6], l8: [[16; 64]; 2] };
}

/// Lê uma lista (7.3.2.1.1.1). `Ok(None)` = `useDefaultScalingMatrixFlag`.
fn read_list<const N: usize>(b: &mut Bits) -> Result<Option<[u8; N]>, Error> {
    let mut out = [0u8; N];
    let (mut last, mut next) = (8i32, 8i32);
    for j in 0..N {
        if next != 0 {
            let delta = b.se()?;
            if !(-128..=127).contains(&delta) { return Err(Error::Bitstream); }
            next = (last + delta + 256) % 256;
            if j == 0 && next == 0 { return Ok(None); }
        }
        out[j] = if next == 0 { last as u8 } else { next as u8 };
        last = out[j] as i32;
    }
    Ok(Some(out))
}

/// Lê `n` listas com as regras de reserva. `fallback` = listas da regra B (do SPS) ou `None` (regra A: padrão).
fn read_matrices(b: &mut Bits, n: usize, fallback: Option<&Scaling>) -> Result<Scaling, Error> {
    let mut s = Scaling::FLAT;
    for i in 0..n {
        let present = b.u1()?;
        if i < 6 {
            let def = if i < 3 { raster4(&DEFAULT_4X4_INTRA) } else { raster4(&DEFAULT_4X4_INTER) };
            s.l4[i] = if present {
                match read_list::<16>(b)? { Some(zz) => raster4(&zz), None => def }
            } else if i == 0 || i == 3 {
                fallback.map_or(def, |f| f.l4[i])
            } else { s.l4[i - 1] };
        } else {
            let k = i - 6; // 0 intra, 1 inter (Y); 2.. = croma 4:4:4 (lidas e descartadas)
            let def = if k % 2 == 0 { raster8(&DEFAULT_8X8_INTRA) } else { raster8(&DEFAULT_8X8_INTER) };
            let v = if present {
                match read_list::<64>(b)? { Some(zz) => raster8(&zz), None => def }
            } else if k < 2 {
                fallback.map_or(def, |f| f.l8[k])
            } else { s.l8[k % 2] };
            if k < 2 { s.l8[k] = v; }
        }
    }
    Ok(s)
}

// ───────────────────────── SPS / PPS ─────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sps {
    pub id: u8,
    pub profile_idc: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u8,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    pub scaling: Option<Scaling>,
    pub log2_max_frame_num: u8,
    pub poc_type: u8,
    pub log2_max_poc_lsb: u8,
    pub delta_pic_order_always_zero: bool,
    pub offset_for_non_ref_pic: i32,
    pub offset_for_top_to_bottom_field: i32,
    pub offset_for_ref_frame: Vec<i32>,
    pub max_num_ref_frames: u8,
    pub gaps_in_frame_num_allowed: bool,
    pub width_mbs: u16,
    pub height_map_units: u16,
    pub frame_mbs_only: bool,
    pub mb_adaptive_frame_field: bool,
    pub direct_8x8_inference: bool,
    /// Recorte (pixels): esquerda, direita, topo, base.
    pub crop: [u16; 4],
}

impl Sps {
    /// Altura em macroblocos do quadro.
    pub fn height_mbs(&self) -> u16 { self.height_map_units * if self.frame_mbs_only { 1 } else { 2 } }
    pub fn coded_size(&self) -> (u32, u32) { (self.width_mbs as u32 * 16, self.height_mbs() as u32 * 16) }
    pub fn visible_size(&self) -> (u32, u32) {
        let (w, h) = self.coded_size();
        let (cx, cy) = match self.chroma_format_idc { 0 => (1, 2 - self.frame_mbs_only as u32), 1 => (2, 2 * (2 - self.frame_mbs_only as u32)), 2 => (2, 2 - self.frame_mbs_only as u32), _ => (1, 2 - self.frame_mbs_only as u32) };
        let [l, r, t, bt] = self.crop.map(|v| v as u32);
        (w.saturating_sub((l + r) * cx), h.saturating_sub((t + bt) * cy))
    }
    pub fn max_frame_num(&self) -> u32 { 1 << self.log2_max_frame_num }
}

/// Lê um SPS (NAL tipo 7, já sem prevenção de emulação, cabeçalho incluído).
pub fn parse_sps(rbsp: &[u8]) -> Result<Sps, Error> {
    let mut b = Bits::new(rbsp);
    b.skip(8)?;
    let profile_idc = b.u(8)? as u8;
    b.skip(8)?; // constraint_set*_flag + reserved
    let level_idc = b.u(8)? as u8;
    let id = b.ue()?;
    if id > 31 { return Err(Error::Bitstream); }
    let (mut chroma_format_idc, mut bit_depth_luma, mut bit_depth_chroma, mut scaling) = (1u8, 8u8, 8u8, None);
    if matches!(profile_idc, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma_format_idc = b.ue()? as u8;
        if chroma_format_idc > 3 { return Err(Error::Bitstream); }
        if chroma_format_idc == 3 { b.u1()?; } // separate_colour_plane_flag
        bit_depth_luma = 8 + b.ue()? as u8;
        bit_depth_chroma = 8 + b.ue()? as u8;
        b.u1()?; // qpprime_y_zero_transform_bypass_flag
        if b.u1()? { scaling = Some(read_matrices(&mut b, if chroma_format_idc == 3 { 12 } else { 8 }, None)?); }
    }
    let log2_max_frame_num = 4 + b.ue()?;
    if log2_max_frame_num > 16 { return Err(Error::Bitstream); }
    let poc_type = b.ue()?;
    let (mut log2_max_poc_lsb, mut always0, mut off_nonref, mut off_t2b, mut offs) = (0u32, false, 0, 0, Vec::new());
    match poc_type {
        0 => { log2_max_poc_lsb = 4 + b.ue()?; if log2_max_poc_lsb > 16 { return Err(Error::Bitstream); } }
        1 => {
            always0 = b.u1()?;
            off_nonref = b.se()?;
            off_t2b = b.se()?;
            let n = b.ue()?;
            if n > 255 { return Err(Error::Bitstream); }
            for _ in 0..n { offs.push(b.se()?); }
        }
        2 => {}
        _ => return Err(Error::Bitstream),
    }
    let max_num_ref_frames = b.ue()?;
    if max_num_ref_frames > 16 { return Err(Error::Bitstream); }
    let gaps = b.u1()?;
    let width_mbs = b.ue()? + 1;
    let height_map_units = b.ue()? + 1;
    if width_mbs > 1024 || height_map_units > 1024 { return Err(Error::Bitstream); }
    let frame_mbs_only = b.u1()?;
    let mbaff = if !frame_mbs_only { b.u1()? } else { false };
    let direct_8x8_inference = b.u1()?;
    let mut crop = [0u16; 4];
    if b.u1()? { for c in &mut crop { *c = b.ue()?.min(u16::MAX as u32) as u16; } }
    // VUI não interessa ao decodificador (a ordem de saída vem do contêiner).
    Ok(Sps {
        id: id as u8, profile_idc, level_idc, chroma_format_idc, bit_depth_luma, bit_depth_chroma, scaling,
        log2_max_frame_num: log2_max_frame_num as u8, poc_type: poc_type as u8, log2_max_poc_lsb: log2_max_poc_lsb as u8,
        delta_pic_order_always_zero: always0, offset_for_non_ref_pic: off_nonref, offset_for_top_to_bottom_field: off_t2b, offset_for_ref_frame: offs,
        max_num_ref_frames: max_num_ref_frames as u8, gaps_in_frame_num_allowed: gaps, width_mbs: width_mbs as u16, height_map_units: height_map_units as u16,
        frame_mbs_only, mb_adaptive_frame_field: mbaff, direct_8x8_inference, crop,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pps {
    pub id: u8,
    pub sps_id: u8,
    pub cabac: bool,
    pub bottom_field_pic_order_in_frame_present: bool,
    pub num_slice_groups: u32,
    pub num_ref_idx_l0_default: u8,
    pub num_ref_idx_l1_default: u8,
    pub weighted_pred: bool,
    pub weighted_bipred_idc: u8,
    pub pic_init_qp_minus26: i32,
    pub chroma_qp_index_offset: i32,
    pub deblocking_filter_control_present: bool,
    pub constrained_intra_pred: bool,
    pub redundant_pic_cnt_present: bool,
    pub transform_8x8_mode: bool,
    /// Listas da PPS já resolvidas com a regra B (`None` = usa as do SPS).
    pub scaling: Option<Scaling>,
    pub second_chroma_qp_index_offset: i32,
}

/// Lê uma PPS. Precisa do SPS dela por causa das listas de escala (regra B) e do 4:4:4.
pub fn parse_pps(rbsp: &[u8], sps_of: impl Fn(u8) -> Option<Sps>) -> Result<Pps, Error> {
    let mut b = Bits::new(rbsp);
    b.skip(8)?;
    let id = b.ue()?;
    let sps_id = b.ue()?;
    if id > 255 || sps_id > 31 { return Err(Error::Bitstream); }
    let cabac = b.u1()?;
    let bfpo = b.u1()?;
    let num_slice_groups = b.ue()? + 1;
    if num_slice_groups > 1 {
        // FMO (Baseline estendido): lido só para não errar o resto, o hardware do FerMedia recusa depois
        let t = b.ue()?;
        match t {
            0 => for _ in 0..num_slice_groups { b.ue()?; },
            2 => for _ in 0..num_slice_groups - 1 { b.ue()?; b.ue()?; },
            3..=5 => { b.u1()?; b.ue()?; }
            6 => { let n = b.ue()? + 1; let bits = 32 - (num_slice_groups - 1).leading_zeros(); for _ in 0..n { b.u(bits)?; } }
            _ => {}
        }
    }
    let l0 = b.ue()? + 1;
    let l1 = b.ue()? + 1;
    if l0 > 32 || l1 > 32 { return Err(Error::Bitstream); }
    let weighted_pred = b.u1()?;
    let weighted_bipred_idc = b.u(2)? as u8;
    let pic_init_qp_minus26 = b.se()?;
    b.se()?; // pic_init_qs_minus26
    let chroma_qp_index_offset = b.se()?;
    let deblocking_filter_control_present = b.u1()?;
    let constrained_intra_pred = b.u1()?;
    let redundant_pic_cnt_present = b.u1()?;
    let (mut transform_8x8_mode, mut scaling, mut second) = (false, None, chroma_qp_index_offset);
    if b.more_rbsp_data() {
        transform_8x8_mode = b.u1()?;
        if b.u1()? {
            let sps = sps_of(sps_id as u8).ok_or(Error::MissingParams)?;
            let n = 6 + if transform_8x8_mode { if sps.chroma_format_idc == 3 { 6 } else { 2 } } else { 0 };
            // regra B: as listas que faltam vêm do SPS (ou do padrão, se o SPS não tem), não do Flat
            let base = sps.scaling.unwrap_or_else(|| Scaling { l4: [raster4(&DEFAULT_4X4_INTRA), raster4(&DEFAULT_4X4_INTRA), raster4(&DEFAULT_4X4_INTRA), raster4(&DEFAULT_4X4_INTER), raster4(&DEFAULT_4X4_INTER), raster4(&DEFAULT_4X4_INTER)], l8: [raster8(&DEFAULT_8X8_INTRA), raster8(&DEFAULT_8X8_INTER)] });
            let fb = if sps.scaling.is_some() { Some(&base) } else { None };
            let mut s = read_matrices(&mut b, n, fb)?;
            if !transform_8x8_mode { s.l8 = base.l8; }
            scaling = Some(s);
        }
        second = b.se()?;
    }
    Ok(Pps {
        id: id as u8, sps_id: sps_id as u8, cabac, bottom_field_pic_order_in_frame_present: bfpo, num_slice_groups,
        num_ref_idx_l0_default: l0 as u8, num_ref_idx_l1_default: l1 as u8, weighted_pred, weighted_bipred_idc, pic_init_qp_minus26,
        chroma_qp_index_offset, deblocking_filter_control_present, constrained_intra_pred, redundant_pic_cnt_present, transform_8x8_mode,
        scaling, second_chroma_qp_index_offset: second,
    })
}

// ───────────────────────── cabeçalho de slice ─────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceType { P, B, I, Sp, Si }

impl SliceType {
    fn from(v: u32) -> SliceType { match v % 5 { 0 => SliceType::P, 1 => SliceType::B, 2 => SliceType::I, 3 => SliceType::Sp, _ => SliceType::Si } }
    /// O número que o MFX recebe (P = 0, B = 1, I = 2; SP vira P e SI vira I).
    pub fn mfx(self) -> u32 { match self { SliceType::P | SliceType::Sp => 0, SliceType::B => 1, SliceType::I | SliceType::Si => 2 } }
    pub fn is_intra(self) -> bool { matches!(self, SliceType::I | SliceType::Si) }
}

/// Pesos de uma entrada de lista: (peso Y, deslocamento Y, [peso Cb, Cr], [deslocamento Cb, Cr]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Weight { pub luma: (i16, i16), pub chroma: [(i16, i16); 2] }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SliceHeader {
    pub nal_ref_idc: u8,
    pub idr: bool,
    pub first_mb: u32,
    pub slice_type: SliceType,
    pub pps_id: u8,
    pub frame_num: u32,
    pub field_pic: bool,
    pub bottom_field: bool,
    pub idr_pic_id: u32,
    pub poc_lsb: u32,
    pub delta_poc_bottom: i32,
    pub delta_poc: [i32; 2],
    pub redundant_pic_cnt: u32,
    pub direct_spatial_mv_pred: bool,
    pub num_ref_idx_l0: u8,
    pub num_ref_idx_l1: u8,
    /// (modification_of_pic_nums_idc, valor) por lista.
    pub mods: [Vec<(u32, u32)>; 2],
    pub luma_log2_weight_denom: u8,
    pub chroma_log2_weight_denom: u8,
    /// Tabelas de peso (só quando a PPS pede ponderação explícita); vazias = sem tabela.
    pub weights: [Vec<Weight>; 2],
    pub no_output_of_prior_pics: bool,
    pub long_term_reference: bool,
    /// `None` = janela deslizante; `Some` = operações MMCO (op, a, b).
    pub mmco: Option<Vec<(u32, u32, u32)>>,
    pub cabac_init_idc: u8,
    pub slice_qp_delta: i32,
    pub disable_deblocking_filter_idc: u8,
    pub alpha_offset_div2: i8,
    pub beta_offset_div2: i8,
    /// Bits do começo da NAL (cabeçalho de 1 byte incluído) até o primeiro macrobloco, no domínio RBSP. CABAC: alinhado a 8.
    pub data_bit_offset: u32,
}

/// Lê o cabeçalho de um slice (NAL 1 ou 5, já sem prevenção de emulação).
pub fn parse_slice(rbsp: &[u8], sps_of: impl Fn(u8) -> Option<Sps>, pps_of: impl Fn(u8) -> Option<Pps>) -> Result<(SliceHeader, Sps, Pps), Error> {
    let mut b = Bits::new(rbsp);
    b.skip(1)?;
    let nal_ref_idc = b.u(2)? as u8;
    let nal_type = b.u(5)?;
    let idr = nal_type == 5;
    let first_mb = b.ue()?;
    let raw_type = b.ue()?;
    if raw_type > 9 { return Err(Error::Bitstream); }
    let slice_type = SliceType::from(raw_type);
    let pps_id = b.ue()?;
    if pps_id > 255 { return Err(Error::Bitstream); }
    let pps = pps_of(pps_id as u8).ok_or(Error::MissingParams)?;
    let sps = sps_of(pps.sps_id).ok_or(Error::MissingParams)?;
    if sps.chroma_format_idc == 3 { return Err(Error::Unsupported("H.264 4:4:4")); }
    let frame_num = b.u(sps.log2_max_frame_num as u32)?;
    let (mut field_pic, mut bottom_field) = (false, false);
    if !sps.frame_mbs_only {
        field_pic = b.u1()?;
        if field_pic { bottom_field = b.u1()?; }
    }
    let idr_pic_id = if idr { b.ue()? } else { 0 };
    let (mut poc_lsb, mut delta_poc_bottom, mut delta_poc) = (0, 0, [0, 0]);
    if sps.poc_type == 0 {
        poc_lsb = b.u(sps.log2_max_poc_lsb as u32)?;
        if pps.bottom_field_pic_order_in_frame_present && !field_pic { delta_poc_bottom = b.se()?; }
    }
    if sps.poc_type == 1 && !sps.delta_pic_order_always_zero {
        delta_poc[0] = b.se()?;
        if pps.bottom_field_pic_order_in_frame_present && !field_pic { delta_poc[1] = b.se()?; }
    }
    let redundant_pic_cnt = if pps.redundant_pic_cnt_present { b.ue()? } else { 0 };
    let direct_spatial_mv_pred = if slice_type == SliceType::B { b.u1()? } else { false };
    let (mut l0, mut l1) = (pps.num_ref_idx_l0_default as u32, pps.num_ref_idx_l1_default as u32);
    if matches!(slice_type, SliceType::P | SliceType::Sp | SliceType::B) && b.u1()? {
        l0 = b.ue()? + 1;
        if slice_type == SliceType::B { l1 = b.ue()? + 1; }
    }
    let max_refs = if field_pic { 32 } else { 16 };
    if l0 > max_refs || l1 > max_refs { return Err(Error::Bitstream); }
    if slice_type != SliceType::B { l1 = 0; }
    if slice_type.is_intra() { l0 = 0; }
    // ref_pic_list_modification (nal_unit_type 20/21 não chegam aqui)
    let mut mods: [Vec<(u32, u32)>; 2] = [Vec::new(), Vec::new()];
    for (x, m) in mods.iter_mut().enumerate() {
        let applies = if x == 0 { !slice_type.is_intra() } else { slice_type == SliceType::B };
        if applies && b.u1()? {
            loop {
                let idc = b.ue()?;
                if idc == 3 { break; }
                if idc > 5 || m.len() > 64 { return Err(Error::Bitstream); }
                m.push((idc, b.ue()?));
            }
        }
    }
    let (mut ld, mut cd, mut weights) = (0u8, 0u8, [Vec::new(), Vec::new()]);
    if (pps.weighted_pred && matches!(slice_type, SliceType::P | SliceType::Sp)) || (pps.weighted_bipred_idc == 1 && slice_type == SliceType::B) {
        ld = b.ue()? as u8;
        if ld > 7 { return Err(Error::Bitstream); }
        if sps.chroma_format_idc != 0 { cd = b.ue()? as u8; if cd > 7 { return Err(Error::Bitstream); } }
        for (x, w) in weights.iter_mut().enumerate() {
            let n = if x == 0 { l0 } else { l1 };
            for _ in 0..n {
                let mut e = Weight { luma: (1 << ld, 0), chroma: [(1 << cd, 0); 2] };
                if b.u1()? { e.luma = (b.se()? as i16, b.se()? as i16); }
                if sps.chroma_format_idc != 0 && b.u1()? { for c in &mut e.chroma { *c = (b.se()? as i16, b.se()? as i16); } }
                w.push(e);
            }
        }
    }
    let (mut no_output, mut long_term, mut mmco) = (false, false, None);
    if nal_ref_idc != 0 {
        if idr {
            no_output = b.u1()?;
            long_term = b.u1()?;
        } else if b.u1()? {
            let mut ops = Vec::new();
            loop {
                let op = b.ue()?;
                if op == 0 { break; }
                if op > 6 || ops.len() > 66 { return Err(Error::Bitstream); }
                let (a, c) = match op {
                    1 => (b.ue()?, 0),
                    2 => (b.ue()?, 0),
                    3 => (b.ue()?, b.ue()?),
                    4 => (b.ue()?, 0),
                    6 => (b.ue()?, 0),
                    _ => (0, 0),
                };
                ops.push((op, a, c));
            }
            mmco = Some(ops);
        }
    }
    let cabac_init_idc = if pps.cabac && !slice_type.is_intra() { let v = b.ue()?; if v > 2 { return Err(Error::Bitstream); } v as u8 } else { 0 };
    let slice_qp_delta = b.se()?;
    if matches!(slice_type, SliceType::Sp | SliceType::Si) {
        if slice_type == SliceType::Sp { b.u1()?; }
        b.se()?;
    }
    let (mut dis, mut alpha, mut beta) = (0u8, 0i8, 0i8);
    if pps.deblocking_filter_control_present {
        dis = b.ue()? as u8;
        if dis > 2 { return Err(Error::Bitstream); }
        if dis != 1 { alpha = b.se()? as i8; beta = b.se()? as i8; }
    }
    if pps.num_slice_groups > 1 { return Err(Error::Unsupported("H.264 com FMO (vários grupos de slices)")); }
    let mut pos = b.pos() as u32;
    if pps.cabac { pos = pos.div_ceil(8) * 8; }
    Ok((SliceHeader {
        nal_ref_idc, idr, first_mb, slice_type, pps_id: pps_id as u8, frame_num, field_pic, bottom_field, idr_pic_id, poc_lsb, delta_poc_bottom, delta_poc,
        redundant_pic_cnt, direct_spatial_mv_pred, num_ref_idx_l0: l0 as u8, num_ref_idx_l1: l1 as u8, mods, luma_log2_weight_denom: ld, chroma_log2_weight_denom: cd,
        weights, no_output_of_prior_pics: no_output, long_term_reference: long_term, mmco, cabac_init_idc, slice_qp_delta, disable_deblocking_filter_idc: dis,
        alpha_offset_div2: alpha, beta_offset_div2: beta, data_bit_offset: pos,
    }, sps, pps))
}

// ───────────────────────── DPB, POC e listas ─────────────────────────

/// Um quadro de referência no DPB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefPic {
    /// Superfície (índice no pool de decodificação). `None` = quadro "inexistente" (lacuna de `frame_num`).
    pub surface: Option<usize>,
    pub frame_num: u32,
    pub frame_num_wrap: i32,
    pub long_term: bool,
    pub long_term_idx: u32,
    pub top_poc: i32,
    pub bottom_poc: i32,
}
impl RefPic {
    pub fn poc(&self) -> i32 { self.top_poc.min(self.bottom_poc) }
}

/// Entrada de lista de referência pronta para o MFX: índice no frame store (0..16) e se é longo prazo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListEntry { pub store: u8, pub long_term: bool }

impl ListEntry {
    /// Byte do `MFX_AVC_REF_IDX_STATE` (quadro): bit 6 longo prazo, bit 5 quadro, bits 4:1 frame store.
    pub fn mfx(&self) -> u8 { ((self.long_term as u8) << 6) | (1 << 5) | ((self.store & 15) << 1) }
}

/// Um slice já pronto para o hardware.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlicePlan {
    pub hdr: SliceHeader,
    /// Onde está a NAL (com prevenção de emulação, sem prefixo) dentro do buffer de bitstream da imagem.
    pub nal_offset: u32,
    pub nal_len: u32,
    pub list: [Vec<ListEntry>; 2],
}

/// Uma imagem pronta para o MFX.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PicPlan {
    pub sps: Sps,
    pub pps: Pps,
    /// Superfície onde decodificar.
    pub surface: usize,
    pub top_poc: i32,
    pub bottom_poc: i32,
    pub reference: bool,
    /// Frame store do MFX: superfície e POCs de cada referência (até 16, sem buracos).
    pub store: Vec<(usize, i32, i32)>,
    pub slices: Vec<SlicePlan>,
    /// NALs dos slices, concatenadas (o que vai para o buffer de bitstream da GPU).
    pub bitstream: Vec<u8>,
    pub idr: bool,
}

impl PicPlan {
    pub fn poc(&self) -> i32 { self.top_poc.min(self.bottom_poc) }
    /// Listas de escala a usar (PPS > SPS > plano).
    pub fn scaling(&self) -> Scaling { self.pps.scaling.or(self.sps.scaling).unwrap_or(Scaling::FLAT) }
}

/// Saída de [`Session::decode_au`].
#[derive(Debug, PartialEq, Eq)]
pub struct AuResult {
    pub plan: PicPlan,
    /// Superfícies que deixaram de ser referência com esta imagem (o chamador solta a referência delas).
    pub unref: Vec<usize>,
}

/// Estado do decodificador entre imagens: conjuntos de parâmetros, DPB e o que o POC precisa lembrar.
#[derive(Default)]
pub struct Session {
    sps: Vec<Sps>,
    pps: Vec<Pps>,
    pub dpb: Vec<RefPic>,
    max_long_term_idx: Option<u32>,
    prev_poc_msb: i32,
    prev_poc_lsb: i32,
    prev_frame_num_offset: i32,
    prev_frame_num: u32,
    prev_ref_frame_num: u32,
    prev_had_mmco5: bool,
    pending_poc0: Option<(i32, i32)>,
    started: bool,
}

/// Divide uma amostra com prefixo de tamanho (`nal_len` bytes, MP4) em NALs.
pub fn split_length_prefixed(au: &[u8], nal_len: usize) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut o = 0;
    while o + nal_len <= au.len() {
        let mut l = 0usize;
        for k in 0..nal_len { l = (l << 8) | au[o + k] as usize; }
        o += nal_len;
        if l == 0 || o + l > au.len() { break; }
        out.push(&au[o..o + l]);
        o += l;
    }
    out
}

/// Divide um fluxo Annex-B (prefixos `00 00 01`) em NALs.
pub fn split_annexb(d: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= d.len() {
        if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 { starts.push(i + 3); i += 3; } else { i += 1; }
    }
    let mut out = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map_or(d.len(), |&n| n - 3);
        while e > s && d[e - 1] == 0 { e -= 1; } // zeros antes do próximo prefixo (00 00 00 01) e trailing_zero_8bits
        if e > s { out.push(&d[s..e]); }
    }
    out
}

impl Session {
    pub fn new() -> Session { Session::default() }
    pub fn sps(&self, id: u8) -> Option<Sps> { self.sps.iter().find(|s| s.id == id).cloned() }
    pub fn pps(&self, id: u8) -> Option<Pps> { self.pps.iter().find(|p| p.id == id).cloned() }

    /// Recebe um SPS ou PPS (com o byte de cabeçalho; com ou sem prevenção de emulação).
    pub fn put_param(&mut self, nal: &[u8]) -> Result<(), Error> {
        let rbsp = unescape(nal);
        match rbsp.first().map(|b| b & 31) {
            Some(7) => { let s = parse_sps(&rbsp)?; self.sps.retain(|o| o.id != s.id); self.sps.push(s); }
            Some(8) => { let p = parse_pps(&rbsp, |id| self.sps(id))?; self.pps.retain(|o| o.id != p.id); self.pps.push(p); }
            _ => {}
        }
        Ok(())
    }

    /// Esquece o DPB (pulo para um quadro-chave). Devolve as superfícies que eram referência.
    pub fn flush(&mut self) -> Vec<usize> {
        self.started = false;
        let v = self.dpb.iter().filter_map(|r| r.surface).collect();
        self.dpb.clear();
        v
    }

    /// Uma unidade de acesso (as NALs de uma amostra): monta o plano da imagem com as listas de referência e já
    /// aplica a marcação de referências. `surface` = onde esta imagem será decodificada. `Ok(None)` = só parâmetros.
    pub fn decode_au(&mut self, nals: &[&[u8]], surface: usize) -> Result<Option<AuResult>, Error> {
        let mut slices: Vec<(SliceHeader, Sps, Pps, &[u8])> = Vec::new();
        for &nal in nals {
            let Some(&h) = nal.first() else { continue };
            match h & 31 {
                7 | 8 => self.put_param(nal)?,
                1 | 5 => {
                    let rbsp = unescape(&nal[..nal.len().min(512)]); // o cabeçalho cabe com folga
                    let (hdr, sps, pps) = match parse_slice(&rbsp, |i| self.sps(i), |i| self.pps(i)) {
                        Err(Error::Bitstream) if nal.len() > 512 => parse_slice(&unescape(nal), |i| self.sps(i), |i| self.pps(i))?,
                        r => r?,
                    };
                    if hdr.redundant_pic_cnt > 0 { continue; } // imagens redundantes: o primário basta
                    if let Some((h0, _, _, _)) = slices.first() {
                        // outra imagem na mesma amostra (não acontece em MP4 bem formado): fica para a próxima
                        if hdr.frame_num != h0.frame_num || hdr.pps_id != h0.pps_id || hdr.idr != h0.idr || hdr.poc_lsb != h0.poc_lsb { break; }
                    }
                    slices.push((hdr, sps, pps, nal));
                }
                2..=4 => return Err(Error::Unsupported("H.264 com partição de dados (Extended)")),
                _ => {}
            }
        }
        let Some((h0, sps, pps, _)) = slices.first().cloned() else { return Ok(None) };
        if !sps.frame_mbs_only || h0.field_pic { return Err(Error::Unsupported("H.264 entrelaçado (campos/MBAFF)")); }
        if sps.bit_depth_luma != 8 || sps.bit_depth_chroma != 8 { return Err(Error::Unsupported("H.264 com mais de 8 bits")); }
        if !self.started && !h0.idr {
            // começo no meio (seek para um quadro I não-IDR): aceita I, com DPB vazio
            if !h0.slice_type.is_intra() { return Err(Error::Bitstream); }
        }
        // C27.5: uma imagem que precisa de referência sem NENHUMA no DPB (a do começo se perdeu) não vai para a GPU: ela leria
        // o endereço 0 e a tela inteira ficava verde. Antes de mexer no estado; a tela segura o último quadro bom
        if !h0.idr && slices.iter().any(|s| !s.0.slice_type.is_intra()) && !self.dpb.iter().any(|r| r.surface.is_some()) { return Err(Error::Bitstream); }
        // C27.7: `frame_num` pulou sem o SPS permitir lacunas: uma imagem de referência se perdeu no caminho (uma leitura do
        // pendrive que falhou). Montar esta sobre o que sobrou é o borrão verde: recusa, antes de mexer no estado; quem
        // chama espera o próximo quadro-chave
        if self.started && !h0.idr && !sps.gaps_in_frame_num_allowed {
            let max = sps.max_frame_num();
            if h0.frame_num != self.prev_ref_frame_num && h0.frame_num != (self.prev_ref_frame_num + 1) % max { return Err(Error::Bitstream); }
        }
        let mut unref = Vec::new();
        if h0.idr {
            unref.extend(self.dpb.iter().filter_map(|r| r.surface));
            self.dpb.clear();
            self.prev_ref_frame_num = 0;
        } else if self.started {
            self.fill_frame_num_gap(&sps, h0.frame_num, &mut unref);
        }
        let (top, bottom) = self.poc(&sps, &h0);
        // listas de cada slice com o DPB de antes da marcação desta imagem
        let max_frame_num = sps.max_frame_num() as i32;
        for r in &mut self.dpb { r.frame_num_wrap = if r.frame_num > h0.frame_num { r.frame_num as i32 - max_frame_num } else { r.frame_num as i32 }; }
        let store: Vec<RefPic> = self.dpb.iter().copied().filter(|r| r.surface.is_some()).take(16).collect();
        let store_of = |p: &RefPic| store.iter().position(|s| s == p).map(|i| i as u8);
        let cur_poc = top.min(bottom);
        let perto = (0..store.len()).min_by_key(|&i| (store[i].poc() as i64 - cur_poc as i64).abs());
        let mut plans = Vec::with_capacity(slices.len());
        let mut bitstream = Vec::new();
        for (hdr, _, _, nal) in &slices {
            let mut list: [Vec<ListEntry>; 2] = [Vec::new(), Vec::new()];
            for x in 0..2 {
                let n = if x == 0 { hdr.num_ref_idx_l0 } else { hdr.num_ref_idx_l1 } as usize;
                if n == 0 { continue; }
                let mut l = self.init_list(x, hdr.slice_type, cur_poc);
                self.modify_list(&mut l, &hdr.mods[x], n, h0.frame_num, max_frame_num);
                l.truncate(n);
                for p in &l {
                    let e = store_of(p).map(|s| ListEntry { store: s, long_term: p.long_term });
                    // inexistente/fora do store (o hardware não pode ler lixo): C27.5, aponta para a referência mais parecida com
                    // esta imagem (a mais perto no tempo; era sempre a primeira, que pode ser de segundos atrás)
                    list[x].push(e.unwrap_or_else(|| { let s = perto.unwrap_or(0); ListEntry { store: s as u8, long_term: store.get(s).is_some_and(|r| r.long_term) } }));
                }
                if l.is_empty() && !store.is_empty() { list[x].push(ListEntry { store: 0, long_term: store[0].long_term }); }
            }
            plans.push(SlicePlan { hdr: hdr.clone(), nal_offset: bitstream.len() as u32, nal_len: nal.len() as u32, list });
            bitstream.extend_from_slice(nal);
        }
        // folga no fim: o leitor de bitstream do MFX busca adiantado e nunca passa para memória alheia
        bitstream.extend_from_slice(&[0u8; 64]);
        let plan = PicPlan {
            sps: sps.clone(), pps: pps.clone(), surface, top_poc: top, bottom_poc: bottom, reference: h0.nal_ref_idc != 0,
            store: store.iter().map(|r| (r.surface.unwrap(), r.top_poc, r.bottom_poc)).collect(), slices: plans, bitstream, idr: h0.idr,
        };
        self.mark(&sps, &h0, surface, top, bottom, &mut unref);
        self.started = true;
        Ok(Some(AuResult { plan, unref }))
    }

    /// 8.2.1: POC de topo e base (quadro).
    fn poc(&mut self, sps: &Sps, h: &SliceHeader) -> (i32, i32) {
        let max_frame_num = sps.max_frame_num() as i32;
        match sps.poc_type {
            0 => {
                if h.idr { self.prev_poc_msb = 0; self.prev_poc_lsb = 0; }
                let max_lsb = 1i32 << sps.log2_max_poc_lsb;
                let lsb = h.poc_lsb as i32;
                let msb = if lsb < self.prev_poc_lsb && self.prev_poc_lsb - lsb >= max_lsb / 2 { self.prev_poc_msb + max_lsb }
                    else if lsb > self.prev_poc_lsb && lsb - self.prev_poc_lsb > max_lsb / 2 { self.prev_poc_msb - max_lsb }
                    else { self.prev_poc_msb };
                let top = msb + lsb;
                let bottom = top + h.delta_poc_bottom;
                if h.nal_ref_idc != 0 { self.pending_poc0 = Some((msb, lsb)); }
                (top, bottom)
            }
            _ => {
                let offset = if h.idr { 0 }
                    else if self.prev_frame_num > h.frame_num { self.prev_frame_num_offset + max_frame_num }
                    else { self.prev_frame_num_offset };
                let r = if sps.poc_type == 1 {
                    let n = sps.offset_for_ref_frame.len() as i32;
                    let mut abs = if n != 0 { offset + h.frame_num as i32 } else { 0 };
                    if h.nal_ref_idc == 0 && abs > 0 { abs -= 1; }
                    let mut expected = 0i32;
                    if abs > 0 {
                        let delta: i32 = sps.offset_for_ref_frame.iter().sum();
                        let cycle = (abs - 1) / n;
                        let in_cycle = (abs - 1) % n;
                        expected = cycle * delta;
                        for i in 0..=in_cycle as usize { expected += sps.offset_for_ref_frame[i]; }
                    }
                    if h.nal_ref_idc == 0 { expected += sps.offset_for_non_ref_pic; }
                    let top = expected + h.delta_poc[0];
                    (top, top + sps.offset_for_top_to_bottom_field + h.delta_poc[1])
                } else {
                    let t = if h.idr { 0 } else if h.nal_ref_idc == 0 { 2 * (offset + h.frame_num as i32) - 1 } else { 2 * (offset + h.frame_num as i32) };
                    (t, t)
                };
                self.prev_frame_num_offset = offset;
                r
            }
        }
    }

    /// Lacunas em `frame_num` (8.2.5.2): quadros "inexistentes" pela janela deslizante.
    fn fill_frame_num_gap(&mut self, sps: &Sps, frame_num: u32, unref: &mut Vec<usize>) {
        let max = sps.max_frame_num();
        let mut unused = (self.prev_ref_frame_num + 1) % max;
        let mut guard = 0;
        while frame_num != self.prev_ref_frame_num && frame_num != unused && guard < 32 {
            guard += 1;
            self.sliding_window(sps, unused, unref);
            // sem superfície: fica fora do frame store; uma lista que aponte para ele cai na 1ª referência
            self.dpb.push(RefPic { surface: None, frame_num: unused, frame_num_wrap: unused as i32, long_term: false, long_term_idx: 0, top_poc: 0, bottom_poc: 0 });
            if sps.poc_type != 0 {
                if self.prev_frame_num > unused { self.prev_frame_num_offset += max as i32; }
                self.prev_frame_num = unused;
            }
            self.prev_ref_frame_num = unused;
            unused = (unused + 1) % max;
        }
    }

    /// Janela deslizante: tira o curto prazo de menor `FrameNumWrap` (relativo a `cur`) até caber mais um.
    fn sliding_window(&mut self, sps: &Sps, cur: u32, unref: &mut Vec<usize>) {
        let max = (sps.max_num_ref_frames as usize).max(1);
        while self.dpb.len() >= max {
            let Some(i) = self.dpb.iter().enumerate().filter(|(_, r)| !r.long_term).min_by_key(|(_, r)| r.frame_num_wrap_now(cur, sps.max_frame_num())).map(|(i, _)| i) else { break };
            if let Some(s) = self.dpb.remove(i).surface { unref.push(s); }
        }
    }

    /// 8.2.4.2: lista inicial (quadros).
    fn init_list(&self, x: usize, t: SliceType, cur_poc: i32) -> Vec<RefPic> {
        let mut short: Vec<RefPic> = self.dpb.iter().copied().filter(|r| !r.long_term).collect();
        let mut long: Vec<RefPic> = self.dpb.iter().copied().filter(|r| r.long_term).collect();
        long.sort_by_key(|r| r.long_term_idx);
        if t != SliceType::B {
            short.sort_by_key(|r| core::cmp::Reverse(r.frame_num_wrap));
            short.extend(long);
            return short;
        }
        let mut before: Vec<RefPic> = short.iter().copied().filter(|r| r.poc() < cur_poc).collect();
        let mut after: Vec<RefPic> = short.iter().copied().filter(|r| r.poc() > cur_poc).collect();
        before.sort_by_key(|r| core::cmp::Reverse(r.poc()));
        after.sort_by_key(|r| r.poc());
        let mut l = if x == 0 { before.clone() } else { after.clone() };
        l.extend(if x == 0 { after } else { before });
        l.extend(long);
        if x == 1 && l.len() > 1 {
            let l0 = self.init_list(0, t, cur_poc);
            if l0 == l { l.swap(0, 1); }
        }
        l
    }

    /// 8.2.4.3: modificações da lista.
    fn modify_list(&self, l: &mut Vec<RefPic>, mods: &[(u32, u32)], n: usize, cur_frame_num: u32, max_frame_num: i32) {
        if mods.is_empty() { return; }
        let curr = cur_frame_num as i32;
        let mut pred = curr;
        l.resize(n.max(l.len()), RefPic { surface: None, frame_num: u32::MAX, frame_num_wrap: i32::MIN, long_term: false, long_term_idx: u32::MAX, top_poc: 0, bottom_poc: 0 });
        l.truncate(n);
        for (idx, &(idc, v)) in mods.iter().enumerate() {
            if idx >= n { break; }
            let pic = match idc {
                0 | 1 => {
                    let d = v as i32 + 1;
                    let mut no_wrap = if idc == 0 { pred - d } else { pred + d };
                    if idc == 0 && no_wrap < 0 { no_wrap += max_frame_num; }
                    if idc == 1 && no_wrap >= max_frame_num { no_wrap -= max_frame_num; }
                    pred = no_wrap;
                    let pic_num = if no_wrap > curr { no_wrap - max_frame_num } else { no_wrap };
                    self.dpb.iter().copied().find(|r| !r.long_term && r.frame_num_wrap == pic_num)
                }
                2 => self.dpb.iter().copied().find(|r| r.long_term && r.long_term_idx == v),
                _ => None,
            };
            let Some(pic) = pic else { continue };
            l.insert(idx, pic);
            // tira a duplicata depois de idx
            let mut k = idx + 1;
            while k < l.len() { if l[k] == pic { l.remove(k); } else { k += 1; } }
            l.truncate(n);
        }
    }

    /// 8.2.5: marcação depois de decodificar a imagem atual.
    fn mark(&mut self, sps: &Sps, h: &SliceHeader, surface: usize, top: i32, bottom: i32, unref: &mut Vec<usize>) {
        let mut cur_long = None;
        let mut mmco5 = false;
        if h.nal_ref_idc != 0 {
            if h.idr {
                if h.long_term_reference { self.max_long_term_idx = Some(0); cur_long = Some(0); } else { self.max_long_term_idx = None; }
            } else if let Some(ops) = &h.mmco {
                let max_fn = sps.max_frame_num() as i32;
                let curr = h.frame_num as i32;
                for r in &mut self.dpb { r.frame_num_wrap = if r.frame_num as i32 > curr { r.frame_num as i32 - max_fn } else { r.frame_num as i32 }; }
                for &(op, a, b) in ops {
                    match op {
                        1 => { let pn = curr - (a as i32 + 1); self.drop_where(|r| !r.long_term && r.frame_num_wrap == pn, unref); }
                        2 => self.drop_where(|r| r.long_term && r.long_term_idx == a, unref),
                        3 => {
                            let pn = curr - (a as i32 + 1);
                            self.drop_where(|r| r.long_term && r.long_term_idx == b, unref);
                            if let Some(r) = self.dpb.iter_mut().find(|r| !r.long_term && r.frame_num_wrap == pn) { r.long_term = true; r.long_term_idx = b; }
                        }
                        4 => {
                            self.max_long_term_idx = a.checked_sub(1);
                            let m = self.max_long_term_idx;
                            self.drop_where(|r| r.long_term && m.is_none_or(|m| r.long_term_idx > m), unref);
                        }
                        5 => { let all: Vec<usize> = self.dpb.iter().filter_map(|r| r.surface).collect(); unref.extend(all); self.dpb.clear(); self.max_long_term_idx = None; mmco5 = true; }
                        6 => { self.drop_where(|r| r.long_term && r.long_term_idx == a, unref); cur_long = Some(a); }
                        _ => {}
                    }
                }
            }
            // sem MMCO: janela deslizante. Com MMCO, só se o fluxo deixou o DPB cheio demais (estragado)
            if !mmco5 { self.sliding_window(sps, h.frame_num, unref); }
            let (t, b) = if mmco5 { let m = top.min(bottom); (top - m, bottom - m) } else { (top, bottom) };
            self.dpb.push(RefPic { surface: Some(surface), frame_num: if mmco5 { 0 } else { h.frame_num }, frame_num_wrap: 0, long_term: cur_long.is_some(), long_term_idx: cur_long.unwrap_or(0), top_poc: t, bottom_poc: b });
        }
        // o que o próximo POC precisa
        if sps.poc_type == 0 {
            if let Some((msb, lsb)) = self.pending_poc0.take() {
                if mmco5 { self.prev_poc_msb = 0; self.prev_poc_lsb = top - top.min(bottom); } else { self.prev_poc_msb = msb; self.prev_poc_lsb = lsb; }
            }
        } else if mmco5 { self.prev_frame_num_offset = 0; }
        self.prev_frame_num = if mmco5 { 0 } else { h.frame_num };
        if h.nal_ref_idc != 0 { self.prev_ref_frame_num = if mmco5 { 0 } else { h.frame_num }; }
        self.prev_had_mmco5 = mmco5;
    }

    fn drop_where(&mut self, f: impl Fn(&RefPic) -> bool, unref: &mut Vec<usize>) {
        let mut k = 0;
        while k < self.dpb.len() { if f(&self.dpb[k]) { if let Some(s) = self.dpb.remove(k).surface { unref.push(s); } } else { k += 1; } }
    }
}

impl RefPic {
    fn frame_num_wrap_now(&self, cur: u32, max: u32) -> i32 { if self.frame_num > cur { self.frame_num as i32 - max as i32 } else { self.frame_num as i32 } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    fn fixture(name: &str) -> (std::vec::Vec<u8>, std::vec::Vec<String>, std::vec::Vec<usize>) {
        let dir = env!("CARGO_MANIFEST_DIR");
        let d = std::fs::read(std::format!("{dir}/testdata/{name}.h264")).unwrap();
        let s = std::fs::read_to_string(std::format!("{dir}/testdata/{name}.slices")).unwrap().lines().map(String::from).collect();
        let o = std::fs::read_to_string(std::format!("{dir}/testdata/{name}.order")).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect();
        (d, s, o)
    }
    fn field(line: &str, k: &str) -> Option<String> { line.split(' ').find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('=')).map(String::from)) }

    /// C27.5: perdida a primeira imagem, nada que dependa dela vai para a GPU (era a tela verde); no próximo quadro
    /// intra tudo volta. Perdida uma referência no meio, as listas só apontam para imagens que existem.
    #[test]
    fn c275_sem_referencia_nao_decodifica_e_uma_perdida_usa_a_mais_perto() {
        for name in ["base", "main", "high"] {
            let (d, _, _) = fixture(name);
            let aus = crate::gen9::hwavc::tests::access_units(&d);
            let mut s = Session::new();
            for n in &aus[0] { if matches!(n[0] & 31, 7 | 8) { s.put_param(n).unwrap(); } }
            assert_eq!(s.decode_au(&aus[1], 3).unwrap_err(), Error::Bitstream, "{name}: P sem nenhuma referencia");
            assert!(s.dpb.is_empty());
            // perde a 3a amostra e segue
            let mut s = Session::new();
            for (k, au) in aus.iter().enumerate() {
                if k == 2 { continue; }
                if let Ok(Some(r)) = s.decode_au(au, k) {
                    for sl in &r.plan.slices { for e in sl.list.iter().flatten() { assert!((e.store as usize) < r.plan.store.len().max(1), "{name} #{k}"); } }
                    assert!(r.plan.store.iter().all(|x| x.0 != 2), "{name}: a perdida nao aparece");
                }
            }
        }
    }

    /// Cada cabeçalho de slice (campos e, principalmente, onde começa o 1º macrobloco) igual ao `trace_headers` do ffmpeg.
    #[test]
    fn slice_headers_match_ffmpeg_trace_headers_bit_for_bit() {
        for name in ["base", "main", "high", "nodbk"] {
            let (d, expect, _) = fixture(name);
            let mut sess = Session::new();
            let mut k = 0;
            for nal in split_annexb(&d) {
                match nal[0] & 31 {
                    7 | 8 => sess.put_param(nal).unwrap(),
                    1 | 5 => {
                        let (h, _, pps) = parse_slice(&unescape(nal), |i| sess.sps(i), |i| sess.pps(i)).unwrap_or_else(|e| panic!("{name} slice {k}: {e:?}"));
                        let e = &expect[k];
                        let num = |key: &str| field(e, key).map(|v| v.parse::<i64>().unwrap());
                        assert_eq!(Some(h.first_mb as i64), num("first_mb_in_slice"), "{name} #{k}");
                        assert_eq!(num("slice_type").map(|t| SliceType::from(t as u32)), Some(h.slice_type), "{name} #{k}");
                        assert_eq!(Some(h.frame_num as i64), num("frame_num"), "{name} #{k}");
                        assert_eq!(num("pic_order_cnt_lsb").unwrap_or(0), h.poc_lsb as i64, "{name} #{k}");
                        assert_eq!(Some(h.slice_qp_delta as i64), num("slice_qp_delta"), "{name} #{k}");
                        if let Some(v) = num("num_ref_idx_l0_active_minus1") { assert_eq!(h.num_ref_idx_l0 as i64, v + 1, "{name} #{k}"); }
                        else if !h.slice_type.is_intra() { assert_eq!(h.num_ref_idx_l0, pps.num_ref_idx_l0_default, "{name} #{k}"); }
                        if let Some(v) = num("num_ref_idx_l1_active_minus1") { assert_eq!(h.num_ref_idx_l1 as i64, v + 1, "{name} #{k}"); }
                        assert_eq!(num("disable_deblocking_filter_idc").unwrap_or(0), h.disable_deblocking_filter_idc as i64, "{name} #{k}");
                        assert_eq!(num("slice_alpha_c0_offset_div2").unwrap_or(0), h.alpha_offset_div2 as i64, "{name} #{k}");
                        assert_eq!(num("slice_beta_offset_div2").unwrap_or(0), h.beta_offset_div2 as i64, "{name} #{k}");
                        if let Some(v) = num("luma_log2_weight_denom") { assert_eq!(h.luma_log2_weight_denom as i64, v, "{name} #{k}"); assert!(!h.weights[0].is_empty()); }
                        if let Some(v) = num("direct_spatial_mv_pred_flag") { assert_eq!(h.direct_spatial_mv_pred as i64, v, "{name} #{k}"); }
                        let mods: std::vec::Vec<String> = h.mods.iter().flatten().map(|(i, v)| std::format!("{i}:{v}")).collect();
                        let em = field(e, "mods").unwrap();
                        let em: std::vec::Vec<String> = if em == "-" { std::vec::Vec::new() } else { em.split(',').filter(|x| *x != "3").map(String::from).collect() };
                        assert_eq!(mods, em, "{name} #{k}: modificações");
                        let mm: std::vec::Vec<String> = h.mmco.iter().flatten().map(|(o, a, b)| match o { 1 | 2 | 4 | 6 => std::format!("{o}:{a}"), 3 => std::format!("{o}:{a}:{b}"), _ => std::format!("{o}") }).collect();
                        let emm = field(e, "mmco").unwrap();
                        let emm: std::vec::Vec<String> = if emm == "-" { std::vec::Vec::new() } else { emm.split(',').filter(|x| *x != "0").map(String::from).collect() };
                        assert_eq!(mm, emm, "{name} #{k}: MMCO");
                        assert_eq!(Some(h.data_bit_offset as i64), num("end"), "{name} #{k}: começo dos dados do slice");
                        k += 1;
                    }
                    _ => {}
                }
            }
            assert_eq!(k, expect.len(), "{name}: todos os slices");
        }
    }

    /// POC + DPB: a ordem de exibição que sai dos POCs é a mesma do decodificador do ffmpeg, e o DPB nunca passa de
    /// `max_num_ref_frames`; as listas só apontam para referências que existem.
    #[test]
    fn poc_order_and_reference_lists_follow_the_ffmpeg_decoder() {
        for name in ["base", "main", "high", "nodbk"] {
            let (d, _, order) = fixture(name);
            let aus = crate::gen9::hwavc::tests::access_units(&d);
            let mut sess = Session::new();
            let mut keys = std::vec::Vec::new();
            let mut gop = 0;
            let mut live = std::collections::BTreeSet::new();
            for (i, au) in aus.iter().enumerate() {
                let r = sess.decode_au(au, i).unwrap().unwrap();
                if r.plan.idr { gop += 1; }
                keys.push((gop, r.plan.poc(), i));
                for u in &r.unref { assert!(live.remove(u), "{name}: soltou {u} que não era referência"); }
                if r.plan.reference { live.insert(i); }
                let max = r.plan.sps.max_num_ref_frames as usize;
                assert!(sess.dpb.len() <= max.max(1), "{name} #{i}: DPB {} > {max}", sess.dpb.len());
                assert_eq!(live.len(), sess.dpb.iter().filter(|x| x.surface.is_some()).count(), "{name} #{i}: superfícies presas = DPB");
                for s in &r.plan.slices {
                    for (x, l) in s.list.iter().enumerate() {
                        let want = if x == 0 { s.hdr.num_ref_idx_l0 } else { s.hdr.num_ref_idx_l1 } as usize;
                        if !r.plan.store.is_empty() { assert_eq!(l.len(), want, "{name} #{i}: lista {x}"); }
                        for e in l { assert!((e.store as usize) < r.plan.store.len(), "{name} #{i}: lista aponta fora do frame store"); }
                    }
                    if s.hdr.slice_type == SliceType::P && !r.plan.store.is_empty() && s.hdr.mods[0].is_empty() {
                        // sem modificação: P começa pela referência mais recente (maior PicNum)
                        let first = r.plan.store[s.list[0][0].store as usize].0;
                        let newest = sess.dpb.iter().filter(|x| !x.long_term && x.surface != Some(i)).filter_map(|x| x.surface).max();
                        if !s.list[0][0].long_term { assert!(newest.is_none_or(|n| first <= n), "{name} #{i}"); }
                    }
                }
            }
            keys.sort();
            let got: std::vec::Vec<usize> = keys.iter().map(|k| k.2).collect();
            assert_eq!(got, order, "{name}: ordem de exibição pelos POCs");
        }
    }

    #[test]
    fn interlaced_streams_are_handed_to_software() {
        let (d, _, _) = fixture("inter");
        let aus = crate::gen9::hwavc::tests::access_units(&d);
        let mut sess = Session::new();
        assert!(matches!(sess.decode_au(&aus[0], 0), Err(Error::Unsupported(_))));
    }

    #[test]
    fn scaling_lists_fall_back_by_rules_a_and_b() {
        // SPS High com seq_scaling_matrix_present e nenhuma lista enviada: tudo padrão (regra A)
        let (d, _, _) = fixture("high"); // cqm=jvt: listas JVT = padrão do padrão
        let sps = split_annexb(&d).into_iter().find(|n| n[0] & 31 == 7).map(|n| parse_sps(&unescape(n)).unwrap()).unwrap();
        let s = sps.scaling.or_else(|| {
            let pps = split_annexb(&d).into_iter().find(|n| n[0] & 31 == 8).map(|n| parse_pps(&unescape(n), |_| Some(sps.clone())).unwrap()).unwrap();
            pps.scaling
        }).expect("cqm=jvt manda listas");
        assert_eq!(s.l4[0], raster4(&DEFAULT_4X4_INTRA));
        assert_eq!(s.l4[3], raster4(&DEFAULT_4X4_INTER));
        assert_eq!(s.l8[0], raster8(&DEFAULT_8X8_INTRA));
        assert_eq!(s.l8[1], raster8(&DEFAULT_8X8_INTER));
        assert_eq!(raster4(&DEFAULT_4X4_INTRA)[1], 13, "raster: posição 1 = zigue-zague 1");
        assert_eq!(raster4(&DEFAULT_4X4_INTRA)[4], 13, "raster: posição 4 = zigue-zague 2");
    }

    #[test]
    fn mmco_and_list_modification_semantics() {
        // SPS mínimo para a marcação: 4 referências, frame_num de 4 bits, POC tipo 2
        let sps = Sps { id: 0, profile_idc: 77, level_idc: 30, chroma_format_idc: 1, bit_depth_luma: 8, bit_depth_chroma: 8, scaling: None, log2_max_frame_num: 4, poc_type: 2,
            log2_max_poc_lsb: 0, delta_pic_order_always_zero: false, offset_for_non_ref_pic: 0, offset_for_top_to_bottom_field: 0, offset_for_ref_frame: std::vec::Vec::new(),
            max_num_ref_frames: 3, gaps_in_frame_num_allowed: true, width_mbs: 2, height_map_units: 2, frame_mbs_only: true, mb_adaptive_frame_field: false, direct_8x8_inference: true, crop: [0; 4] };
        let hdr = |fnum: u32, idr: bool, mmco: Option<std::vec::Vec<(u32, u32, u32)>>| SliceHeader { nal_ref_idc: 1, idr, first_mb: 0, slice_type: SliceType::P, pps_id: 0, frame_num: fnum, field_pic: false, bottom_field: false,
            idr_pic_id: 0, poc_lsb: 0, delta_poc_bottom: 0, delta_poc: [0, 0], redundant_pic_cnt: 0, direct_spatial_mv_pred: false, num_ref_idx_l0: 1, num_ref_idx_l1: 0, mods: [std::vec::Vec::new(), std::vec::Vec::new()],
            luma_log2_weight_denom: 0, chroma_log2_weight_denom: 0, weights: [std::vec::Vec::new(), std::vec::Vec::new()], no_output_of_prior_pics: false, long_term_reference: false, mmco,
            cabac_init_idc: 0, slice_qp_delta: 0, disable_deblocking_filter_idc: 0, alpha_offset_div2: 0, beta_offset_div2: 0, data_bit_offset: 0 };
        let mut s = Session::new();
        let mut un = std::vec::Vec::new();
        let step = |s: &mut Session, h: SliceHeader, surf: usize, un: &mut std::vec::Vec<usize>| {
            let (t, b) = s.poc(&sps, &h);
            for r in &mut s.dpb { r.frame_num_wrap = if r.frame_num > h.frame_num { r.frame_num as i32 - 16 } else { r.frame_num as i32 }; }
            s.mark(&sps, &h, surf, t, b, un);
            s.started = true;
        };
        step(&mut s, hdr(0, true, None), 10, &mut un);
        step(&mut s, hdr(1, false, None), 11, &mut un);
        step(&mut s, hdr(2, false, None), 12, &mut un);
        // janela deslizante com 3 referências: a 4ª tira a mais antiga (10)
        step(&mut s, hdr(3, false, None), 13, &mut un);
        assert_eq!(un, std::vec![10]);
        // MMCO 3: frame_num 2 (PicNum 2 = 4 - (1+1)) vira longo prazo 0; MMCO 1: tira PicNum 3
        un.clear();
        step(&mut s, hdr(4, false, Some(std::vec![(3, 1, 0), (1, 0, 0)])), 14, &mut un);
        assert_eq!(un, std::vec![13]);
        assert!(s.dpb.iter().any(|r| r.surface == Some(12) && r.long_term && r.long_term_idx == 0));
        // lista P da próxima imagem (frame_num 5): curto prazo (14, 11) por PicNum decrescente, depois o longo prazo (12)
        for r in &mut s.dpb { r.frame_num_wrap = r.frame_num as i32; }
        let l = s.init_list(0, SliceType::P, 0);
        assert_eq!(l.iter().map(|r| r.surface.unwrap()).collect::<std::vec::Vec<_>>(), std::vec![14, 11, 12]);
        // modificação: 1º = longo prazo 0, depois PicNum (curr 5) - (2+1) = 2? não existe; e +... usa idc 0 com diff 3 -> PicNum 1 (11)
        let mut m = l.clone();
        s.modify_list(&mut m, &[(2, 0), (0, 3)], 3, 5, 16);
        assert_eq!(m.iter().map(|r| r.surface.unwrap()).collect::<std::vec::Vec<_>>(), std::vec![12, 11, 14]);
        // MMCO 5: tudo some
        un.clear();
        step(&mut s, hdr(5, false, Some(std::vec![(5, 0, 0)])), 15, &mut un);
        un.sort();
        assert_eq!(un, std::vec![11, 12, 14]);
        assert_eq!(s.dpb.len(), 1);
        assert_eq!(s.dpb[0].frame_num, 0, "depois do MMCO 5 a imagem conta como frame_num 0");
    }
}
