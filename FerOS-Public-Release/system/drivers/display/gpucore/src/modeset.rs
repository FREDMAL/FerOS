//! C3.173 — modeset completo da saida eDP (DDI A -> transcoder EDP -> pipe A -> plano 1), na ordem do i915 para Gen9
//! (`hsw_crtc_disable`/`intel_ddi_post_disable` e `intel_ddi_pre_enable_dp`/`hsw_crtc_enable`/`intel_enable_ddi_dp`),
//! com sequencia de energia do painel, treinamento do enlace e volta automatica ao modo do firmware se algo falhar.
//!
//! O estado do firmware e capturado ANTES de qualquer escrita (`capture`); ele e a rede de seguranca: se a configuracao
//! nova nao treinar ou o pipe nao rodar, a mesma sequencia reprograma a configuracao do firmware (que o aparelho ja
//! provou que funciona). Se ate isso falhar, os registradores capturados sao reescritos crus como ultimo recurso.
use crate::aux::Aux;
use crate::dpcd::{self, SinkCaps};
use crate::hw::{rmw, wait_for, Hw};
use crate::link::{self, compute_m_n, LinkConfig, Trained, MN};
use crate::scanout::Baseline;
use crate::skl::*;
use crate::timing::Timing;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Tudo o que define a saida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputConfig {
    pub timing: Timing,
    pub link: LinkConfig,
    pub bpc: u8,
    /// Tamanho da origem (PIPESRC = plano).
    pub src: (u32, u32),
    /// Buffer na abertura (endereco GGTT) e bytes por linha.
    pub surf: u32,
    pub stride_bytes: u32,
    /// Janela do escalador do pipe (`None` = 1:1).
    pub window: Option<(u32, u32, u32, u32)>,
}

/// Estado do firmware (GOP) capturado antes de qualquer escrita.
#[derive(Clone, Debug, Default)]
pub struct FirmwareState {
    /// A configuracao que o firmware deixou rodando, se for reconhecivel (eDP DP-SST na porta A).
    pub config: Option<OutputConfig>,
    pub why_not: String,
    pub baseline: Baseline,
    pub ddi_buf_ctl: u32,
    pub dp_tp_ctl: u32,
    pub ddi_func: u32,
    pub transconf: u32,
    pub pipemisc: u32,
    pub msa: u32,
    pub dpll_ctrl1: u32,
    pub dpll_ctrl2: u32,
    pub cdclk_ctl: u32,
    pub vco_khz: u32,
    pub cdclk_khz: u32,
    pub mn_regs: [u32; 4],
    pub wm: [u32; 8],
    pub wm_trans: u32,
    pub buf_cfg: u32,
    pub cur_buf_cfg: u32,
    pub backlight: BacklightRegs,
    pub pps: PpsDelays,
    pub pp_control: u32,
    pub pp_status: u32,
    /// DPCD 0x720..0x723 (controle de tela, modo e brilho da luz por AUX) quando o painel liga a luz pelo AUX (0x701 bit 2).
    /// Preenchido pela descoberta (o desligamento da energia do painel zera esses registradores; o modeset os devolve).
    pub dpcd_backlight: Option<[u8; 4]>,
    /// Registradores crus (ordem de reescrita do ultimo recurso).
    pub raw: Vec<(usize, u32)>,
}

