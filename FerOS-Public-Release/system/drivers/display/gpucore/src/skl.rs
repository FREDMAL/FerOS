//! C3.173 — motor de exibicao Gen9 (Skylake/Kaby Lake; a HD 615 do Surface Go e Kaby Lake-Y): mapa de registradores e
//! operacoes de baixo nivel usadas pelo modeset — energia, CDCLK (via PCU), DPLL0, roteamento de clock do DDI A, buffer do
//! DDI, gerador de padroes do DP, transcoder EDP, pipe A, plano 1, escalador do pipe, sequenciador do painel e luz de fundo.
//!
//! Enderecos e campos seguem o `i915_reg.h` do Linux para Gen9. O que e conhecimento do i915 e nao foi confirmado no
//! Surface Go esta marcado como "(i915)"; o modeset le e preserva o que o firmware programou sempre que possivel.
use crate::aux::{Aux, AuxError};
use crate::hw::{rmw, wait_for, Hw};
use crate::link::DpPhy;
use crate::timing::{Timing, TransRegs};
use alloc::format;
use alloc::string::String;

// ───── energia ─────
pub const PWR_WELL_CTL1: usize = 0x4_5400; // BIOS
pub const PWR_WELL_CTL2: usize = 0x4_5404; // driver
pub const PW_MISC_IO_STATE: u32 = 1 << 0;
pub const PW_DDI_A_E_STATE: u32 = 1 << 2;
pub const PW_DDI_A_E_REQ: u32 = 1 << 3;
pub const PW_1_STATE: u32 = 1 << 28;
pub const PW_2_STATE: u32 = 1 << 30;
pub const DC_STATE_EN: usize = 0x4_5504;
pub const DC_STATE_DC5_DC6_MASK: u32 = 0x3;

// ───── clocks ─────
pub const CDCLK_CTL: usize = 0x4_6000;
pub const CDCLK_FREQ_SEL_MASK: u32 = 3 << 26;
pub const CDCLK_DECIMAL_MASK: u32 = 0x7FF;
pub const LCPLL1_CTL: usize = 0x4_6010;
pub const LCPLL_PLL_ENABLE: u32 = 1 << 31;
pub const LCPLL_PLL_LOCK: u32 = 1 << 30;
pub const DPLL_CTRL1: usize = 0x6_C058;
pub const DPLL_CTRL2: usize = 0x6_C05C;
pub const DPLL_STATUS: usize = 0x6_C060;
/// Campo do DPLL0 em DPLL_CTRL1 (bits 5:0): override(0), taxa(3:1), SSC(4), HDMI(5).
pub const DPLL0_CTRL1_MASK: u32 = 0x3F;
pub const DPLL0_OVERRIDE: u32 = 1 << 0;
/// DPLL_CTRL2, porta A: clock desligado (15), selecao do DPLL (2:1), override da selecao (0).
pub const DDI_A_CLK_OFF: u32 = 1 << 15;
pub const DDI_A_CLK_SEL_MASK: u32 = 3 << 1;
pub const DDI_A_SEL_OVERRIDE: u32 = 1 << 0;

// ───── PCU (mailbox do pcode), usado para trocar o CDCLK ─────
pub const PCODE_MAILBOX: usize = 0x13_8124;
pub const PCODE_DATA: usize = 0x13_8128;
pub const PCODE_DATA1: usize = 0x13_812C;
pub const PCODE_READY: u32 = 1 << 31;
pub const SKL_PCODE_CDCLK_CONTROL: u32 = 0x7;
pub const SKL_CDCLK_PREPARE_FOR_CHANGE: u32 = 0x3;
pub const SKL_CDCLK_READY_FOR_CHANGE: u32 = 0x1;

// ───── DDI A / DP ─────
pub const DDI_BUF_CTL_A: usize = 0x6_4000;
pub const DDI_BUF_CTL_ENABLE: u32 = 1 << 31;
pub const DDI_BUF_TRANS_SEL_MASK: u32 = 0xF << 24;
pub const DDI_BUF_IS_IDLE: u32 = 1 << 7;
pub const DDI_A_4_LANES: u32 = 1 << 4;
pub const DDI_PORT_WIDTH_MASK: u32 = 7 << 1;
pub const DDI_BUF_TRANS_A: usize = 0x6_4E00;
pub const DP_TP_CTL_A: usize = 0x6_4040;
pub const DP_TP_STATUS_A: usize = 0x6_4044;
pub const DP_TP_CTL_ENABLE: u32 = 1 << 31;
pub const DP_TP_CTL_ENHANCED_FRAME: u32 = 1 << 18;
pub const DP_TP_CTL_TRAIN_MASK: u32 = 7 << 8;
pub const DP_TP_CTL_PAT1: u32 = 0 << 8;
pub const DP_TP_CTL_PAT2: u32 = 1 << 8;
pub const DP_TP_CTL_IDLE: u32 = 2 << 8;
pub const DP_TP_CTL_NORMAL: u32 = 3 << 8;
pub const DP_TP_CTL_PAT3: u32 = 4 << 8;
pub const DP_TP_CTL_SCRAMBLE_DISABLE: u32 = 1 << 7;

