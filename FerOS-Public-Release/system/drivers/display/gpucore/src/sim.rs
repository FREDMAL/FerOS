//! C3.173 — simulador do motor de exibicao Gen9 + painel eDP, so para os testes no host.
//!
//! Modela o suficiente para exercitar o driver de ponta a ponta com tempo virtual: AUX (nativo e I2C com segmento E-DDC),
//! DPCD, EDID, treinamento do enlace (o painel trava o clock com swing >= `cr_vs` e equaliza com pre-enfase >= `eq_pe`,
//! e confere se fonte e painel combinam: padrao, niveis, taxa, pistas, clock do DDI), sequenciador do painel com atrasos,
//! pipe com contador de quadros, PCU (troca de CDCLK) e GGTT. Toda escrita fora de ordem vira uma "violacao" registrada
//! (as regras sao as que o i915 respeita), e os testes exigem zero violacoes.
use crate::aux::{DONE, MESSAGE_SIZE_MASK, MESSAGE_SIZE_SHIFT, SEND_BUSY, TIME_OUT_ERROR};
use crate::hw::Hw;
use crate::link::compute_m_n;
use crate::skl::*;
use crate::timing::Timing;
use crate::{Mmio, MmioW, BAR0_LEN};
use std::collections::HashMap;
use std::string::String;
use std::vec::Vec;

const AUX_CTL: usize = crate::aux::AUX_CH_CTL_A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power { Off, Up(u64), On, Down(u64) }

pub struct Sim {
    pub regs: HashMap<usize, u32>,
    pub t: u64,
    pub writes: Vec<(usize, u32)>,
    pub violations: Vec<String>,
    pub dpcd: HashMap<u32, u8>,
    pub edid: Vec<u8>,
    pub seg_writes: u32,
    seg: u8,
    off: usize,
    power: Power,
    cycle_until: u64,
    vdd_at: Option<u64>,
    pub up_us: u64,
    pub down_us: u64,
    pub cycle_us: u64,
    pub cr_vs: u8,
    pub eq_pe: u8,
    pub trained: bool,
    /// Proximas N tentativas de treinamento nunca travam o clock.
    pub fail_trainings: u32,
    training_failing: bool,
    /// Proximas N leituras nativas recebem DEFER antes do ACK.
    pub defers: u32,
    pub aux_dead: bool,
    pipe_on_at: u64,
    frame_base: u32,
    pcode_prepared: bool,
    pub voltage: Option<u32>,
}

fn level_of(index: u32) -> (u8, u8) {
    match index { 0..=3 => (0, index as u8), 4..=6 => (1, (index - 4) as u8), 7 | 8 => (2, (index - 7) as u8), _ => (3, 0) }
}

impl Sim {
    pub fn blank() -> Sim {
        Sim { regs: HashMap::new(), t: 0, writes: Vec::new(), violations: Vec::new(), dpcd: HashMap::new(), edid: Vec::new(), seg_writes: 0, seg: 0, off: 0,
            power: Power::Off, cycle_until: 0, vdd_at: None, up_us: 210_000, down_us: 500_000, cycle_us: 500_000, cr_vs: 1, eq_pe: 0, trained: false,
            fail_trainings: 0, training_failing: false, defers: 0, aux_dead: false, pipe_on_at: 0, frame_base: 1000, pcode_prepared: false, voltage: None }
    }