impl FirmwareState {
    pub fn capture<H: Hw + ?Sized>(h: &mut H) -> FirmwareState {
        let mut f = FirmwareState { baseline: Baseline::capture(h), ..Default::default() };
        f.ddi_buf_ctl = h.rd(DDI_BUF_CTL_A);
        f.dp_tp_ctl = h.rd(DP_TP_CTL_A);
        f.ddi_func = h.rd(TRANS_EDP_DDI_FUNC_CTL);
        f.transconf = h.rd(TRANSCONF_EDP);
        f.pipemisc = h.rd(PIPEMISC_A);
        f.msa = h.rd(TRANS_EDP_MSA_MISC);
        f.dpll_ctrl1 = h.rd(DPLL_CTRL1);
        f.dpll_ctrl2 = h.rd(DPLL_CTRL2);
        f.cdclk_ctl = h.rd(CDCLK_CTL);
        f.vco_khz = dpll0_vco_khz(f.dpll_ctrl1);
        f.cdclk_khz = cdclk_khz(f.cdclk_ctl, f.vco_khz);
        f.mn_regs = [h.rd(TRANS_EDP_DATA_M1), h.rd(TRANS_EDP_DATA_N1), h.rd(TRANS_EDP_LINK_M1), h.rd(TRANS_EDP_LINK_N1)];
        for (i, w) in f.wm.iter_mut().enumerate() { *w = h.rd(PLANE_WM_1A_0 + 4 * i); }
        f.wm_trans = h.rd(PLANE_WM_TRANS_1A);
        f.buf_cfg = h.rd(PLANE_BUF_CFG_1A);
        f.cur_buf_cfg = h.rd(CUR_BUF_CFG_A);
        f.backlight = read_backlight(h);
        f.pps = PpsDelays::read(h);
        f.pp_control = h.rd(PP_CONTROL);
        f.pp_status = h.rd(PP_STATUS);
        let trans = read_trans_timing(h);
        let rate = dpll0_rate_khz(f.dpll_ctrl1);
        f.config = match firmware_config(&f, &trans, rate) { Ok(c) => Some(c), Err(e) => { f.why_not = e.into(); None } };
        // ordem do ultimo recurso: clocks, DDI, transcoder, pipe, plano, painel e luz por ultimo
        let mut raw = alloc::vec![(DPLL_CTRL1, f.dpll_ctrl1), (DPLL_CTRL2, f.dpll_ctrl2), (DP_TP_CTL_A, f.dp_tp_ctl), (DDI_BUF_CTL_A, f.ddi_buf_ctl)];
        for (i, v) in trans.iter().enumerate() { raw.push((TRANS_EDP + 4 * i, *v)); }
        raw.extend([(TRANS_EDP_DATA_M1, f.mn_regs[0]), (TRANS_EDP_DATA_N1, f.mn_regs[1]), (TRANS_EDP_LINK_M1, f.mn_regs[2]), (TRANS_EDP_LINK_N1, f.mn_regs[3]),
            (TRANS_EDP_MSA_MISC, f.msa), (PIPEMISC_A, f.pipemisc), (TRANS_EDP_DDI_FUNC_CTL, f.ddi_func), (PLANE_BUF_CFG_1A, f.buf_cfg), (CUR_BUF_CFG_A, f.cur_buf_cfg)]);
        for (i, w) in f.wm.iter().enumerate() { raw.push((PLANE_WM_1A_0 + 4 * i, *w)); }
        raw.push((PLANE_WM_TRANS_1A, f.wm_trans));
        for (o, v) in f.baseline.writes() { if o != PLANE_SURF_1A { raw.push((o, v)); } }
        raw.extend([(TRANSCONF_EDP, f.transconf), (PLANE_CTL_1A, f.baseline.plane_ctl), (PLANE_SURF_1A, f.baseline.surf)]);
        f.raw = raw;
        f
    }

    /// Reescreve os registradores capturados (ultimo recurso; nao retreina o enlace).
    pub fn restore_raw<H: Hw + ?Sized>(&self, h: &mut H) {
        for &(o, v) in &self.raw { h.wr(o, v); }
        h.wr(PP_CONTROL, (self.pp_control & 0xFFFF) | PANEL_UNLOCK_REGS);
        h.wr(BLC_PWM_PCH_CTL2, self.backlight.ctl2);
        h.wr(BLC_PWM_PCH_CTL1, self.backlight.ctl1);
    }

    pub fn mn(&self) -> MN {
        MN { tu: ((self.mn_regs[0] >> 25) & 0x3F) + 1, data_m: self.mn_regs[0] & 0xFF_FFFF, data_n: self.mn_regs[1] & 0xFF_FFFF, link_m: self.mn_regs[2] & 0xFF_FFFF, link_n: self.mn_regs[3] & 0xFF_FFFF }
    }
}