// ───── transcoder EDP e pipe A ─────
pub const TRANS_EDP: usize = 0x6_F000; // HTOTAL..VSYNC
pub const TRANS_EDP_DATA_M1: usize = 0x6_F030;
pub const TRANS_EDP_DATA_N1: usize = 0x6_F034;
pub const TRANS_EDP_LINK_M1: usize = 0x6_F040;
pub const TRANS_EDP_LINK_N1: usize = 0x6_F044;
pub const TRANS_EDP_DDI_FUNC_CTL: usize = 0x6_F400;
pub const TRANS_EDP_MSA_MISC: usize = 0x6_F410;
pub const TRANSCONF_EDP: usize = 0x7_F008;
pub const TRANSCONF_ENABLE: u32 = 1 << 31;
pub const TRANSCONF_STATE: u32 = 1 << 30;
pub const DDI_FUNC_ENABLE: u32 = 1 << 31;
pub const DDI_FUNC_PORT_MASK: u32 = 7 << 28;
pub const DDI_FUNC_MODE_MASK: u32 = 7 << 24;
pub const DDI_FUNC_MODE_DP_SST: u32 = 2 << 24;
pub const DDI_FUNC_BPC_MASK: u32 = 7 << 20;
pub const DDI_FUNC_PVSYNC: u32 = 1 << 17;
pub const DDI_FUNC_PHSYNC: u32 = 1 << 16;
pub const DDI_FUNC_EDP_INPUT_MASK: u32 = 7 << 12;
pub const DDI_FUNC_WIDTH_MASK: u32 = 7 << 1;
pub const MSA_SYNC_CLK: u32 = 1 << 0;
pub const PIPESRC_A: usize = 0x6_001C;
pub const PIPEDSL_A: usize = 0x7_0000;
pub const PIPEMISC_A: usize = 0x7_0030;
pub const PIPE_FRMCOUNT_A: usize = 0x7_0040;

// ───── plano 1 do pipe A, cursor, DDB e watermarks ─────
pub const PLANE_CTL_1A: usize = 0x7_0180;
pub const PLANE_STRIDE_1A: usize = 0x7_0188;
pub const PLANE_POS_1A: usize = 0x7_018C;
pub const PLANE_SIZE_1A: usize = 0x7_0190;
pub const PLANE_SURF_1A: usize = 0x7_019C;
pub const PLANE_OFFSET_1A: usize = 0x7_01A4;
pub const PLANE_WM_1A_0: usize = 0x7_0240; // niveis 0..7, passo 4
pub const PLANE_WM_TRANS_1A: usize = 0x7_0268;
pub const PLANE_BUF_CFG_1A: usize = 0x7_027C;
pub const CUR_CTL_A: usize = 0x7_0080;
pub const CUR_WM_A_0: usize = 0x7_0140;
pub const CUR_BUF_CFG_A: usize = 0x7_017C;
pub const PLANE_CTL_ENABLE: u32 = 1 << 31;
pub const PLANE_CTL_FORMAT_MASK: u32 = 0xF << 24;
pub const PLANE_CTL_FORMAT_XRGB8888: u32 = 4 << 24;
pub const PLANE_CTL_TILED_MASK: u32 = 7 << 10;
pub const PLANE_CTL_ROTATE_MASK: u32 = 3;
pub const PLANE_WM_EN: u32 = 1 << 31;
/// Tamanho da DDB no Gen9 nao-LP (blocos de 512 B) e a fatia fixa do cursor com um pipe so (i915).
pub const DDB_BLOCKS: u32 = 896;
pub const CURSOR_DDB_SINGLE_PIPE: u32 = 32;

// ───── escalador 1 do pipe A ─────
pub const PS_CTRL_1A: usize = 0x6_8180;
pub const PS_WIN_POS_1A: usize = 0x6_8170;
pub const PS_WIN_SZ_1A: usize = 0x6_8174;
pub const PS_SCALER_EN: u32 = 1 << 31;

// ───── PSR / FBC (precisam estar desligados) ─────
pub const PSR_CTL: usize = 0x6_4800;
pub const PSR2_CTL: usize = 0x6_0900;
pub const FBC_CTL: usize = 0x4_3208;

// ───── sequenciador do painel (PCH) e luz de fundo ─────
pub const PP_STATUS: usize = 0xC_7200;
pub const PP_CONTROL: usize = 0xC_7204;
pub const PP_ON_DELAYS: usize = 0xC_7208;
pub const PP_OFF_DELAYS: usize = 0xC_720C;
pub const PP_DIVISOR: usize = 0xC_7210;
pub const PP_ON: u32 = 1 << 31;
pub const PP_SEQUENCE_MASK: u32 = 3 << 28;
pub const PP_CYCLE_DELAY_ACTIVE: u32 = 1 << 27;
pub const PP_SEQUENCE_STATE_MASK: u32 = 0xF;
pub const PP_SEQUENCE_STATE_ON_IDLE: u32 = 0x8;
pub const PANEL_UNLOCK_REGS: u32 = 0xABCD << 16;
pub const PANEL_POWER_ON: u32 = 1 << 0;
pub const PANEL_POWER_RESET: u32 = 1 << 1;
pub const EDP_BLC_ENABLE: u32 = 1 << 2;
pub const EDP_FORCE_VDD: u32 = 1 << 3;
pub const BLC_PWM_PCH_CTL1: usize = 0xC_8250;
pub const BLC_PWM_PCH_CTL2: usize = 0xC_8254;
pub const BLM_PCH_PWM_ENABLE: u32 = 1 << 31;