    /// Estado que o GOP do Surface Go deixa (segundo o diagnostico das versoes anteriores): painel nativo, buffer 1024x768
    /// do GRUB em 0 ampliado pelo escalador, 2 pistas a 2,7 Gb/s, 8 bpc, luz pelo PWM do PCH.
    pub fn surface_go(t: &Timing, edid: Vec<u8>) -> Sim {
        let mut s = Sim::blank();
        let r = &mut s.regs;
        r.insert(PWR_WELL_CTL1, PW_1_STATE | (1 << 29) | PW_2_STATE | (1 << 31) | PW_MISC_IO_STATE | 2 | PW_DDI_A_E_STATE | PW_DDI_A_E_REQ);
        r.insert(CDCLK_CTL, (2 << 26) | 673);
        r.insert(LCPLL1_CTL, LCPLL_PLL_ENABLE | LCPLL_PLL_LOCK);
        r.insert(DPLL_CTRL1, DPLL0_OVERRIDE | (1 << 1));
        r.insert(DPLL_CTRL2, DDI_A_SEL_OVERRIDE);
        r.insert(DPLL_STATUS, 1);
        r.insert(DDI_BUF_CTL_A, DDI_BUF_CTL_ENABLE | (trans_index(1, 0) << 24) | (1 << 1));
        for i in 0..10 { r.insert(DDI_BUF_TRANS_A + 8 * i, 0x1000 + i as u32); r.insert(DDI_BUF_TRANS_A + 8 * i + 4, 0xA0 + i as u32); }
        r.insert(DP_TP_CTL_A, DP_TP_CTL_ENABLE | DP_TP_CTL_ENHANCED_FRAME | DP_TP_CTL_NORMAL);
        for (i, v) in t.trans_regs().iter().enumerate() { r.insert(TRANS_EDP + 4 * i, *v); }
        let mn = compute_m_n(24, 2, t.clock_khz, 270_000);
        r.insert(TRANS_EDP_DATA_M1, mn.data_m_reg());
        r.insert(TRANS_EDP_DATA_N1, mn.data_n);
        r.insert(TRANS_EDP_LINK_M1, mn.link_m);
        r.insert(TRANS_EDP_LINK_N1, mn.link_n);
        r.insert(TRANS_EDP_DDI_FUNC_CTL, ddi_func_value(t, 8, 2, 0));
        r.insert(TRANS_EDP_MSA_MISC, msa_misc(8));
        r.insert(TRANSCONF_EDP, TRANSCONF_ENABLE | TRANSCONF_STATE);
        r.insert(PIPESRC_A, (1023 << 16) | 767);
        r.insert(PS_CTRL_1A, PS_SCALER_EN);
        r.insert(PS_WIN_SZ_1A, (t.h_active << 16) | t.v_active);
        r.insert(PLANE_CTL_1A, PLANE_CTL_ENABLE | PLANE_CTL_FORMAT_XRGB8888);
        r.insert(PLANE_STRIDE_1A, 64);
        r.insert(PLANE_SIZE_1A, (767 << 16) | 1023);
        r.insert(PLANE_BUF_CFG_1A, 863 << 16);
        r.insert(CUR_BUF_CFG_A, (895 << 16) | 864);
        r.insert(PLANE_WM_1A_0, PLANE_WM_EN | (2 << 14) | 40);
        r.insert(PP_CONTROL, PANEL_POWER_ON | PANEL_POWER_RESET | EDP_BLC_ENABLE);
        r.insert(PP_ON_DELAYS, (2100 << 16) | 500);
        r.insert(PP_OFF_DELAYS, (5000 << 16) | 500);
        r.insert(PP_DIVISOR, (0x4AF6 << 8) | 6);
        r.insert(BLC_PWM_PCH_CTL1, BLM_PCH_PWM_ENABLE);
        r.insert(BLC_PWM_PCH_CTL2, (1000 << 16) | 600);
        for (a, v) in [(0x000u32, 0x12u8), (0x001, 0x0A), (0x002, 0x82), (0x003, 0x01), (0x700, 0x02), (0x100, 0x0A), (0x101, 0x82), (0x103, 0x01), (0x104, 0x01), (0x600, 1)] { s.dpcd.insert(a, v); }
        s.edid = edid;
        s.power = Power::On;
        s.trained = true;
        s
    }

    /// Mesmo aparelho com o painel e o pipe desligados (por exemplo, depois de um firmware que nao acendeu a tela).
    pub fn panel_off(mut self) -> Sim {
        self.power = Power::Off;
        self.trained = false;
        for (o, v) in [(PP_CONTROL, 0), (TRANSCONF_EDP, 0), (PLANE_CTL_1A, 0), (TRANS_EDP_DDI_FUNC_CTL, 0), (DDI_BUF_CTL_A, DDI_BUF_IS_IDLE), (DP_TP_CTL_A, 0), (PS_CTRL_1A, 0)] { self.regs.insert(o, v); }
        self
    }

    fn v(&self, o: usize) -> u32 { *self.regs.get(&o).unwrap_or(&0) }
    fn violate(&mut self, s: String) { self.violations.push(s); }