fn firmware_config(f: &FirmwareState, trans: &[u32; 6], rate: Option<u32>) -> Result<OutputConfig, &'static str> {
    if f.transconf == 0xFFFF_FFFF { return Err("registradores ilegiveis"); }
    if f.transconf & TRANSCONF_ENABLE == 0 { return Err("transcoder EDP desligado pelo firmware"); }
    if f.ddi_func & DDI_FUNC_ENABLE == 0 || f.ddi_func & DDI_FUNC_MODE_MASK != DDI_FUNC_MODE_DP_SST || f.ddi_func & DDI_FUNC_PORT_MASK != 0 { return Err("TRANS_DDI_FUNC_CTL nao e DP SST na porta A"); }
    let rate = rate.ok_or("taxa do DPLL0 ilegivel")?;
    let (lm, ln) = (f.mn_regs[2] & 0xFF_FFFF, f.mn_regs[3] & 0xFF_FFFF);
    if ln == 0 { return Err("M/N do enlace zerado"); }
    let pclk = (rate as u64 * lm as u64 / ln as u64) as u32;
    let timing = Timing::from_trans_regs(*trans, pclk, f.ddi_func);
    timing.validate()?;
    let lanes = (((f.ddi_func >> 1) & 7) + 1) as u8;
    let bpc = bpc_of_field(f.ddi_func);
    let b = &f.baseline;
    let src = (((b.pipesrc >> 16) & 0x1FFF) + 1, (b.pipesrc & 0x1FFF) + 1);
    let window = if b.ps_ctrl & PS_SCALER_EN != 0 { Some((b.ps_pos >> 16, b.ps_pos & 0xFFFF, b.ps_sz >> 16, b.ps_sz & 0xFFFF)) } else { None };
    Ok(OutputConfig {
        timing, bpc, src, window,
        link: LinkConfig { rate_khz: rate, lanes, enhanced_framing: f.dp_tp_ctl & DP_TP_CTL_ENHANCED_FRAME != 0, bpp: bpc * 3 },
        surf: b.surf_addr(), stride_bytes: (b.stride & 0x3FF) * 64,
    })
}

/// DDB/watermark minimos quando o firmware nao deixou nenhum (pipe A sozinho: toda a DDB menos a fatia do cursor).
/// Nivel 0 com 4 linhas; demais niveis desligados (sem economia de energia, mas sem underrun). (i915: metodo simplificado)
pub fn default_ddb_wm(width: u32) -> (u32, u32, u32) {
    let plane_end = DDB_BLOCKS - CURSOR_DDB_SINGLE_PIPE - 1;
    let buf = plane_end << 16;
    let cur = ((DDB_BLOCKS - 1) << 16) | (DDB_BLOCKS - CURSOR_DDB_SINGLE_PIPE);
    let blocks_per_line = (width * 4).div_ceil(512);
    let blocks = (blocks_per_line * 4 + 1).min(plane_end);
    (buf, cur, PLANE_WM_EN | (4 << 14) | blocks)
}