pub const GTT_OFFSET: usize = crate::GTT_OFFSET;

// ───────────────────────────── energia ─────────────────────────────

/// Estado dos poços de energia que o eDP precisa (PW1 com o pipe A/transcoder EDP, MISC IO e o IO do DDI A).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Power { pub pw1: bool, pub pw2: bool, pub misc_io: bool, pub ddi_a_io: bool, pub ctl1: u32, pub ctl2: u32, pub dc_state: u32 }

pub fn read_power<H: Hw + ?Sized>(h: &mut H) -> Power {
    let (c1, c2, dc) = (h.rd(PWR_WELL_CTL1), h.rd(PWR_WELL_CTL2), h.rd(DC_STATE_EN));
    let st = |bit: u32| (c1 != 0xFFFF_FFFF && c1 & bit != 0) || (c2 != 0xFFFF_FFFF && c2 & bit != 0);
    Power { pw1: st(PW_1_STATE), pw2: st(PW_2_STATE), misc_io: st(PW_MISC_IO_STATE), ddi_a_io: st(PW_DDI_A_E_STATE), ctl1: c1, ctl2: c2, dc_state: dc }
}

/// Garante o IO do DDI A (pede no registrador do driver se o firmware nao deixou ligado) e DC5/DC6 desligados.
/// PW1 nao e ligado aqui: exige a inicializacao completa do nucleo de exibicao (o firmware sempre o deixa ligado).
pub fn ensure_power<H: Hw + ?Sized>(h: &mut H, log: &mut alloc::vec::Vec<String>) -> Result<Power, String> {
    let p = read_power(h);
    if !p.pw1 { return Err("poco de energia PW1 desligado: o nucleo de exibicao nao foi inicializado pelo firmware".into()); }
    if !p.ddi_a_io {
        rmw(h, PWR_WELL_CTL2, 0, PW_DDI_A_E_REQ);
        if wait_for(h, PWR_WELL_CTL2, PW_DDI_A_E_STATE, PW_DDI_A_E_STATE, 2000).is_err() { return Err("IO do DDI A nao ligou".into()); }
        log.push("energia: IO do DDI A/E pedido e ligado".into());
    }
    if p.dc_state != 0xFFFF_FFFF && p.dc_state & DC_STATE_DC5_DC6_MASK != 0 {
        rmw(h, DC_STATE_EN, DC_STATE_DC5_DC6_MASK, 0);
        log.push(format!("energia: DC5/DC6 desligados (DC_STATE_EN era {:08x})", p.dc_state));
    }
    Ok(read_power(h))
}

// ───────────────────────────── CDCLK e DPLL0 ─────────────────────────────

/// Clock de simbolo (kHz) do DPLL0 a partir de DPLL_CTRL1 (campo do DPLL0: bits 3:1).
pub fn dpll0_rate_khz(ctrl1: u32) -> Option<u32> {
    if ctrl1 == 0xFFFF_FFFF { return None; }
    [540_000, 270_000, 162_000, 324_000, 216_000, 432_000].get(((ctrl1 >> 1) & 7) as usize).copied()
}

pub fn dpll0_code(rate_khz: u32) -> Option<u32> {
    [540_000u32, 270_000, 162_000, 324_000, 216_000, 432_000].iter().position(|&r| r == rate_khz).map(|i| i as u32)
}

/// VCO do DPLL0 (kHz): 8640 MHz para as taxas 2,16/4,32 Gb/s; 8100 MHz para as demais.
pub fn dpll0_vco_khz(ctrl1: u32) -> u32 { if matches!((ctrl1 >> 1) & 7, 4 | 5) { 8_640_000 } else { 8_100_000 } }

/// Taxas que o DDI A alcanca sem trocar o VCO do DPLL0 (trocar o VCO exige desligar o CDCLK inteiro: nao fazemos).
pub fn source_rates(vco_khz: u32) -> &'static [u32] { if vco_khz == 8_640_000 { &[216_000, 432_000] } else { &[162_000, 270_000, 540_000] } }

/// CDCLK atual (kHz) pela selecao de frequencia + VCO.
pub fn cdclk_khz(ctl: u32, vco_khz: u32) -> u32 {
    if ctl == 0xFFFF_FFFF { return 0; }
    let sel = ((ctl & CDCLK_FREQ_SEL_MASK) >> 26) as usize;
    if vco_khz == 8_640_000 { [432_000, 540_000, 308_571, 617_143][sel] } else { [450_000, 540_000, 337_500, 675_000][sel] }
}

