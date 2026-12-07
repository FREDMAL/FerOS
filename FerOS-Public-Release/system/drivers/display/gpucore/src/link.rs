//! C3.173 — enlace eDP: escolha da configuracao (taxa x pistas), valores M/N e o treinamento do enlace
//! (Clock Recovery com TPS1 e Channel Equalization com TPS2/TPS3), no mesmo algoritmo do `intel_dp_link_training.c`.
//!
//! O treinamento e escrito sobre o trait `DpPhy` (fonte + AUX), para ser testado contra um painel simulado.
use crate::aux::AuxError;
use crate::dpcd::{self, LinkStatus, SinkCaps};
use crate::timing::Timing;
use alloc::vec::Vec;

/// Configuracao de enlace pedida.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkConfig {
    /// Clock de simbolo em kHz por pista (270000 = 2,7 Gb/s).
    pub rate_khz: u32,
    pub lanes: u8,
    pub enhanced_framing: bool,
    /// Bits por pixel no enlace (18 = 6 bpc, 24 = 8 bpc, 30 = 10 bpc).
    pub bpp: u8,
}

impl LinkConfig {
    pub fn mbps(&self) -> u32 { self.rate_khz / 100 }
    /// Cabe o fluxo de pixels? (8b/10b: cada pista leva `rate_khz * 8` kbit/s de dados.)
    pub fn fits(&self, pclk_khz: u32) -> bool { pclk_khz as u64 * self.bpp as u64 <= self.rate_khz as u64 * self.lanes as u64 * 8 }
    /// Ocupacao do enlace em por mil.
    pub fn usage_permille(&self, pclk_khz: u32) -> u32 {
        let cap = self.rate_khz as u64 * self.lanes as u64 * 8;
        if cap == 0 { 0 } else { (pclk_khz as u64 * self.bpp as u64 * 1000 / cap) as u32 }
    }
}

/// M/N de dados e do enlace (o i915/BIOS usam N constante e TU de 64).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MN { pub tu: u32, pub data_m: u32, pub data_n: u32, pub link_m: u32, pub link_n: u32 }

const M_N_MASK: u64 = 0xFF_FFFF;

fn reduce(mut m: u64, mut n: u64) -> (u32, u32) {
    while m > M_N_MASK || n > M_N_MASK { m >>= 1; n >>= 1; }
    (m as u32, n as u32)
}

fn compute(m: u64, n: u64, constant_n: u64) -> (u32, u32) {
    if n == 0 { return (0, 0); }
    reduce(m * constant_n / n, constant_n)
}

/// `intel_link_compute_m_n`: dados = bpp*pclk / (link*pistas*8) com N 0x8000000; enlace = pclk/link com N 0x80000.
pub fn compute_m_n(bpp: u32, lanes: u32, pclk_khz: u32, link_khz: u32) -> MN {
    let (data_m, data_n) = compute(bpp as u64 * pclk_khz as u64, link_khz as u64 * lanes as u64 * 8, 0x800_0000);
    let (link_m, link_n) = compute(pclk_khz as u64, link_khz as u64, 0x8_0000);
    MN { tu: 64, data_m, data_n, link_m, link_n }
}

impl MN {
    /// `PIPE_DATA_M1` com o TU nos bits 30:25.
    pub fn data_m_reg(&self) -> u32 { ((self.tu - 1) << 25) | self.data_m }
}

/// Configuracoes candidatas, em ordem de preferencia: a do firmware (se ainda servir), depois mais pistas e taxa maior
/// (paineis eDP sao validados pelo fabricante na configuracao maxima), depois as menores que ainda cabem.
pub fn candidates(caps: &SinkCaps, source_rates: &[u32], source_lanes: u8, t: &Timing, bpp: u8, firmware: Option<LinkConfig>) -> Vec<LinkConfig> {
    let sink_rates = caps.link_rates();
    let mut rates: Vec<u32> = source_rates.iter().copied().filter(|r| sink_rates.contains(r)).collect();
    rates.sort_unstable_by(|a, b| b.cmp(a));
    let max_lanes = caps.max_lanes.min(source_lanes);
    let mut out = Vec::new();
    if let Some(f) = firmware {
        if rates.contains(&f.rate_khz) && f.lanes <= max_lanes && f.fits(t.clock_khz) { out.push(LinkConfig { bpp, enhanced_framing: caps.enhanced_framing, ..f }); }
    }
    for lanes in [4u8, 2, 1] {
        if lanes > max_lanes { continue; }
        for &r in &rates {
            let c = LinkConfig { rate_khz: r, lanes, enhanced_framing: caps.enhanced_framing, bpp };
            if c.fits(t.clock_khz) && !out.contains(&c) { out.push(c); }
        }
    }
    out
}