/// Desliga a saida inteira (luz, plano, pipe, transcoder, escalador, DDI, painel, clock do DDI).
pub fn disable<H: Hw + ?Sized>(h: &mut H, aux: &mut Aux, fw: &FirmwareState, log: &mut Vec<String>) -> Result<(), String> {
    let d = fw.pps;
    if fw.dpcd_backlight.is_some() && panel_is_on(h) {
        if let Ok(v) = aux.read_u8(h, dpcd::EDP_DISPLAY_CONTROL) { let _ = aux.write_u8(h, dpcd::EDP_DISPLAY_CONTROL, v & !1); }
    }
    backlight_off(h, &d);
    let running = h.rd(TRANSCONF_EDP) & TRANSCONF_STATE != 0;
    let ctl = h.rd(PLANE_CTL_1A);
    if ctl & PLANE_CTL_ENABLE != 0 {
        h.wr(PLANE_CTL_1A, ctl & !PLANE_CTL_ENABLE);
        let s = h.rd(PLANE_SURF_1A);
        h.wr(PLANE_SURF_1A, s & 0xFFFF_F000);
        if running { wait_vblank(h, 50_000); }
    }
    let conf = h.rd(TRANSCONF_EDP);
    if conf & TRANSCONF_ENABLE != 0 {
        h.wr(TRANSCONF_EDP, conf & !TRANSCONF_ENABLE);
        if wait_for(h, TRANSCONF_EDP, TRANSCONF_STATE, 0, 100_000).is_err() { return Err("o pipe nao desligou em 100 ms".into()); }
    }
    rmw(h, TRANS_EDP_DDI_FUNC_CTL, DDI_FUNC_ENABLE, 0);
    h.wr(PS_CTRL_1A, 0); h.wr(PS_WIN_POS_1A, 0); h.wr(PS_WIN_SZ_1A, 0);
    if panel_is_on(h) { let _ = aux.write_u8(h, dpcd::SET_POWER, dpcd::SET_POWER_D3); }
    if !ddi_disable(h) { log.push("aviso: o buffer do DDI A nao ficou ocioso".into()); }
    panel_off(h, &d)?;
    ddi_a_clock_off(h);
    log.push("saida eDP desligada: luz, plano, pipe, transcoder, DDI, painel".into());
    Ok(())
}