/// Menor CDCLK que atende o pixel clock (Gen9: CDCLK >= pixel rate com um pipe; o escalador so amplia).
pub fn cdclk_for(pixel_khz: u32, vco_khz: u32) -> Option<u32> {
    let opts: &[u32] = if vco_khz == 8_640_000 { &[308_571, 432_000, 540_000, 617_143] } else { &[337_500, 450_000, 540_000, 675_000] };
    opts.iter().copied().find(|&c| c >= pixel_khz)
}

fn cdclk_ctl_value(khz: u32, vco_khz: u32) -> Option<u32> {
    let sel = if vco_khz == 8_640_000 {
        match khz { 432_000 => 0, 540_000 => 1, 308_571 => 2, 617_143 => 3, _ => return None }
    } else {
        match khz { 450_000 => 0, 540_000 => 1, 337_500 => 2, 675_000 => 3, _ => return None }
    };
    let decimal = (khz - 1000 + 250) / 500; // DIV_ROUND_CLOSEST(cdclk - 1000, 500) (i915)
    Some((sel << 26) | (decimal & CDCLK_DECIMAL_MASK))
}

fn voltage_level(khz: u32) -> u32 { if khz > 540_000 { 3 } else if khz > 450_000 { 2 } else if khz > 337_500 { 1 } else { 0 } }

/// Uma escrita no mailbox do pcode; devolve DATA depois da resposta.
pub fn pcode_rw<H: Hw + ?Sized>(h: &mut H, mbox: u32, val: u32) -> Result<u32, String> {
    if wait_for(h, PCODE_MAILBOX, PCODE_READY, 0, 2000).is_err() { return Err("pcode ocupado".into()); }
    h.wr(PCODE_DATA, val);
    h.wr(PCODE_DATA1, 0);
    h.wr(PCODE_MAILBOX, PCODE_READY | mbox);
    if wait_for(h, PCODE_MAILBOX, PCODE_READY, 0, 10_000).is_err() { return Err("pcode nao respondeu".into()); }
    Ok(h.rd(PCODE_DATA))
}

/// Troca o CDCLK (mesmo VCO) pelo protocolo do SKL: avisa o PCU, escreve CDCLK_CTL, informa o nivel de tensao.
/// So pode ser chamado com o pipe desligado.
pub fn set_cdclk<H: Hw + ?Sized>(h: &mut H, khz: u32, vco_khz: u32, log: &mut alloc::vec::Vec<String>) -> Result<(), String> {
    let ctl = cdclk_ctl_value(khz, vco_khz).ok_or_else(|| format!("CDCLK {} kHz nao existe com VCO {} kHz", khz, vco_khz))?;
    let t0 = h.now_us();
    loop {
        let r = pcode_rw(h, SKL_PCODE_CDCLK_CONTROL, SKL_CDCLK_PREPARE_FOR_CHANGE)?;
        if r & SKL_CDCLK_READY_FOR_CHANGE == SKL_CDCLK_READY_FOR_CHANGE { break; }
        if h.now_us().saturating_sub(t0) > 3000 { return Err("PCU nao autorizou a troca do CDCLK".into()); }
        h.sleep_us(100);
    }
    let old = h.rd(CDCLK_CTL);
    h.wr(CDCLK_CTL, (old & !(CDCLK_FREQ_SEL_MASK | CDCLK_DECIMAL_MASK)) | ctl);
    let _ = h.rd(CDCLK_CTL);
    pcode_rw(h, SKL_PCODE_CDCLK_CONTROL, voltage_level(khz))?;
    log.push(format!("CDCLK: {:08x} -> {:08x} ({} kHz, nivel de tensao {})", old, h.rd(CDCLK_CTL), khz, voltage_level(khz)));
    Ok(())
}

/// Programa a taxa do DPLL0 (o DPLL0 fica sempre ligado: alimenta o CDCLK) e roteia o clock do DDI A para ele.
pub fn set_dpll0_and_route<H: Hw + ?Sized>(h: &mut H, rate_khz: u32, log: &mut alloc::vec::Vec<String>) -> Result<(), String> {
    let code = dpll0_code(rate_khz).ok_or_else(|| format!("taxa {} kHz sem codigo do DPLL0", rate_khz))?;
    let lc = h.rd(LCPLL1_CTL);
    if lc & (LCPLL_PLL_ENABLE | LCPLL_PLL_LOCK) != (LCPLL_PLL_ENABLE | LCPLL_PLL_LOCK) { return Err(format!("DPLL0 (LCPLL1) desligado ou destravado: {:08x}", lc)); }
    let old = h.rd(DPLL_CTRL1);
    if dpll0_vco_khz(old) != dpll0_vco_khz(code << 1) { return Err("a taxa pedida exige outro VCO do DPLL0 (nao suportado com o CDCLK ligado)".into()); }
    let new = (old & !DPLL0_CTRL1_MASK) | DPLL0_OVERRIDE | (code << 1);
    if new != old { h.wr(DPLL_CTRL1, new); let _ = h.rd(DPLL_CTRL1); }
    if wait_for(h, DPLL_STATUS, 1, 1, 5000).is_err() { return Err("DPLL0 nao travou apos a troca de taxa".into()); }
    let c2 = h.rd(DPLL_CTRL2);
    h.wr(DPLL_CTRL2, (c2 & !(DDI_A_CLK_SEL_MASK | DDI_A_CLK_OFF)) | DDI_A_SEL_OVERRIDE); // seleciona DPLL0 (0) e liga o clock
    log.push(format!("DPLL0: DPLL_CTRL1 {:08x} -> {:08x} ({} Mb/s/pista); DPLL_CTRL2 {:08x} -> {:08x}", old, new, rate_khz / 100, c2, h.rd(DPLL_CTRL2)));
    Ok(())
}