    fn tick_power(&mut self) {
        match self.power {
            Power::Up(u) if self.t >= u => self.power = Power::On,
            Power::Down(u) if self.t >= u => { self.power = Power::Off; self.cycle_until = u + self.cycle_us; }
            _ => {}
        }
    }

    pub fn panel_powered(&mut self) -> bool {
        self.tick_power();
        self.power == Power::On || self.vdd_at.is_some_and(|t| self.t >= t + self.up_us)
    }

    pub fn pipe_running(&self) -> bool { self.v(TRANSCONF_EDP) & TRANSCONF_STATE != 0 }

    fn sink_rate_khz(&self) -> u32 { crate::dpcd::bw_code_to_khz(*self.dpcd.get(&0x100).unwrap_or(&0)) }

    fn source_ok(&self) -> Result<(), &'static str> {
        let ddi = self.v(DDI_BUF_CTL_A);
        if ddi & DDI_BUF_CTL_ENABLE == 0 { return Err("DDI desligado"); }
        if self.v(DP_TP_CTL_A) & DP_TP_CTL_ENABLE == 0 { return Err("DP_TP desligado"); }
        let c2 = self.v(DPLL_CTRL2);
        if c2 & DDI_A_CLK_OFF != 0 || c2 & DDI_A_CLK_SEL_MASK != 0 { return Err("clock do DDI A nao roteado ao DPLL0"); }
        if dpll0_rate_khz(self.v(DPLL_CTRL1)) != Some(self.sink_rate_khz()) { return Err("taxa do DPLL0 diferente da do painel"); }
        let lanes = (((ddi >> 1) & 7) + 1) as u8;
        if lanes != *self.dpcd.get(&0x101).unwrap_or(&0) & 0x1F { return Err("pistas diferentes"); }
        Ok(())
    }

    fn eval_link(&mut self) {
        let lanes = (*self.dpcd.get(&0x101).unwrap_or(&1) & 0x1F).max(1);
        let mut st = [0u8; 6];
        let powered = self.panel_powered();
        let tp_sink = *self.dpcd.get(&0x102).unwrap_or(&0) & 3;
        let tp_src = match (self.v(DP_TP_CTL_A) >> 8) & 7 { 0 => 1, 1 => 2, 4 => 3, 3 => 0, _ => 9 };
        let (vs, pe) = level_of((self.v(DDI_BUF_CTL_A) >> 24) & 0xF);
        let set = *self.dpcd.get(&0x103).unwrap_or(&0);
        let ok = powered && self.source_ok().is_ok();
        if !ok { self.trained = false; }
        let (cr, eq) = if !ok { (false, false) } else if tp_sink == 0 { (self.trained && tp_src == 0, self.trained && tp_src == 0) } else {
            if tp_sink == 1 && !self.training_failing && self.fail_trainings > 0 { self.fail_trainings -= 1; self.training_failing = true; }
            if tp_src != tp_sink { self.violations.push(format!("padrao na fonte {} != painel {}", tp_src, tp_sink)); }
            if (set & 3, (set >> 3) & 3) != (vs, pe) { self.violations.push(format!("niveis na fonte {:?} != painel {:?}", (vs, pe), (set & 3, (set >> 3) & 3))); }
            let cr = !self.training_failing && vs >= self.cr_vs;
            let eq = cr && (tp_sink == 2 || tp_sink == 3) && pe >= self.eq_pe;
            if eq { self.trained = true; }
            (cr, eq)
        };
        let lane = (cr as u8) | if eq { 6 } else { 0 };
        for l in 0..lanes as usize { st[l / 2] |= lane << (4 * (l % 2)); }
        st[2] = eq as u8;
        let want_vs = if self.training_failing { vs } else { self.cr_vs.max(vs) };
        let adj = (want_vs & 3) | (if cr { self.eq_pe & 3 } else { 0 }) << 2;
        st[4] = adj | (adj << 4);
        st[5] = adj | (adj << 4);
        for (i, b) in st.iter().enumerate() { self.dpcd.insert(0x202 + i as u32, *b); }
    }

    fn aux(&mut self, ctl: u32) {
        let len = ((ctl & MESSAGE_SIZE_MASK) >> MESSAGE_SIZE_SHIFT) as usize;
        let mut msg = Vec::new();
        for k in 0..len.div_ceil(4) { msg.extend_from_slice(&self.v(AUX_CTL + 4 + 4 * k).to_be_bytes()); }
        msg.truncate(len);
        if self.aux_dead || !self.panel_powered() || len < 3 { self.regs.insert(AUX_CTL, DONE | TIME_OUT_ERROR); return; }
        let req = msg[0] >> 4;
        let addr = ((msg[0] as u32 & 0xF) << 16) | (msg[1] as u32) << 8 | msg[2] as u32;
        let n = if len > 3 { msg[3] as usize + 1 } else { 0 };
        let mut reply: Vec<u8> = std::vec![0];
        match req {
            0x9 => {
                if self.defers > 0 { self.defers -= 1; reply[0] = 0x20; }
                else {
                    if addr <= 0x207 && addr + n as u32 > 0x202 { self.eval_link(); }
                    for i in 0..n { reply.push(*self.dpcd.get(&(addr + i as u32)).unwrap_or(&0)); }
                }
            }
            0x8 => {
                for i in 0..n {
                    let a = addr + i as u32;
                    let b = msg[4 + i];
                    if a == 0x102 && b & 3 == 1 { self.training_failing = false; }
                    if a == 0x102 && b & 3 == 0 && !self.trained && self.source_ok().is_ok() { self.violate("treinamento encerrado sem travar".into()); }
                    self.dpcd.insert(a, b);
                }
            }
            r if r & 0xB <= 1 => {
                let mot = r & 4 != 0;
                let read = r & 1 != 0;
                let a7 = addr as u8;
                if n > 0 && !read {
                    if a7 == 0x30 { self.seg = msg[4]; self.seg_writes += 1; } else if a7 == 0x50 { self.off = msg[4] as usize; }
                } else if n > 0 && read && a7 == 0x50 {
                    let base = self.seg as usize * 256 + self.off;
                    if base + n > self.edid.len() { reply[0] = 0x40; } else { reply.extend_from_slice(&self.edid[base..base + n]); self.off += n; }
                }
                if !mot { self.seg = 0; }
            }
            _ => reply[0] = 0x10,
        }
        for (k, c) in reply.chunks(4).enumerate() {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            self.regs.insert(AUX_CTL + 4 + 4 * k, u32::from_be_bytes(w));
        }
        self.regs.insert(AUX_CTL, DONE | ((reply.len() as u32) << MESSAGE_SIZE_SHIFT));
    }

    fn pp_status(&mut self) -> u32 {
        self.tick_power();
        match self.power {
            Power::On => PP_ON | PP_SEQUENCE_STATE_ON_IDLE,
            Power::Up(_) => 1 << 28,
            Power::Down(_) => PP_ON | (2 << 28),
            Power::Off => if self.t < self.cycle_until { PP_CYCLE_DELAY_ACTIVE } else { 0 },
        }
    }
}