/// Fonte (DDI + gerador de padroes) e AUX vistos pelo treinamento.
pub trait DpPhy {
    /// Padrao de treinamento na fonte: 0 = normal (video), 1/2/3 = TPS1/TPS2/TPS3.
    fn set_source_pattern(&mut self, tp: u8);
    /// Nivel de swing e pre-enfase na fonte (todas as pistas).
    fn set_source_levels(&mut self, vs: u8, pe: u8);
    /// Maior swing da fonte e maior pre-enfase permitida para um swing (SKL: swing + pre-enfase <= 3).
    fn max_vswing(&self) -> u8 { 3 }
    fn max_preemph(&self, vs: u8) -> u8 { 3u8.saturating_sub(vs) }
    fn dpcd_read(&mut self, addr: u32, buf: &mut [u8]) -> Result<(), AuxError>;
    fn dpcd_write(&mut self, addr: u32, data: &[u8]) -> Result<(), AuxError>;
    fn delay_us(&mut self, us: u32);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage { Configure, ClockRecovery, ChannelEq, Finish }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainError { pub stage: Stage, pub reason: &'static str, pub status: LinkStatus, pub vs: u8, pub pe: u8 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trained { pub vs: u8, pub pe: u8, pub cr_loops: u32, pub eq_loops: u32, pub pattern: u8, pub status: LinkStatus }

fn status<P: DpPhy + ?Sized>(p: &mut P) -> Result<LinkStatus, AuxError> {
    let mut raw = [0u8; 6];
    p.dpcd_read(dpcd::LANE0_1_STATUS, &mut raw)?;
    Ok(LinkStatus { raw })
}

fn clamp<P: DpPhy + ?Sized>(p: &P, vs: u8, pe: u8) -> (u8, u8) {
    let vs = vs.min(p.max_vswing());
    (vs, pe.min(p.max_preemph(vs)))
}

fn write_pattern_and_levels<P: DpPhy + ?Sized>(p: &mut P, tp: u8, vs: u8, pe: u8, lanes: u8) -> Result<(), AuxError> {
    let mut buf = [0u8; 5];
    buf[0] = tp | if tp != 0 { dpcd::LINK_SCRAMBLING_DISABLE } else { 0 };
    let ls = dpcd::lane_set(vs, pe, p.max_vswing(), p.max_preemph(vs));
    for b in buf[1..1 + lanes as usize].iter_mut() { *b = ls; }
    p.dpcd_write(dpcd::TRAINING_PATTERN_SET, &buf[..1 + lanes as usize])
}

fn write_levels<P: DpPhy + ?Sized>(p: &mut P, vs: u8, pe: u8, lanes: u8) -> Result<(), AuxError> {
    let ls = dpcd::lane_set(vs, pe, p.max_vswing(), p.max_preemph(vs));
    let buf = [ls; 4];
    p.dpcd_write(dpcd::TRAINING_LANE0_SET, &buf[..lanes as usize])
}

/// Treina o enlace. O chamador ja ligou o DDI (com o padrao TPS1 na fonte) e o clock do enlace.
pub fn train<P: DpPhy + ?Sized>(p: &mut P, caps: &SinkCaps, cfg: &LinkConfig) -> Result<Trained, TrainError> {
    let lanes = cfg.lanes;
    let fail = |stage, reason, status, vs, pe| TrainError { stage, reason, status, vs, pe };
    let aux_fail = |stage| move |_e: AuxError| TrainError { stage, reason: "AUX falhou durante o treinamento", status: LinkStatus::default(), vs: 0, pe: 0 };
    // 1. configura o receptor: taxa (codigo ou indice da tabela eDP 1.4), pistas, sem spread, 8b/10b
    match caps.rate_select(cfg.rate_khz) {
        Some(i) => {
            p.dpcd_write(dpcd::LINK_BW_SET, &[0]).map_err(aux_fail(Stage::Configure))?;
            p.dpcd_write(dpcd::LINK_RATE_SET, &[i]).map_err(aux_fail(Stage::Configure))?;
        }
        None => {
            let code = dpcd::khz_to_bw_code(cfg.rate_khz).ok_or(fail(Stage::Configure, "taxa sem codigo DPCD e fora da tabela do painel", LinkStatus::default(), 0, 0))?;
            p.dpcd_write(dpcd::LINK_BW_SET, &[code]).map_err(aux_fail(Stage::Configure))?;
        }
    }
    let lc = lanes | if cfg.enhanced_framing { dpcd::LANE_COUNT_ENHANCED_FRAME_EN } else { 0 };
    p.dpcd_write(dpcd::LANE_COUNT_SET, &[lc]).map_err(aux_fail(Stage::Configure))?;
    p.dpcd_write(dpcd::DOWNSPREAD_CTRL, &[0, dpcd::CHANNEL_CODING_8B10B]).map_err(aux_fail(Stage::Configure))?;

    // 2. Clock Recovery (TPS1)
    let (mut vs, mut pe) = (0u8, 0u8);
    p.set_source_levels(vs, pe);
    p.set_source_pattern(dpcd::TRAINING_PATTERN_1);
    write_pattern_and_levels(p, dpcd::TRAINING_PATTERN_1, vs, pe, lanes).map_err(aux_fail(Stage::ClockRecovery))?;
    let mut voltage_tries = 1u32;
    let mut cr_loops = 0u32;
    let mut st;
    loop {
        cr_loops += 1;
        p.delay_us(caps.cr_delay_us());
        st = status(p).map_err(aux_fail(Stage::ClockRecovery))?;
        if st.cr_done(lanes) { break; }
        if cr_loops >= 80 { return Err(fail(Stage::ClockRecovery, "recuperacao de clock nao terminou em 80 tentativas", st, vs, pe)); }
        if vs >= p.max_vswing() { return Err(fail(Stage::ClockRecovery, "swing maximo sem travar o clock", st, vs, pe)); }
        let (rv, rp) = st.max_adjust(lanes);
        let (nv, np) = clamp(p, rv, rp);
        if nv == vs { voltage_tries += 1; if voltage_tries >= 5 { return Err(fail(Stage::ClockRecovery, "mesmo swing pedido 5 vezes", st, vs, pe)); } } else { voltage_tries = 1; }
        vs = nv; pe = np;
        p.set_source_levels(vs, pe);
        write_levels(p, vs, pe, lanes).map_err(aux_fail(Stage::ClockRecovery))?;
    }

    // 3. Channel Equalization (TPS3 se os dois lados suportam; senao TPS2)
    let tp = if caps.tps3 { dpcd::TRAINING_PATTERN_3 } else { dpcd::TRAINING_PATTERN_2 };
    p.set_source_pattern(tp);
    write_pattern_and_levels(p, tp, vs, pe, lanes).map_err(aux_fail(Stage::ChannelEq))?;
    let mut eq_loops = 0u32;
    loop {
        eq_loops += 1;
        p.delay_us(caps.eq_delay_us());
        st = status(p).map_err(aux_fail(Stage::ChannelEq))?;
        if !st.cr_done(lanes) { return Err(fail(Stage::ChannelEq, "perdeu o clock durante a equalizacao", st, vs, pe)); }
        if st.eq_done(lanes) { break; }
        if eq_loops >= 5 { return Err(fail(Stage::ChannelEq, "equalizacao nao terminou em 5 tentativas", st, vs, pe)); }
        let (rv, rp) = st.max_adjust(lanes);
        let (nv, np) = clamp(p, rv, rp);
        vs = nv; pe = np;
        p.set_source_levels(vs, pe);
        write_levels(p, vs, pe, lanes).map_err(aux_fail(Stage::ChannelEq))?;
    }

    // 4. fim: video normal na fonte e treinamento desligado no painel (scrambling volta)
    p.set_source_pattern(dpcd::TRAINING_PATTERN_DISABLE);
    p.dpcd_write(dpcd::TRAINING_PATTERN_SET, &[dpcd::TRAINING_PATTERN_DISABLE]).map_err(aux_fail(Stage::Finish))?;
    Ok(Trained { vs, pe, cr_loops, eq_loops, pattern: tp, status: st })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Painel que trava o clock com swing >= `cr_vs` e equaliza com pre-enfase >= `eq_pe`, pedindo esses valores.
    struct FakeSink { dpcd: HashMap<u32, u8>, src_tp: u8, src: (u8, u8), cr_vs: u8, eq_pe: u8, lanes: u8, writes: Vec<(u32, Vec<u8>)>, waited: u32 }
    impl FakeSink {
        fn new(cr_vs: u8, eq_pe: u8, lanes: u8) -> Self { FakeSink { dpcd: HashMap::new(), src_tp: 0, src: (0, 0), cr_vs, eq_pe, lanes, writes: Vec::new(), waited: 0 } }
        fn eval(&mut self) {
            let tp = self.dpcd.get(&0x102).copied().unwrap_or(0) & 3;
            let set = self.dpcd.get(&0x103).copied().unwrap_or(0);
            let (vs, pe) = (set & 3, (set >> 3) & 3);
            assert_eq!((vs, pe), self.src, "fonte e painel com niveis diferentes");
            assert_eq!(tp, self.src_tp, "padrao diferente entre fonte e painel");
            let cr = vs >= self.cr_vs && tp != 0;
            let eq = cr && (tp == 2 || tp == 3) && pe >= self.eq_pe;
            let lane = (cr as u8) | if eq { 6 } else { 0 };
            let both = lane | (lane << 4);
            self.dpcd.insert(0x202, if self.lanes > 1 { both } else { lane });
            self.dpcd.insert(0x203, if self.lanes > 2 { both } else { 0 });
            self.dpcd.insert(0x204, eq as u8);
            let adj = self.cr_vs.max(vs) | (if cr { self.eq_pe } else { 0 }) << 2;
            self.dpcd.insert(0x206, adj | (adj << 4));
            self.dpcd.insert(0x207, adj | (adj << 4));
        }
    }
    impl DpPhy for FakeSink {
        fn set_source_pattern(&mut self, tp: u8) { self.src_tp = tp; }
        fn set_source_levels(&mut self, vs: u8, pe: u8) { self.src = (vs, pe); }
        fn dpcd_read(&mut self, addr: u32, buf: &mut [u8]) -> Result<(), AuxError> {
            if addr == 0x202 { self.eval(); }
            for (i, b) in buf.iter_mut().enumerate() { *b = self.dpcd.get(&(addr + i as u32)).copied().unwrap_or(0); }
            Ok(())
        }
        fn dpcd_write(&mut self, addr: u32, data: &[u8]) -> Result<(), AuxError> {
            for (i, b) in data.iter().enumerate() { self.dpcd.insert(addr + i as u32, *b); }
            self.writes.push((addr, data.to_vec()));
            Ok(())
        }
        fn delay_us(&mut self, us: u32) { self.waited += us; }
    }

    fn caps(tps3: bool) -> SinkCaps {
        let mut b = [0u8; 16];
        b[0] = 0x12; b[1] = 0x0A; b[2] = 0x82 | if tps3 { 0x40 } else { 0 };
        SinkCaps::parse(&b, &[0; 4], &[0; 16])
    }

    #[test]
    fn m_n_matches_bios_style_constant_n() {
        // 145,2 MHz, 24 bpp, 2 pistas a 2,7 Gb/s
        let mn = compute_m_n(24, 2, 145_200, 270_000);
        assert_eq!(mn.data_n, 0x80_0000);
        assert_eq!(mn.link_n, 0x8_0000);
        // M/N reproduz a razao com erro < 1e-6
        let ratio = mn.data_m as f64 / mn.data_n as f64;
        assert!((ratio - (24.0 * 145_200.0) / (270_000.0 * 2.0 * 8.0)).abs() < 1e-6, "{ratio}");
        assert!((mn.link_m as f64 / mn.link_n as f64 - 145_200.0 / 270_000.0).abs() < 1e-5);
        assert_eq!(mn.data_m_reg() >> 25, 63);
    }

    #[test]
    fn candidates_prefer_firmware_then_max_and_respect_bandwidth() {
        let t = crate::timing::Timing { clock_khz: 145_200, h_active: 1800, h_sync_start: 1848, h_sync_end: 1880, h_total: 1960, v_active: 1200, v_sync_start: 1203, v_sync_end: 1213, v_total: 1235, hsync_pos: true, vsync_pos: false, interlaced: false };
        let c = caps(false);
        let fw = LinkConfig { rate_khz: 270_000, lanes: 2, enhanced_framing: true, bpp: 24 };
        let list = candidates(&c, &[162_000, 270_000, 540_000], 4, &t, 24, Some(fw));
        assert_eq!(list[0], fw);
        // 1 pista a 2,7 nao carrega 145 MHz x 24 bits; 2 pistas a 1,62 tambem nao (3,48 > 2,59 Gb/s)
        assert!(list.iter().all(|l| l.fits(t.clock_khz)));
        assert!(!list.iter().any(|l| l.lanes == 1));
        assert!(!list.iter().any(|l| l.lanes == 2 && l.rate_khz == 162_000));
        assert_eq!(list.len(), 1, "o painel so tem 2 pistas e 2,7 Gb/s: {list:?}");
    }

    #[test]
    fn training_follows_adjust_requests_through_cr_and_eq() {
        let mut s = FakeSink::new(2, 1, 2);
        let cfg = LinkConfig { rate_khz: 270_000, lanes: 2, enhanced_framing: true, bpp: 24 };
        let r = train(&mut s, &caps(true), &cfg).unwrap();
        assert_eq!((r.vs, r.pe), (2, 1));
        assert_eq!(r.pattern, 3, "TPS3 quando o painel anuncia");
        assert_eq!(s.dpcd[&0x100], 0x0A);
        assert_eq!(s.dpcd[&0x101], 0x82);
        assert_eq!(s.dpcd[&0x108], 1);
        assert_eq!(s.dpcd[&0x102], 0, "treinamento desligado no fim");
        assert_eq!(s.src_tp, 0, "fonte voltou ao padrao normal");
        assert!(r.cr_loops >= 2 && r.eq_loops >= 2);
    }

    #[test]
    fn training_fails_cleanly_when_the_sink_never_locks() {
        let mut s = FakeSink::new(9, 0, 2); // nunca trava
        let cfg = LinkConfig { rate_khz: 270_000, lanes: 2, enhanced_framing: true, bpp: 24 };
        let e = train(&mut s, &caps(false), &cfg).unwrap_err();
        assert_eq!(e.stage, Stage::ClockRecovery);
        let mut s = FakeSink::new(1, 3, 2); // trava o clock mas pede pre-enfase 3 com swing 1 (fora do permitido)
        let e = train(&mut s, &caps(false), &cfg).unwrap_err();
        assert_eq!(e.stage, Stage::ChannelEq);
    }

    #[test]
    fn edp14_rate_table_uses_link_rate_set() {
        let mut b = [0u8; 16];
        b[0] = 0x14; b[1] = 0x0A; b[2] = 0x82;
        let mut t = [0u8; 16];
        for (i, v) in [8100u16, 10800, 13500].iter().enumerate() { t[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes()); }
        let c = SinkCaps::parse(&b, &[3, 0, 0, 0], &t);
        let mut s = FakeSink::new(0, 0, 2);
        train(&mut s, &c, &LinkConfig { rate_khz: 216_000, lanes: 2, enhanced_framing: true, bpp: 24 }).unwrap();
        assert_eq!((s.dpcd[&0x100], s.dpcd[&0x115]), (0, 1));
    }
}