pub fn ddi_a_clock_off<H: Hw + ?Sized>(h: &mut H) { rmw(h, DPLL_CTRL2, 0, DDI_A_CLK_OFF); }

// ───────────────────────────── buffer do DDI e padroes ─────────────────────────────

/// Indice da entrada da tabela DDI_BUF_TRANS para (swing, pre-enfase) — `intel_ddi_dp_level` (i915).
pub fn trans_index(vs: u8, pe: u8) -> u32 {
    match (vs, pe) { (0, p) => p.min(3) as u32, (1, p) => 4 + p.min(2) as u32, (2, p) => 7 + p.min(1) as u32, _ => 9 }
}

/// Tabela de reserva para eDP de baixo swing do SKL/KBL-Y (i915 `skl_y_trans_edp`). So e escrita se o firmware deixou a
/// tabela vazia; normalmente a do firmware (feita a partir do VBT da placa) e preservada.
pub const FALLBACK_EDP_TRANS: [(u32, u32); 10] = [
    (0x0000_0018, 0x0000_00A8), (0x0000_4013, 0x0000_00AB), (0x0000_7011, 0x0000_00A4), (0x0000_9010, 0x0000_00DF),
    (0x0000_0018, 0x0000_00AA), (0x0000_6013, 0x0000_00A4), (0x0000_7011, 0x0000_009D), (0x0000_0018, 0x0000_00A0),
    (0x0000_6012, 0x0000_00DF), (0x0000_0018, 0x0000_008A),
];

pub fn read_trans_table<H: Hw + ?Sized>(h: &mut H) -> [(u32, u32); 10] {
    let mut t = [(0, 0); 10];
    for (i, e) in t.iter_mut().enumerate() { *e = (h.rd(DDI_BUF_TRANS_A + 8 * i), h.rd(DDI_BUF_TRANS_A + 8 * i + 4)); }
    t
}

/// Garante uma tabela de swing valida; devolve se a do firmware foi mantida.
pub fn ensure_trans_table<H: Hw + ?Sized>(h: &mut H, log: &mut alloc::vec::Vec<String>) -> bool {
    let t = read_trans_table(h);
    if t.iter().any(|e| e.0 != 0 && e.0 != 0xFFFF_FFFF) { return true; }
    for (i, (lo, hi)) in FALLBACK_EDP_TRANS.iter().enumerate() { h.wr(DDI_BUF_TRANS_A + 8 * i, *lo); h.wr(DDI_BUF_TRANS_A + 8 * i + 4, *hi); }
    log.push("DDI_BUF_TRANS vazia: escrita a tabela eDP de reserva do i915 (SKL/KBL-Y)".into());
    false
}

pub fn tp_bits(tp: u8) -> u32 {
    match tp { 1 => DP_TP_CTL_PAT1 | DP_TP_CTL_SCRAMBLE_DISABLE, 2 => DP_TP_CTL_PAT2 | DP_TP_CTL_SCRAMBLE_DISABLE, 3 => DP_TP_CTL_PAT3 | DP_TP_CTL_SCRAMBLE_DISABLE, _ => DP_TP_CTL_NORMAL }
}

/// Liga o gerador de padroes (TPS1) e o buffer do DDI A com `lanes` pistas; espera os 600 us do i915.
pub fn ddi_enable<H: Hw + ?Sized>(h: &mut H, lanes: u8, enhanced: bool, keep_4_lanes: u32) {
    h.wr(DP_TP_CTL_A, DP_TP_CTL_ENABLE | tp_bits(1) | if enhanced { DP_TP_CTL_ENHANCED_FRAME } else { 0 });
    let _ = h.rd(DP_TP_CTL_A);
    h.wr(DDI_BUF_CTL_A, DDI_BUF_CTL_ENABLE | (trans_index(0, 0) << 24) | keep_4_lanes | (((lanes as u32) - 1) << 1));
    let _ = h.rd(DDI_BUF_CTL_A);
    h.sleep_us(600);
}