impl Mmio for Sim {
    fn rd(&mut self, o: usize) -> u32 {
        self.t += 1;
        match o {
            PP_STATUS => self.pp_status(),
            PIPE_FRMCOUNT_A => if self.pipe_running() { self.frame_base + ((self.t - self.pipe_on_at) / 16_667) as u32 } else { self.frame_base },
            DDI_BUF_CTL_A => { let v = self.v(o); if v & DDI_BUF_CTL_ENABLE != 0 { v & !DDI_BUF_IS_IDLE } else { v | DDI_BUF_IS_IDLE } }
            _ if (crate::GTT_OFFSET..BAR0_LEN).contains(&o) && !self.regs.contains_key(&o) => {
                let n = ((o - crate::GTT_OFFSET) / 8) as u32;
                if o % 8 == 0 { (0x8000_0000u32).wrapping_add(n << 12) | 1 } else { 0 }
            }
            _ => self.v(o),
        }
    }
}

impl MmioW for Sim {
    fn wr(&mut self, o: usize, v: u32) {
        self.t += 1;
        self.writes.push((o, v));
        let running = self.pipe_running();
        match o {
            AUX_CTL if v & SEND_BUSY != 0 => { self.aux(v); return; }
            AUX_CTL => { self.regs.insert(o, self.v(o) & !(v & (DONE | TIME_OUT_ERROR | crate::aux::RECEIVE_ERROR))); return; }
            PP_CONTROL => {
                if v >> 16 != 0xABCD { self.violate(format!("PP_CONTROL sem a chave: {:08x}", v)); return; }
                let old = self.v(o);
                let new = v & 0xFFFF;
                if new & PANEL_POWER_ON != 0 && old & PANEL_POWER_ON == 0 {
                    let start = self.t.max(self.cycle_until);
                    self.power = Power::Up(start + self.up_us);
                }
                if new & PANEL_POWER_ON == 0 && old & PANEL_POWER_ON != 0 {
                    if self.v(DDI_BUF_CTL_A) & DDI_BUF_CTL_ENABLE != 0 { self.violate("painel desligado com o DDI ligado".into()); }
                    self.power = Power::Down(self.t + self.down_us);
                    self.trained = false;
                    // sem energia o painel perde o estado volatil do DPCD (luz por AUX, treinamento)
                    for a in 0x720..=0x723u32 { self.dpcd.insert(a, 0); }
                }
                if new & EDP_FORCE_VDD != 0 && old & EDP_FORCE_VDD == 0 { self.vdd_at = Some(self.t.max(self.cycle_until)); }
                if new & EDP_FORCE_VDD == 0 { self.vdd_at = None; }
                if new & EDP_BLC_ENABLE != 0 && old & EDP_BLC_ENABLE == 0 && !running { self.violate("luz ligada com o pipe parado".into()); }
                self.regs.insert(o, new);
                return;
            }
            TRANSCONF_EDP => {
                if v & TRANSCONF_ENABLE != 0 && !running {
                    if self.v(TRANS_EDP_DDI_FUNC_CTL) & DDI_FUNC_ENABLE == 0 { self.violate("pipe ligado antes do TRANS_DDI_FUNC_CTL".into()); }
                    let tp = (self.v(DP_TP_CTL_A) >> 8) & 7;
                    if !self.trained || tp != 3 { self.violate("pipe ligado sem enlace treinado em padrao normal".into()); }
                    self.pipe_on_at = self.t;
                }
                if v & TRANSCONF_ENABLE == 0 && running {
                    if self.v(PLANE_CTL_1A) & PLANE_CTL_ENABLE != 0 { self.violate("pipe desligado com o plano ligado".into()); }
                    self.frame_base += ((self.t - self.pipe_on_at) / 16_667) as u32;
                }
                let st = if v & TRANSCONF_ENABLE != 0 { TRANSCONF_STATE } else { 0 };
                self.regs.insert(o, (v & !TRANSCONF_STATE) | st);
                return;
            }
            TRANS_EDP_DDI_FUNC_CTL if v & DDI_FUNC_ENABLE == 0 && running => self.violate("TRANS_DDI_FUNC_CTL desligado com o pipe rodando".into()),
            DDI_BUF_CTL_A => {
                if v & DDI_BUF_CTL_ENABLE == 0 && running { self.violate("DDI desligado com o pipe rodando".into()); }
                if v & DDI_BUF_CTL_ENABLE == 0 { self.trained = false; }
            }
            CDCLK_CTL => {
                if running { self.violate("CDCLK trocado com o pipe rodando".into()); }
                if !self.pcode_prepared { self.violate("CDCLK trocado sem avisar o PCU".into()); }
                self.pcode_prepared = false;
            }
            DPLL_CTRL1 => {
                if (v ^ self.v(o)) & DPLL0_CTRL1_MASK != 0 && self.v(DDI_BUF_CTL_A) & DDI_BUF_CTL_ENABLE != 0 { self.violate("taxa do DPLL0 trocada com o DDI ligado".into()); }
            }
            PCODE_MAILBOX if v & PCODE_READY != 0 => {
                let data = self.v(PCODE_DATA);
                if v & 0xFF == SKL_PCODE_CDCLK_CONTROL {
                    if data == SKL_CDCLK_PREPARE_FOR_CHANGE { self.pcode_prepared = true; self.regs.insert(PCODE_DATA, SKL_CDCLK_READY_FOR_CHANGE); }
                    else { self.voltage = Some(data); self.regs.insert(PCODE_DATA, 0); }
                }
                self.regs.insert(o, v & !PCODE_READY);
                return;
            }
            _ => {}
        }
        self.regs.insert(o, v);
    }
}

impl Hw for Sim {
    fn now_us(&mut self) -> u64 { self.t }
    fn sleep_us(&mut self, us: u32) { self.t += us as u64; }
}

use std::format;