/// Liga a saida com `cfg` (o painel pode estar desligado). Devolve o resultado do treinamento.
pub fn enable<H: Hw + ?Sized>(h: &mut H, aux: &mut Aux, caps: &SinkCaps, fw: &FirmwareState, cfg: &OutputConfig, log: &mut Vec<String>) -> Result<Trained, String> {
    let t = &cfg.timing;
    t.validate().map_err(String::from)?;
    if !cfg.link.fits(t.clock_khz) { return Err(format!("{} pistas a {} Mb/s nao carregam {} kHz a {} bpp", cfg.link.lanes, cfg.link.mbps(), t.clock_khz, cfg.link.bpp)); }
    ensure_power(h, log)?;
    // CDCLK suficiente para o pixel clock (troca so com o pipe desligado, que e o caso aqui)
    let ctrl1 = h.rd(DPLL_CTRL1);
    let vco = dpll0_vco_khz(ctrl1);
    let cur = cdclk_khz(h.rd(CDCLK_CTL), vco);
    let need = cdclk_for(t.clock_khz, vco).ok_or_else(|| format!("pixel clock {} kHz acima do CDCLK maximo", t.clock_khz))?;
    if cur < need { set_cdclk(h, need, vco, log)?; }
    set_dpll0_and_route(h, cfg.link.rate_khz, log)?;
    // energia do painel (T1+T3 pelo sequenciador) e receptor em D0
    panel_on(h, &fw.pps)?;
    vdd_off(h);
    let mut d0 = false;
    for _ in 0..3 { if aux.write_u8(h, dpcd::SET_POWER, dpcd::SET_POWER_D0).is_ok() { d0 = true; break; } h.sleep_us(1000); }
    if !d0 { log.push("aviso: o painel nao confirmou SET_POWER D0 pelo AUX".into()); }
    ensure_trans_table(h, log);
    ddi_enable(h, cfg.link.lanes, cfg.link.enhanced_framing, fw.ddi_buf_ctl & DDI_A_4_LANES);
    let trained = {
        let mut phy = SklPhy { h: &mut *h, aux: &mut *aux };
        link::train(&mut phy, caps, &cfg.link).map_err(|e| format!("treinamento do enlace falhou em {:?}: {} (swing {}, pre-enfase {}, estado {:02x?})", e.stage, e.reason, e.vs, e.pe, e.status.raw))?
    };
    log.push(format!("enlace treinado: {} pistas x {} Mb/s, swing {} pre-enfase {}, TPS{} ({} ajustes de clock, {} de equalizacao)",
        cfg.link.lanes, cfg.link.mbps(), trained.vs, trained.pe, trained.pattern, trained.cr_loops, trained.eq_loops));
    // transcoder: temporizacao, origem, dither, M/N, MSA, funcao do DDI
    write_trans_timing(h, t);
    h.wr(PIPESRC_A, ((cfg.src.0 - 1) << 16) | (cfg.src.1 - 1));
    let pm = h.rd(PIPEMISC_A);
    h.wr(PIPEMISC_A, pipemisc_value(pm, cfg.bpc));
    let mn = compute_m_n(cfg.link.bpp as u32, cfg.link.lanes as u32, t.clock_khz, cfg.link.rate_khz);
    h.wr(TRANS_EDP_DATA_M1, mn.data_m_reg());
    h.wr(TRANS_EDP_DATA_N1, mn.data_n);
    h.wr(TRANS_EDP_LINK_M1, mn.link_m);
    h.wr(TRANS_EDP_LINK_N1, mn.link_n);
    h.wr(TRANS_EDP_MSA_MISC, msa_misc(cfg.bpc));
    h.wr(TRANS_EDP_DDI_FUNC_CTL, ddi_func_value(t, cfg.bpc, cfg.link.lanes, fw.ddi_func));
    // escalador do pipe
    match cfg.window {
        Some((x, y, w, hh)) => {
            let ctrl = if fw.baseline.ps_ctrl & PS_SCALER_EN != 0 { fw.baseline.ps_ctrl } else { PS_SCALER_EN };
            h.wr(PS_CTRL_1A, ctrl); h.wr(PS_WIN_POS_1A, (x << 16) | y); h.wr(PS_WIN_SZ_1A, (w << 16) | hh);
        }
        None => { h.wr(PS_CTRL_1A, 0); h.wr(PS_WIN_POS_1A, 0); h.wr(PS_WIN_SZ_1A, 0); }
    }
    // DDB e watermarks: os do firmware (validos para a mesma largura de linha) ou o minimo seguro
    if fw.buf_cfg != 0 && fw.buf_cfg != 0xFFFF_FFFF {
        h.wr(PLANE_BUF_CFG_1A, fw.buf_cfg);
        h.wr(CUR_BUF_CFG_A, fw.cur_buf_cfg);
        for (i, w) in fw.wm.iter().enumerate() { h.wr(PLANE_WM_1A_0 + 4 * i, *w); }
        h.wr(PLANE_WM_TRANS_1A, fw.wm_trans);
    } else {
        let (buf, cur, wm0) = default_ddb_wm(cfg.src.0);
        h.wr(PLANE_BUF_CFG_1A, buf);
        h.wr(CUR_BUF_CFG_A, cur);
        h.wr(PLANE_WM_1A_0, wm0);
        for i in 1..8 { h.wr(PLANE_WM_1A_0 + 4 * i, 0); }
        log.push(format!("DDB/watermarks: firmware sem alocacao; usando o minimo seguro (PLANE_BUF_CFG {:08x}, WM0 {:08x})", buf, wm0));
    }
    // pipe
    let conf = if fw.transconf != 0xFFFF_FFFF { fw.transconf } else { 0 };
    h.wr(TRANSCONF_EDP, (conf & !(TRANSCONF_STATE)) | TRANSCONF_ENABLE);
    if wait_for(h, TRANSCONF_EDP, TRANSCONF_STATE, TRANSCONF_STATE, 100_000).is_err() { return Err("o pipe nao ligou (TRANSCONF sem o bit de estado)".into()); }
    // plano 1: XRGB8888 linear, sem rotacao; mantem gamma/CSC do firmware
    let pctl = (fw.baseline.plane_ctl & !(PLANE_CTL_FORMAT_MASK | PLANE_CTL_TILED_MASK | PLANE_CTL_ROTATE_MASK)) | PLANE_CTL_ENABLE | PLANE_CTL_FORMAT_XRGB8888;
    h.wr(PLANE_CTL_1A, pctl);
    h.wr(PLANE_STRIDE_1A, cfg.stride_bytes / 64);
    h.wr(PLANE_POS_1A, 0);
    h.wr(PLANE_SIZE_1A, ((cfg.src.1 - 1) << 16) | (cfg.src.0 - 1));
    h.wr(PLANE_OFFSET_1A, 0);
    h.wr(PLANE_SURF_1A, cfg.surf);
    // confere: o pipe varre quadros e o enlace continua alinhado
    if !(wait_vblank(h, 100_000) && wait_vblank(h, 100_000)) { return Err("o contador de quadros nao anda depois de ligar o pipe".into()); }
    let st = dpcd::read_status(aux, h).map_err(|e| format!("estado do enlace ilegivel: {}", e.text()))?;
    if !st.eq_done(cfg.link.lanes) { return Err(format!("enlace caiu depois de ligar o pipe (estado {:02x?})", st.raw)); }
    backlight_on(h, &fw.pps, &fw.backlight);
    if let Some(b) = fw.dpcd_backlight {
        // luz controlada pelo proprio painel: modo, brilho e por ultimo o "ligar" (0x720 bit 0)
        let r = aux.write_u8(h, dpcd::EDP_DISPLAY_CONTROL + 1, b[1]).and_then(|_| aux.native_write(h, dpcd::EDP_DISPLAY_CONTROL + 2, &b[2..4]))
            .and_then(|_| aux.write_u8(h, dpcd::EDP_DISPLAY_CONTROL, b[0] | 1));
        log.push(match r { Ok(()) => format!("luz do painel religada pelo AUX (DPCD 0x720..0x723 = {:02x?})", b), Err(e) => format!("aviso: luz do painel pelo AUX: {}", e.text()) });
    }
    log.push(format!("saida eDP ligada: {} origem {}x{}{}", t.label(), cfg.src.0, cfg.src.1, if cfg.window.is_some() { " (escalador)" } else { "" }));
    Ok(trained)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Configuracao nova ligada.
    Done { cfg: OutputConfig, trained: Trained },
    /// A nova falhou; a do firmware voltou.
    Recovered { error: String },
    /// Nada funcionou; registradores crus restaurados (pode ser preciso reiniciar).
    Failed { error: String },
}