/// Desliga o buffer do DDI A e o gerador de padroes; espera o buffer ficar ocioso.
pub fn ddi_disable<H: Hw + ?Sized>(h: &mut H) -> bool {
    let v = h.rd(DDI_BUF_CTL_A);
    let was_on = v & DDI_BUF_CTL_ENABLE != 0;
    if was_on { h.wr(DDI_BUF_CTL_A, v & !DDI_BUF_CTL_ENABLE); }
    let tp = h.rd(DP_TP_CTL_A);
    h.wr(DP_TP_CTL_A, (tp & !(DP_TP_CTL_ENABLE | DP_TP_CTL_TRAIN_MASK)) | DP_TP_CTL_PAT1);
    !was_on || wait_for(h, DDI_BUF_CTL_A, DDI_BUF_IS_IDLE, DDI_BUF_IS_IDLE, 2000).is_ok()
}

/// A fonte (DDI A) + AUX, para o treinamento do enlace.
pub struct SklPhy<'a, H: Hw + ?Sized> {
    pub h: &'a mut H,
    pub aux: &'a mut Aux,
}

impl<H: Hw + ?Sized> DpPhy for SklPhy<'_, H> {
    fn set_source_pattern(&mut self, tp: u8) {
        let v = self.h.rd(DP_TP_CTL_A);
        let new = (v & !(DP_TP_CTL_TRAIN_MASK | DP_TP_CTL_SCRAMBLE_DISABLE)) | tp_bits(tp);
        if tp == 0 {
            // porta A: sem espera do "idle done" (o i915 so espera nas outras portas); vai direto ao normal
            self.h.wr(DP_TP_CTL_A, (v & !(DP_TP_CTL_TRAIN_MASK | DP_TP_CTL_SCRAMBLE_DISABLE)) | DP_TP_CTL_IDLE);
        }
        self.h.wr(DP_TP_CTL_A, new);
        let _ = self.h.rd(DP_TP_CTL_A);
    }
    fn set_source_levels(&mut self, vs: u8, pe: u8) {
        let v = self.h.rd(DDI_BUF_CTL_A);
        self.h.wr(DDI_BUF_CTL_A, (v & !DDI_BUF_TRANS_SEL_MASK) | (trans_index(vs, pe) << 24));
        let _ = self.h.rd(DDI_BUF_CTL_A);
    }
    fn dpcd_read(&mut self, addr: u32, buf: &mut [u8]) -> Result<(), AuxError> { self.aux.native_read(self.h, addr, buf) }
    fn dpcd_write(&mut self, addr: u32, data: &[u8]) -> Result<(), AuxError> { self.aux.native_write(self.h, addr, data) }
    fn delay_us(&mut self, us: u32) { self.h.sleep_us(us); }
}

// ───────────────────────────── transcoder / pipe ─────────────────────────────

pub fn read_trans_timing<H: Hw + ?Sized>(h: &mut H) -> TransRegs {
    let mut r = [0u32; 6];
    for (i, v) in r.iter_mut().enumerate() { *v = h.rd(TRANS_EDP + 4 * i); }
    r
}

pub fn write_trans_timing<H: Hw + ?Sized>(h: &mut H, t: &Timing) {
    for (i, v) in t.trans_regs().iter().enumerate() { h.wr(TRANS_EDP + 4 * i, *v); }
}

pub fn bpc_field(bpc: u8) -> u32 { match bpc { 10 => 1 << 20, 6 => 2 << 20, 12 => 3 << 20, _ => 0 } }
pub fn bpc_of_field(func: u32) -> u8 { [8, 10, 6, 12, 8, 8, 8, 8][((func >> 20) & 7) as usize] }

/// TRANS_DDI_FUNC_CTL do eDP: porta A, DP SST, bpc, polaridades, pistas; preserva a selecao de entrada do eDP do firmware.
pub fn ddi_func_value(t: &Timing, bpc: u8, lanes: u8, keep_input: u32) -> u32 {
    DDI_FUNC_ENABLE | DDI_FUNC_MODE_DP_SST | bpc_field(bpc)
        | if t.vsync_pos { DDI_FUNC_PVSYNC } else { 0 } | if t.hsync_pos { DDI_FUNC_PHSYNC } else { 0 }
        | (keep_input & DDI_FUNC_EDP_INPUT_MASK) | (((lanes as u32) - 1) << 1)
}

/// TRANS_MSA_MISC: clock sincrono + profundidade de cor no MSA (6 bpc = 0, 8 = 1, 10 = 2, 12 = 3 nos bits 7:5).
pub fn msa_misc(bpc: u8) -> u32 { MSA_SYNC_CLK | (match bpc { 6 => 0, 10 => 2, 12 => 3, _ => 1 } << 5) }

/// PIPEMISC: profundidade do dither (bits 7:5) e dither ligado (bit 4) quando o painel tem menos de 8 bpc.
pub fn pipemisc_value(old: u32, bpc: u8) -> u32 {
    let base = old & !((7 << 5) | (1 << 4));
    match bpc { 6 => base | (2 << 5) | (1 << 4), 10 => base | (1 << 5), 12 => base | (3 << 5), _ => base }
}

/// Espera um quadro novo no contador do pipe A (vblank). `false` se o contador nao anda.
pub fn wait_vblank<H: Hw + ?Sized>(h: &mut H, timeout_us: u32) -> bool {
    let a = h.rd(PIPE_FRMCOUNT_A);
    if a == 0xFFFF_FFFF { return false; }
    let t0 = h.now_us();
    loop {
        if h.rd(PIPE_FRMCOUNT_A) != a { return true; }
        if h.now_us().saturating_sub(t0) >= timeout_us as u64 { return false; }
        h.sleep_us(500);
    }
}

