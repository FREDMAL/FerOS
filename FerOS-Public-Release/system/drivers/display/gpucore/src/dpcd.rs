//! C3.173 — DPCD (DisplayPort Configuration Data) do painel eDP: capacidades, estado do enlace e pedidos de ajuste.
//! Enderecos e campos da especificacao DisplayPort 1.4 / eDP 1.4b (os mesmos nomes do `drm_dp.h` do Linux).
use crate::aux::{Aux, AuxError};
use crate::hw::Hw;
use alloc::vec::Vec;

pub const DPCD_REV: u32 = 0x000;
pub const MAX_LINK_RATE: u32 = 0x001;
pub const MAX_LANE_COUNT: u32 = 0x002;
pub const MAX_DOWNSPREAD: u32 = 0x003;
pub const EDP_CONFIGURATION_CAP: u32 = 0x00D;
pub const TRAINING_AUX_RD_INTERVAL: u32 = 0x00E;
pub const SUPPORTED_LINK_RATES: u32 = 0x010;
pub const LINK_BW_SET: u32 = 0x100;
pub const LANE_COUNT_SET: u32 = 0x101;
pub const TRAINING_PATTERN_SET: u32 = 0x102;
pub const TRAINING_LANE0_SET: u32 = 0x103;
pub const DOWNSPREAD_CTRL: u32 = 0x107;
pub const MAIN_LINK_CHANNEL_CODING_SET: u32 = 0x108;
pub const EDP_CONFIGURATION_SET: u32 = 0x10A;
pub const LINK_RATE_SET: u32 = 0x115;
pub const LANE0_1_STATUS: u32 = 0x202;
pub const SET_POWER: u32 = 0x600;
pub const EDP_DPCD_REV: u32 = 0x700;
pub const EDP_GENERAL_CAP_1: u32 = 0x701;
pub const EDP_BACKLIGHT_ADJUSTMENT_CAP: u32 = 0x702;
pub const EDP_GENERAL_CAP_2: u32 = 0x703;
/// eDP: controle de tela (bit 0 = luz ligada), modo da luz (0x721) e brilho MSB/LSB (0x722/0x723).
pub const EDP_DISPLAY_CONTROL: u32 = 0x720;

pub const LANE_COUNT_ENHANCED_FRAME_EN: u8 = 1 << 7;
pub const TRAINING_PATTERN_DISABLE: u8 = 0;
pub const TRAINING_PATTERN_1: u8 = 1;
pub const TRAINING_PATTERN_2: u8 = 2;
pub const TRAINING_PATTERN_3: u8 = 3;
pub const LINK_SCRAMBLING_DISABLE: u8 = 1 << 5;
pub const TRAIN_MAX_SWING_REACHED: u8 = 1 << 2;
pub const TRAIN_MAX_PRE_EMPHASIS_REACHED: u8 = 1 << 5;
pub const SET_POWER_D0: u8 = 1;
pub const SET_POWER_D3: u8 = 2;
pub const CHANNEL_CODING_8B10B: u8 = 1;

const LANE_CR_DONE: u8 = 1;
const LANE_CHANNEL_EQ_DONE: u8 = 2;
const LANE_SYMBOL_LOCKED: u8 = 4;
const INTERLANE_ALIGN_DONE: u8 = 1;

/// Codigo de `MAX_LINK_RATE`/`LINK_BW_SET` -> clock de simbolo do enlace em kHz (ex.: 0x0A -> 270000 = 2,7 Gb/s por pista).
pub fn bw_code_to_khz(code: u8) -> u32 { code as u32 * 27_000 }
pub fn khz_to_bw_code(khz: u32) -> Option<u8> {
    if khz % 27_000 != 0 { return None; }
    match khz / 27_000 { c @ (6 | 10 | 20 | 30) => Some(c as u8), _ => None }
}

/// Capacidades do receptor (painel).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SinkCaps {
    /// DPCD 0x000..0x00F crus.
    pub raw: [u8; 16],
    /// Revisao do DPCD (0x11 = 1.1, 0x12 = 1.2, 0x14 = 1.4).
    pub rev: u8,
    pub max_rate_khz: u32,
    pub max_lanes: u8,
    pub enhanced_framing: bool,
    pub tps3: bool,
    pub tps4: bool,
    pub max_downspread: bool,
    pub no_aux_handshake: bool,
    /// DPCD 0x00D (eDP: ASSR, framing change, controle de tela por DPCD).
    pub edp_config_cap: u8,
    pub aux_rd_interval: u8,
    /// DPCD 0x700..0x703 (eDP).
    pub edp: [u8; 4],
    /// Tabela eDP 1.4 de taxas (DPCD 0x010..0x01F), em kHz de clock de simbolo, crescente. Vazia = so `MAX_LINK_RATE`.
    pub rates: [u32; 8],
    pub n_rates: u8,
}