/// Modeset completo: desliga, tenta as configuracoes de enlace na ordem dada e, se nenhuma der, volta ao firmware.
pub fn full_modeset<H: Hw + ?Sized>(h: &mut H, aux: &mut Aux, caps: &SinkCaps, fw: &FirmwareState, target: &OutputConfig, links: &[LinkConfig], log: &mut Vec<String>) -> Outcome {
    if h.rd(PSR_CTL) & (1 << 31) != 0 || h.rd(PSR2_CTL) & (1 << 31) != 0 { return Outcome::Failed { error: "PSR ligado pelo firmware: modeset recusado (nada foi alterado)".into() }; }
    if fw.config.is_none() { return Outcome::Failed { error: format!("estado do firmware nao reconhecido ({}); sem rede de seguranca, modeset recusado (nada foi alterado)", fw.why_not) }; }
    if let Err(e) = disable(h, aux, fw, log) { log.push(format!("desligar: {}", e)); }
    let mut last = String::from("nenhuma configuracao de enlace candidata");
    for (i, l) in links.iter().take(3).enumerate() {
        let cfg = OutputConfig { link: *l, ..*target };
        log.push(format!("tentativa {}: {} pistas x {} Mb/s, {} bpp", i + 1, l.lanes, l.mbps(), l.bpp));
        match enable(h, aux, caps, fw, &cfg, log) {
            Ok(trained) => return Outcome::Done { cfg, trained },
            Err(e) => { log.push(format!("falhou: {}", e)); last = e; let _ = disable(h, aux, fw, log); }
        }
    }
    let fwc = fw.config.unwrap();
    log.push("voltando a configuracao do firmware".into());
    match enable(h, aux, caps, fw, &fwc, log) {
        Ok(_) => Outcome::Recovered { error: last },
        Err(e) => {
            log.push(format!("a configuracao do firmware tambem falhou: {}; reescrevendo os registradores capturados", e));
            fw.restore_raw(h);
            Outcome::Failed { error: format!("{}; depois: {}", last, e) }
        }
    }
}