// ───────────────────────────── sequenciador do painel e luz de fundo ─────────────────────────────

/// Atrasos do sequenciador (us). Campos zerados no hardware usam os maximos da especificacao eDP (como o i915).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PpsDelays { pub power_up: u32, pub backlight_on: u32, pub backlight_off: u32, pub power_down: u32, pub power_cycle: u32 }

impl PpsDelays {
    pub fn from_regs(on: u32, off: u32, div: u32) -> PpsDelays {
        let f = |v: u32, dflt: u32| if v == 0 || v == 0x1FFF { dflt } else { v * 100 };
        let bad = |v: u32| v == 0xFFFF_FFFF;
        let (on, off, div) = (if bad(on) { 0 } else { on }, if bad(off) { 0 } else { off }, if bad(div) { 0 } else { div });
        PpsDelays {
            power_up: f((on >> 16) & 0x1FFF, 210_000),
            backlight_on: f(on & 0x1FFF, 50_000),
            backlight_off: f(off & 0x1FFF, 50_000),
            power_down: f((off >> 16) & 0x1FFF, 500_000),
            power_cycle: if div & 0x1F > 1 { ((div & 0x1F) - 1) * 100_000 } else { 610_000 },
        }
    }
    pub fn read<H: Hw + ?Sized>(h: &mut H) -> PpsDelays { PpsDelays::from_regs(h.rd(PP_ON_DELAYS), h.rd(PP_OFF_DELAYS), h.rd(PP_DIVISOR)) }
}

fn pp_write<H: Hw + ?Sized>(h: &mut H, v: u32) { h.wr(PP_CONTROL, (v & 0xFFFF) | PANEL_UNLOCK_REGS); let _ = h.rd(PP_CONTROL); }

pub fn panel_is_on<H: Hw + ?Sized>(h: &mut H) -> bool { let s = h.rd(PP_STATUS); s != 0xFFFF_FFFF && s & PP_ON != 0 }

/// Liga a energia do painel (T1+T3 contados pelo sequenciador do PCH) e espera "ligado e ocioso".
pub fn panel_on<H: Hw + ?Sized>(h: &mut H, d: &PpsDelays) -> Result<(), String> {
    if panel_is_on(h) && h.rd(PP_STATUS) & PP_SEQUENCE_MASK == 0 { return Ok(()); }
    // ciclo de desligamento anterior ainda correndo (T12)?
    let _ = wait_for(h, PP_STATUS, PP_ON | PP_SEQUENCE_MASK | PP_CYCLE_DELAY_ACTIVE, 0, d.power_cycle + 100_000);
    let pp = h.rd(PP_CONTROL);
    pp_write(h, pp | PANEL_POWER_ON | PANEL_POWER_RESET);
    match wait_for(h, PP_STATUS, PP_ON | PP_SEQUENCE_MASK | PP_SEQUENCE_STATE_MASK, PP_ON | PP_SEQUENCE_STATE_ON_IDLE, d.power_up + 5_000_000) {
        Ok(_) => Ok(()),
        Err(s) => Err(format!("painel nao ligou (PP_STATUS {:08x})", s)),
    }
}

/// Desliga a energia do painel (e VDD e BLC junto, como o i915) e espera "desligado".
pub fn panel_off<H: Hw + ?Sized>(h: &mut H, d: &PpsDelays) -> Result<(), String> {
    let pp = h.rd(PP_CONTROL);
    pp_write(h, pp & !(PANEL_POWER_ON | PANEL_POWER_RESET | EDP_FORCE_VDD | EDP_BLC_ENABLE));
    match wait_for(h, PP_STATUS, PP_ON | PP_SEQUENCE_MASK, 0, d.power_down + 5_000_000) {
        Ok(_) => Ok(()),
        Err(s) => Err(format!("painel nao desligou (PP_STATUS {:08x})", s)),
    }
}

/// Forca o VDD do painel (para o AUX responder com o painel desligado). Devolve se precisou ligar.
pub fn vdd_on<H: Hw + ?Sized>(h: &mut H, d: &PpsDelays) -> bool {
    let pp = h.rd(PP_CONTROL);
    if pp & EDP_FORCE_VDD != 0 || panel_is_on(h) { return false; }
    let _ = wait_for(h, PP_STATUS, PP_CYCLE_DELAY_ACTIVE, 0, d.power_cycle + 100_000);
    pp_write(h, pp | EDP_FORCE_VDD);
    h.sleep_us(d.power_up);
    true
}

pub fn vdd_off<H: Hw + ?Sized>(h: &mut H) { let pp = h.rd(PP_CONTROL); if pp & EDP_FORCE_VDD != 0 { pp_write(h, pp & !EDP_FORCE_VDD); } }

/// Estado da luz de fundo para desligar e religar igual.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BacklightRegs { pub ctl1: u32, pub ctl2: u32, pub blc_enable: bool }