impl SinkCaps {
    pub fn parse(base: &[u8; 16], edp: &[u8; 4], rate_table: &[u8; 16]) -> SinkCaps {
        let mut c = SinkCaps { raw: *base, rev: base[0], max_rate_khz: bw_code_to_khz(base[1]), max_lanes: base[2] & 0x1F,
            enhanced_framing: base[2] & 0x80 != 0, tps3: base[2] & 0x40 != 0, tps4: base[3] & 0x80 != 0,
            max_downspread: base[3] & 1 != 0, no_aux_handshake: base[3] & 0x40 != 0, edp_config_cap: base[0x0D],
            aux_rd_interval: base[0x0E] & 0x7F, edp: *edp, rates: [0; 8], n_rates: 0 };
        // eDP 1.4: so vale a tabela se o painel for eDP 1.4+ (DPCD 0x700 >= 3)
        if edp[0] >= 3 {
            for i in 0..8 {
                let v = u16::from_le_bytes([rate_table[2 * i], rate_table[2 * i + 1]]) as u32;
                if v == 0 { break; }
                c.rates[c.n_rates as usize] = v * 20; // unidades de 200 kHz de taxa -> kHz de simbolo
                c.n_rates += 1;
            }
            c.rates[..c.n_rates as usize].sort_unstable();
        }
        c
    }

    /// O painel e eDP (tem registradores 0x700+) e qual versao.
    pub fn edp_version(&self) -> Option<&'static str> {
        match self.edp[0] { 0 if self.edp == [0; 4] => None, 0 => Some("1.1"), 1 => Some("1.2"), 2 => Some("1.3"), 3 => Some("1.4"), 4 => Some("1.4a"), 5 => Some("1.4b"), _ => Some("1.5+") }
    }

    /// Taxas que o painel aceita (kHz de simbolo, crescente).
    pub fn link_rates(&self) -> Vec<u32> {
        if self.n_rates > 0 { return self.rates[..self.n_rates as usize].to_vec(); }
        [162_000, 270_000, 540_000, 810_000].iter().copied().filter(|&r| r <= self.max_rate_khz).collect()
    }

    /// Indice em `LINK_RATE_SET` para `khz`, quando o painel usa a tabela eDP 1.4.
    pub fn rate_select(&self, khz: u32) -> Option<u8> {
        self.rates[..self.n_rates as usize].iter().position(|&r| r == khz).map(|i| i as u8)
    }

    /// Espera entre ajustes na recuperacao de clock (us): 100 us (DP 1.4: o intervalo do 0x00E vale so para EQ).
    pub fn cr_delay_us(&self) -> u32 { if self.rev >= 0x14 || self.aux_rd_interval == 0 { 100 } else { self.aux_rd_interval as u32 * 4000 } }
    /// Espera entre ajustes na equalizacao (us): 400 us ou `intervalo * 4 ms`.
    pub fn eq_delay_us(&self) -> u32 { if self.aux_rd_interval == 0 { 400 } else { self.aux_rd_interval as u32 * 4000 } }

    /// O painel liga a luz de fundo por AUX (DPCD 0x701 bit 2).
    pub fn aux_backlight(&self) -> bool { self.edp[1] & (1 << 2) != 0 }

    /// Sanidade minima: revisao conhecida, pelo menos uma pista e uma taxa.
    pub fn valid(&self) -> bool { self.rev >= 0x10 && self.rev <= 0x20 && matches!(self.max_lanes, 1 | 2 | 4) && !self.link_rates().is_empty() }
}

/// Le as capacidades (0x000..0x00F, 0x700..0x703 e a tabela de taxas eDP 1.4).
pub fn read_caps<H: Hw + ?Sized>(aux: &mut Aux, h: &mut H) -> Result<SinkCaps, AuxError> {
    let mut base = [0u8; 16];
    aux.native_read(h, DPCD_REV, &mut base)?;
    let mut edp = [0u8; 4];
    // paineis DP comuns podem dar NACK aqui: nao e erro
    if aux.native_read(h, EDP_DPCD_REV, &mut edp).is_err() { edp = [0; 4]; }
    let mut rates = [0u8; 16];
    if edp[0] >= 3 && aux.native_read(h, SUPPORTED_LINK_RATES, &mut rates).is_err() { rates = [0; 16]; }
    Ok(SinkCaps::parse(&base, &edp, &rates))
}

/// DPCD 0x202..0x207.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkStatus { pub raw: [u8; 6] }