pub fn read_backlight<H: Hw + ?Sized>(h: &mut H) -> BacklightRegs {
    BacklightRegs { ctl1: h.rd(BLC_PWM_PCH_CTL1), ctl2: h.rd(BLC_PWM_PCH_CTL2), blc_enable: h.rd(PP_CONTROL) & EDP_BLC_ENABLE != 0 }
}

/// Desliga a luz (BKLT_EN e PWM) e espera T9.
pub fn backlight_off<H: Hw + ?Sized>(h: &mut H, d: &PpsDelays) {
    let pp = h.rd(PP_CONTROL);
    if pp & EDP_BLC_ENABLE != 0 { pp_write(h, pp & !EDP_BLC_ENABLE); }
    let c1 = h.rd(BLC_PWM_PCH_CTL1);
    if c1 != 0xFFFF_FFFF && c1 & BLM_PCH_PWM_ENABLE != 0 { h.wr(BLC_PWM_PCH_CTL1, c1 & !BLM_PCH_PWM_ENABLE); }
    h.sleep_us(d.backlight_off);
}

/// Religa como estava: espera T8 (video valido -> luz), ciclo de trabalho, PWM e BKLT_EN.
pub fn backlight_on<H: Hw + ?Sized>(h: &mut H, d: &PpsDelays, b: &BacklightRegs) {
    h.sleep_us(d.backlight_on);
    if b.ctl1 != 0xFFFF_FFFF && b.ctl1 & BLM_PCH_PWM_ENABLE != 0 {
        h.wr(BLC_PWM_PCH_CTL1, b.ctl1 & !BLM_PCH_PWM_ENABLE);
        h.wr(BLC_PWM_PCH_CTL2, b.ctl2);
        h.wr(BLC_PWM_PCH_CTL1, b.ctl1);
    }
    if b.blc_enable { let pp = h.rd(PP_CONTROL); pp_write(h, pp | EDP_BLC_ENABLE); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpll0_and_cdclk_tables() {
        assert_eq!(dpll0_rate_khz(1 << 1), Some(270_000));
        assert_eq!(dpll0_rate_khz(0), Some(540_000));
        assert_eq!(dpll0_code(216_000), Some(4));
        assert_eq!(dpll0_vco_khz(4 << 1), 8_640_000);
        assert_eq!(source_rates(8_100_000), &[162_000, 270_000, 540_000]);
        assert_eq!(cdclk_khz(2 << 26, 8_100_000), 337_500);
        assert_eq!(cdclk_for(145_200, 8_100_000), Some(337_500));
        assert_eq!(cdclk_for(500_000, 8_100_000), Some(540_000));
        assert_eq!(cdclk_for(700_000, 8_100_000), None);
        // decimal do i915: (337500 - 1000) / 500 = 673
        assert_eq!(cdclk_ctl_value(337_500, 8_100_000), Some((2 << 26) | 673));
        assert_eq!(cdclk_ctl_value(675_000, 8_100_000), Some((3 << 26) | 1348));
        assert_eq!(voltage_level(337_500), 0);
        assert_eq!(voltage_level(675_000), 3);
    }

    #[test]
    fn trans_index_matches_i915_level_order() {
        assert_eq!([trans_index(0, 0), trans_index(0, 3), trans_index(1, 0), trans_index(1, 2), trans_index(2, 0), trans_index(2, 1), trans_index(3, 0)], [0, 3, 4, 6, 7, 8, 9]);
    }

    #[test]
    fn pps_delays_use_spec_maximums_for_empty_fields() {
        let d = PpsDelays::from_regs(0, 0, 0);
        assert_eq!((d.power_up, d.backlight_on, d.backlight_off, d.power_down, d.power_cycle), (210_000, 50_000, 50_000, 500_000, 610_000));
        let d = PpsDelays::from_regs((2000 << 16) | 10, (500 << 16) | 20, (0x4AF6 << 8) | 6);
        assert_eq!((d.power_up, d.backlight_on, d.backlight_off, d.power_down, d.power_cycle), (200_000, 1000, 2000, 50_000, 500_000));
    }

    #[test]
    fn ddi_func_and_msa_values() {
        let t = Timing { clock_khz: 145_200, h_active: 1800, h_sync_start: 1848, h_sync_end: 1880, h_total: 1960, v_active: 1200, v_sync_start: 1203, v_sync_end: 1213, v_total: 1235, hsync_pos: true, vsync_pos: false, interlaced: false };
        let v = ddi_func_value(&t, 8, 2, 4 << 12);
        assert_eq!(v, DDI_FUNC_ENABLE | DDI_FUNC_MODE_DP_SST | DDI_FUNC_PHSYNC | (4 << 12) | (1 << 1));
        assert_eq!(bpc_of_field(ddi_func_value(&t, 6, 4, 0)), 6);
        assert_eq!(msa_misc(8), 1 | (1 << 5));
        assert_eq!(pipemisc_value(0xFF, 6) & 0xF0, (2 << 5) | (1 << 4));
    }
}