impl LinkStatus {
    fn lane(&self, l: usize) -> u8 { (self.raw[l / 2] >> (4 * (l % 2))) & 0xF }
    pub fn cr_done(&self, lanes: u8) -> bool { (0..lanes as usize).all(|l| self.lane(l) & LANE_CR_DONE != 0) }
    pub fn eq_done(&self, lanes: u8) -> bool {
        self.raw[2] & INTERLANE_ALIGN_DONE != 0
            && (0..lanes as usize).all(|l| self.lane(l) & (LANE_CR_DONE | LANE_CHANNEL_EQ_DONE | LANE_SYMBOL_LOCKED) == (LANE_CR_DONE | LANE_CHANNEL_EQ_DONE | LANE_SYMBOL_LOCKED))
    }
    /// Pedido de ajuste do painel para a pista `l`: (swing 0..3, pre-enfase 0..3).
    pub fn adjust(&self, l: usize) -> (u8, u8) {
        let v = (self.raw[4 + l / 2] >> (4 * (l % 2))) & 0xF;
        (v & 3, (v >> 2) & 3)
    }
    /// Maior pedido entre as pistas (o i915 usa o mesmo nivel para todas).
    pub fn max_adjust(&self, lanes: u8) -> (u8, u8) {
        (0..lanes as usize).fold((0, 0), |(v, p), l| { let (a, b) = self.adjust(l); (v.max(a), p.max(b)) })
    }
}

pub fn read_status<H: Hw + ?Sized>(aux: &mut Aux, h: &mut H) -> Result<LinkStatus, AuxError> {
    let mut raw = [0u8; 6];
    aux.native_read(h, LANE0_1_STATUS, &mut raw)?;
    Ok(LinkStatus { raw })
}

/// Byte de `TRAINING_LANEx_SET` para swing/pre-enfase, marcando os maximos que a fonte alcanca.
pub fn lane_set(vs: u8, pe: u8, vs_max: u8, pe_max: u8) -> u8 {
    let mut b = (vs & 3) | ((pe & 3) << 3);
    if vs >= vs_max { b |= TRAIN_MAX_SWING_REACHED; }
    if pe >= pe_max { b |= TRAIN_MAX_PRE_EMPHASIS_REACHED; }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_classic_dp_and_edp14_rate_table() {
        let mut base = [0u8; 16];
        base[0] = 0x12; base[1] = 0x0A; base[2] = 0x82; base[0x0E] = 0;
        let c = SinkCaps::parse(&base, &[0; 4], &[0; 16]);
        assert_eq!((c.max_rate_khz, c.max_lanes, c.enhanced_framing, c.tps3), (270_000, 2, true, false));
        assert_eq!(c.link_rates(), [162_000, 270_000]);
        assert!(c.edp_version().is_none() && c.valid());
        assert_eq!((c.cr_delay_us(), c.eq_delay_us()), (100, 400));
        // eDP 1.4 com tabela: 1.62, 2.16, 2.43, 2.7 (valores em 200 kHz: 8100, 10800, 12150, 13500)
        let mut t = [0u8; 16];
        for (i, v) in [13500u16, 8100, 10800, 12150].iter().enumerate() { t[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes()); }
        let c = SinkCaps::parse(&base, &[3, 0, 0, 0], &t);
        assert_eq!(c.link_rates(), [162_000, 216_000, 243_000, 270_000], "ordenado");
        assert_eq!(c.rate_select(216_000), Some(1));
        assert_eq!(c.edp_version(), Some("1.4"));
        // tabela ignorada em eDP < 1.4
        assert_eq!(SinkCaps::parse(&base, &[2, 0, 0, 0], &t).n_rates, 0);
    }

    #[test]
    fn link_status_per_lane_and_adjust() {
        // pista 0: CR+EQ+SYM; pista 1: so CR. alinhado. ajuste: pista0 vs1 pe0, pista1 vs2 pe1
        let s = LinkStatus { raw: [0x17, 0x00, 0x01, 0x00, 0x01 | (0x06 << 4), 0x00] };
        assert!(s.cr_done(2) && !s.eq_done(2) && s.eq_done(1));
        assert_eq!(s.adjust(0), (1, 0));
        assert_eq!(s.adjust(1), (2, 1));
        assert_eq!(s.max_adjust(2), (2, 1));
        assert_eq!(lane_set(2, 1, 3, 3), 0x0A);
        assert_eq!(lane_set(3, 0, 3, 3) & TRAIN_MAX_SWING_REACHED, TRAIN_MAX_SWING_REACHED);
        assert_eq!(khz_to_bw_code(270_000), Some(0x0A));
        assert_eq!(khz_to_bw_code(216_000), None, "taxa intermediaria so pela tabela");
    }
}
