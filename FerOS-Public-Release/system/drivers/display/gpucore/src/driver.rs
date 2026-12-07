//! C3.173 — driver de exibicao da Intel HD 615 (Surface Go): descoberta, lista de modos, troca de resolucao, modeset
//! completo, energia do painel e relatorio de diagnostico.
//!
//! Ordem da inicializacao real (`discover`):
//! 1. PCI: identidade, comando e validacao das BARs (GTTMMADR, GMADR, IOBAR), memoria roubada e GGTT;
//! 2. MMIO: pocos de energia, CDCLK, DPLL0, estado completo da saida deixado pelo firmware (capturado antes de escrever);
//! 3. AUX: capacidades DPCD e EDID fisico do painel (com VDD forcado se o painel estiver desligado);
//! 4. estado do enlace (alinhado?), temporizacao nativa (EDID; se faltar, a do firmware) e M/N conferido;
//! 5. lista de modos (nativo, escalados pelo escalador do pipe e temporizacoes extras do EDID).
use crate::aux::{Aux, AuxStats};
use crate::dpcd::{self, LinkStatus, SinkCaps};
use crate::edid::{self, Panel};
use crate::hw::Hw;
use crate::link::{self, compute_m_n, LinkConfig, MN};
use crate::modeset::{self, FirmwareState, OutputConfig, Outcome};
use crate::scanout::{self, Baseline, Fit, ScanoutPlan};
use crate::skl::{self, Power};
use crate::timing::Timing;
use crate::Mmio;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Espaco de configuracao PCI lido pelo processo (via `pci_cfg`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PciInfo {
    pub bdf: u16,
    pub id: u32,
    pub cmd: u32,
    pub class: u32,
    pub subsys: u32,
    pub bars: [u32; 6],
    pub gmch: u32,
    pub bsm: u32,
    pub asls: u32,
}

/// Resultado da validacao das BARs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bars {
    pub gttmmadr: Option<u64>,
    pub gmadr: Option<u64>,
    pub iobar: Option<u32>,
    pub stolen_mib: u32,
    pub ggtt_mib: u32,
    pub ok: bool,
    pub notes: Vec<String>,
}

fn mem_bar(bars: &[u32; 6], i: usize) -> Result<(u64, bool, bool), &'static str> {
    let lo = bars[i];
    if lo == 0xFFFF_FFFF { return Err("ilegivel"); }
    if lo & 1 != 0 { return Err("e de E/S, esperado memoria"); }
    let (is64, pf) = (match (lo >> 1) & 3 { 0 => false, 2 => true, _ => return Err("tipo reservado") }, lo & 8 != 0);
    let hi = if is64 && i < 5 { bars[i + 1] } else { 0 };
    let addr = ((hi as u64) << 32) | (lo & !0xF) as u64;
    if addr == 0 { return Err("nao atribuida pelo firmware"); }
    Ok((addr, is64, pf))
}

/// Valida as BARs da GPU Gen9 (somente leitura): BAR0 = GTTMMADR (registradores + GGTT, 16 MiB, 64 bits),
/// BAR2 = GMADR (abertura grafica, prefetchable, 64 bits), BAR4 = IOBAR. Confere decodificacao de memoria e GMCH_CTL.
pub fn check_bars(p: &PciInfo) -> Bars {
    let mut b = Bars { ok: true, ..Default::default() };
    match mem_bar(&p.bars, 0) {
        Ok((a, is64, pf)) => {
            b.gttmmadr = Some(a);
            if !is64 { b.notes.push("BAR0 (GTTMMADR) nao e de 64 bits (o Gen9 declara 64)".into()); }
            if pf { b.notes.push("BAR0 marcada prefetchable (registradores nao deveriam ser)".into()); }
            if a & 0xFF_FFFF != 0 { b.ok = false; b.notes.push(format!("BAR0 {:#x} nao alinhada a 16 MiB", a)); }
        }
        Err(e) => { b.ok = false; b.notes.push(format!("BAR0 (GTTMMADR) {}", e)); }
    }
    match mem_bar(&p.bars, 2) {
        Ok((a, _, pf)) => {
            b.gmadr = Some(a);
            if !pf { b.notes.push("BAR2 (GMADR) nao e prefetchable".into()); }
            if a & 0xFF_FFFF != 0 { b.notes.push(format!("BAR2 {:#x} com alinhamento menor que 16 MiB", a)); }
        }
        Err(e) => b.notes.push(format!("BAR2 (GMADR, abertura grafica) {}", e)),
    }
    if p.bars[4] & 1 == 1 && p.bars[4] != 0xFFFF_FFFF { b.iobar = Some(p.bars[4] & !3); } else { b.notes.push("BAR4 (IOBAR) ausente ou nao e de E/S".into()); }
    if p.cmd & 2 == 0 { b.ok = false; b.notes.push("decodificacao de memoria desligada (COMMAND bit 1)".into()); }
    if p.id != 0x591E_8086 { b.ok = false; b.notes.push(format!("ID PCI {:08x} nao e a HD 615 (8086:591E)", p.id)); }
    if p.class >> 24 != 0x03 { b.ok = false; b.notes.push(format!("classe {:08x} nao e controlador de video", p.class)); }
    // GMCH_CTL (Gen8+): GMS bits 15:8 em blocos de 32 MiB; GGMS bits 7:6 (tamanho da GGTT)
    if p.gmch != 0xFFFF_FFFF {
        b.stolen_mib = ((p.gmch >> 8) & 0xFF) * 32;
        b.ggtt_mib = match (p.gmch >> 6) & 3 { 1 => 2, 2 => 4, 3 => 8, _ => 0 };
    }
    b
}

/// Tipo de modo oferecido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeKind {
    /// Temporizacao nativa, origem 1:1.
    Native,
    /// Temporizacao nativa, origem menor ampliada pelo escalador do pipe (sem modeset).
    Scaled,
    /// Outra temporizacao anunciada pelo EDID (exige modeset completo).
    Timing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mode {
    pub w: u32,
    pub h: u32,
    pub refresh_millihz: u32,
    pub kind: ModeKind,
    /// Temporizacao que o painel recebe neste modo.
    pub timing: Timing,
}

impl Mode {
    pub fn label(&self) -> String {
        let r = self.refresh_millihz;
        let hz = format!("{},{:02} Hz", r / 1000, (r % 1000) / 10);
        match self.kind {
            ModeKind::Native => format!("{} × {} nativa · {}", self.w, self.h, hz),
            ModeKind::Scaled => format!("{} × {} · {}", self.w, self.h, hz),
            ModeKind::Timing => format!("{} × {} · {} (modeset)", self.w, self.h, hz),
        }
    }
}

/// Lista de modos: nativo, escalados (mesma proporcao primeiro, depois padroes comuns) e temporizacoes extras do EDID.
pub fn build_modes(native: &Timing, extra: &[Timing], fw_src: Option<(u32, u32)>) -> Vec<Mode> {
    let (pw, ph) = (native.h_active, native.v_active);
    let r = native.refresh_millihz();
    let mut out = alloc::vec![Mode { w: pw, h: ph, refresh_millihz: r, kind: ModeKind::Native, timing: *native }];
    for t in extra {
        if !t.same_raster(native) || t.refresh_millihz().abs_diff(r) > 500 {
            if t.h_active <= 4096 && t.v_active <= 4096 && t.validate().is_ok() && !out.iter().any(|m| m.timing == *t) {
                out.push(Mode { w: t.h_active, h: t.v_active, refresh_millihz: t.refresh_millihz(), kind: ModeKind::Timing, timing: *t });
            }
        }
    }
    let mut sizes: Vec<(u32, u32)> = Vec::new();
    for (n, d) in [(5u32, 6u32), (4, 5), (3, 4), (2, 3), (3, 5)] { sizes.push(((pw * n / d) & !1, (ph * n / d) & !1)); }
    sizes.extend([(1680, 1050), (1600, 900), (1440, 900), (1366, 768), (1280, 800), (1280, 720), (1024, 768)]);
    if let Some(s) = fw_src { sizes.push(s); }
    let mut scaled: Vec<(u32, u32)> = Vec::new();
    for (w, h) in sizes {
        let (w, h) = (w & !1, h & !1);
        if w < 640 || h < 480 || w > pw || h > ph || (w, h) == (pw, ph) || scaled.contains(&(w, h)) { continue; }
        scaled.push((w, h));
    }
    scaled.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)));
    let mut keep: Vec<(u32, u32)> = scaled.iter().copied().take(10).collect();
    // o modo do firmware (buffer do GRUB) sempre aparece: e o "voltar ao que era" e o modo ativo na partida
    if let Some(s) = fw_src.filter(|s| scaled.contains(s) && !keep.contains(s)) { keep.push(s); }
    for (w, h) in keep { out.push(Mode { w, h, refresh_millihz: r, kind: ModeKind::Scaled, timing: *native }); }
    out
}

/// Tudo o que a inicializacao descobriu.
#[derive(Clone, Debug, Default)]
pub struct Discovery {
    pub pci: PciInfo,
    pub bars: Bars,
    pub power: Power,
    pub cdclk_khz: u32,
    pub vco_khz: u32,
    pub dpll0_khz: Option<u32>,
    pub fw: FirmwareState,
    pub trans_table: [(u32, u32); 10],
    pub vdd_forced: bool,
    pub caps: Option<SinkCaps>,
    pub caps_err: Option<String>,
    pub panel: Option<Panel>,
    pub edid_raw: Vec<u8>,
    pub edid_err: Option<String>,
    pub status: Option<LinkStatus>,
    pub link_ok: bool,
    pub native: Option<Timing>,
    pub native_from_edid: bool,
    /// M/N calculado (i915) vs o programado pelo firmware.
    pub mn_check: Option<(MN, MN)>,
    pub modes: Vec<Mode>,
    pub aux: AuxStats,
    pub log: Vec<String>,
}

impl Discovery {
    pub fn panel_bpc(&self) -> u8 {
        let fw = self.fw.config.map(|c| c.bpc);
        match self.panel.as_ref().and_then(|p| p.bpc) { Some(b @ (6 | 8)) => b, Some(_) => fw.unwrap_or(8), None => fw.unwrap_or(8) }
    }
    pub fn source_lanes(&self) -> u8 { if self.fw.ddi_buf_ctl != 0xFFFF_FFFF && self.fw.ddi_buf_ctl & skl::DDI_A_4_LANES != 0 { 4 } else { 2 } }
    /// Resumo de uma linha (Configuracoes).
    pub fn summary(&self) -> String {
        let Some(n) = self.native else { return "painel nao identificado (sem EDID e sem modo do firmware)".into() };
        let who = self.panel.as_ref().map(|p| p.label()).unwrap_or_else(|| "painel sem EDID".into());
        let r = n.refresh_millihz();
        let link = self.fw.config.map(|c| format!(" · eDP {} pistas × {},{} Gb/s", c.link.lanes, c.link.rate_khz / 100_000, (c.link.rate_khz / 10_000) % 10)).unwrap_or_default();
        format!("{} · {} × {} @ {},{:02} Hz · pixel clock {},{:02} MHz{} · {} bpc{}", who, n.h_active, n.v_active, r / 1000, (r % 1000) / 10,
            n.clock_khz / 1000, (n.clock_khz % 1000) / 10, link, self.panel_bpc(), if self.link_ok { "" } else { " · ENLACE NAO ALINHADO" })
    }
}

/// Inicializacao real (so leitura, exceto forcar o VDD do painel se ele estiver desligado — e desfaz no fim).
pub fn discover<H: Hw + ?Sized>(h: &mut H, aux: &mut Aux, pci: PciInfo) -> Discovery {
    let mut d = Discovery { pci, bars: check_bars(&pci), ..Default::default() };
    d.log.push(format!("PCI {:02x}:{:02x}.{} id {:08x} classe {:08x} cmd {:04x} — BARs {}", pci.bdf >> 8, (pci.bdf >> 3) & 31, pci.bdf & 7, pci.id, pci.class, pci.cmd & 0xFFFF, if d.bars.ok { "validas" } else { "COM PROBLEMAS" }));
    d.power = skl::read_power(h);
    d.dpll0_khz = skl::dpll0_rate_khz(h.rd(skl::DPLL_CTRL1));
    d.vco_khz = skl::dpll0_vco_khz(h.rd(skl::DPLL_CTRL1));
    d.cdclk_khz = skl::cdclk_khz(h.rd(skl::CDCLK_CTL), d.vco_khz);
    d.log.push(format!("energia: PW1 {} PW2 {} MISC_IO {} DDI_A_IO {} | CDCLK {} kHz (VCO {} MHz) | DPLL0 {}",
        on(d.power.pw1), on(d.power.pw2), on(d.power.misc_io), on(d.power.ddi_a_io), d.cdclk_khz, d.vco_khz / 1000,
        d.dpll0_khz.map_or("?".into(), |r| format!("{} Mb/s/pista", r / 100))));
    d.fw = FirmwareState::capture(h);
    match &d.fw.config {
        Some(c) => d.log.push(format!("firmware: {} · {} pistas × {} Mb/s · {} bpc · origem {}x{}{}", c.timing.label(), c.link.lanes, c.link.mbps(), c.bpc, c.src.0, c.src.1, if c.window.is_some() { " com escalador" } else { "" })),
        None => d.log.push(format!("firmware: saida eDP nao reconhecida ({})", d.fw.why_not)),
    }
    d.trans_table = skl::read_trans_table(h);
    if !skl::panel_is_on(h) {
        d.vdd_forced = skl::vdd_on(h, &d.fw.pps);
        d.log.push(format!("painel desligado: VDD {} para o AUX", if d.vdd_forced { "forcado" } else { "ja ligado" }));
    }
    match dpcd::read_caps(aux, h) {
        Ok(c) if c.valid() => { d.log.push(format!("DPCD: rev {:x}.{:x}, eDP {}, ate {} pistas, taxas {:?} kHz, TPS3 {}, enhanced framing {}", c.rev >> 4, c.rev & 0xF, c.edp_version().unwrap_or("-"), c.max_lanes, c.link_rates(), on(c.tps3), on(c.enhanced_framing))); d.caps = Some(c); }
        Ok(c) => { d.caps_err = Some(format!("DPCD incoerente (rev {:#x}, pistas {})", c.rev, c.max_lanes)); d.log.push(d.caps_err.clone().unwrap()); }
        Err(e) => { d.caps_err = Some(e.text().into()); d.log.push(format!("DPCD: {}", e.text())); }
    }
    if let Some(c) = d.caps.filter(|c| c.aux_backlight()) {
        let mut b = [0u8; 4];
        match aux.native_read(h, dpcd::EDP_DISPLAY_CONTROL, &mut b) {
            Ok(()) => { d.fw.dpcd_backlight = Some(b); d.log.push(format!("luz de fundo pelo AUX (DPCD 0x701 = {:#04x}): 0x720..0x723 = {:02x?}", c.edp[1], b)); }
            Err(e) => d.log.push(format!("luz de fundo pelo AUX anunciada, mas 0x720 ilegivel: {}", e.text())),
        }
    }
    match edid::read(aux, h) {
        Ok((p, raw)) => {
            d.log.push(format!("EDID: {} · {}x{} mm · {} temporizacao(oes) · {} extensao(oes) lida(s) de {}", p.label(), p.width_mm, p.height_mm, p.timings.len(), p.ext_ok, p.extensions));
            for n in &p.notes { d.log.push(format!("EDID: {}", n)); }
            d.panel = Some(p);
            d.edid_raw = raw;
        }
        Err(e) => { d.edid_err = Some(e.text().into()); d.log.push(format!("EDID: {}", e.text())); }
    }
    match dpcd::read_status(aux, h) {
        Ok(s) => {
            let lanes = d.fw.config.map(|c| c.link.lanes).unwrap_or(1);
            d.link_ok = s.eq_done(lanes);
            d.log.push(format!("enlace: estado {:02x?} -> {}", s.raw, if d.link_ok { "alinhado e travado" } else { "NAO alinhado" }));
            d.status = Some(s);
        }
        Err(e) => d.log.push(format!("enlace: estado ilegivel ({})", e.text())),
    }
    if d.vdd_forced { skl::vdd_off(h); }
    d.aux = aux.stats;
    let fwt = d.fw.config.map(|c| c.timing);
    let edt = d.panel.as_ref().and_then(|p| p.preferred().copied());
    (d.native, d.native_from_edid) = match (edt, fwt) { (Some(e), _) => (Some(e), true), (None, Some(f)) => (Some(f), false), _ => (None, false) };
    if let (Some(e), Some(f)) = (edt, fwt) {
        d.log.push(if e.same_raster(&f) { format!("temporizacao do EDID confere com a programada pelo firmware ({})", e.label()) }
            else { format!("AVISO: EDID anuncia {} mas o firmware programou {}", e.label(), f.label()) });
    }
    if let Some(c) = d.fw.config {
        // o pixel clock exato vem do EDID (o derivado do M/N do firmware perde precisao no arredondamento)
        let pclk = match edt { Some(e) if e.same_raster(&c.timing) => e.clock_khz, _ => c.timing.clock_khz };
        let calc = compute_m_n(c.link.bpp as u32, c.link.lanes as u32, pclk, c.link.rate_khz);
        let fwmn = d.fw.mn();
        d.log.push(format!("M/N: calculado dados {}/{} enlace {}/{} | firmware dados {}/{} enlace {}/{}", calc.data_m, calc.data_n, calc.link_m, calc.link_n, fwmn.data_m, fwmn.data_n, fwmn.link_m, fwmn.link_n));
        d.mn_check = Some((calc, fwmn));
    }
    if let Some(n) = d.native {
        let extra: Vec<Timing> = d.panel.as_ref().map(|p| p.timings.iter().skip(1).copied().collect()).unwrap_or_default();
        d.modes = build_modes(&n, &extra, d.fw.config.map(|c| c.src));
        d.log.push(format!("modos: {}", d.modes.iter().map(|m| format!("{}x{}{}", m.w, m.h, match m.kind { ModeKind::Native => "*", ModeKind::Timing => "@", _ => "" })).collect::<Vec<_>>().join(" ")));
    }
    d
}

fn on(b: bool) -> &'static str { if b { "sim" } else { "nao" } }

/// Driver em uso: descoberta + estado atual.
#[derive(Clone, Debug)]
pub struct Driver {
    pub disc: Discovery,
    pub aux: Aux,
    /// Modo exibido agora (indice em `disc.modes`), se reconhecido.
    pub active: Option<usize>,
    /// Temporizacao que o painel esta recebendo agora.
    pub timing: Option<Timing>,
    pub asleep: bool,
    pub log: Vec<String>,
}

impl Driver {
    pub fn new(disc: Discovery, aux: Aux) -> Driver {
        let timing = disc.fw.config.map(|c| c.timing);
        let active = disc.fw.config.and_then(|c| disc.modes.iter().position(|m| (m.w, m.h) == c.src && m.kind != ModeKind::Timing
            && (m.kind == ModeKind::Native) == c.window.is_none()));
        Driver { disc, aux, active, timing, asleep: false, log: Vec::new() }
    }

    pub fn panel_size(&self) -> Option<(u32, u32)> { self.timing.or(self.disc.native).map(|t| (t.h_active, t.v_active)) }

    /// Plano de varredura para o modo `idx` (Nativo ou Escalado), sem modeset. Puro com relacao ao hardware (so le).
    pub fn plan_mode<M: Mmio + ?Sized>(&self, m: &mut M, idx: usize, window_bytes: u64, fit: Fit) -> Result<ScanoutPlan, String> {
        let mode = self.disc.modes.get(idx).ok_or("modo inexistente")?;
        if mode.kind == ModeKind::Timing { return Err("este modo muda a temporizacao do painel: use o modeset completo".into()); }
        if self.asleep { return Err("painel desligado".into()); }
        let panel = self.panel_size().ok_or("painel sem temporizacao conhecida")?;
        scanout::plan(m, &self.disc.fw.baseline, panel, window_bytes, (mode.w, mode.h), fit)
    }

    /// Registra que o plano do modo `idx` foi aplicado e conferido.
    pub fn committed(&mut self, idx: usize) { self.active = Some(idx); }

    fn target_for<H: Hw + ?Sized>(&self, h: &mut H, timing: &Timing) -> OutputConfig {
        // mantem o que esta na tela agora (origem, buffer, escalador), recalculando a janela se a origem for menor
        let cur = Baseline::capture(h);
        let (w, hh) = (((cur.pipesrc >> 16) & 0x1FFF) + 1, (cur.pipesrc & 0x1FFF) + 1);
        let src = if w <= timing.h_active && hh <= timing.v_active { (w, hh) } else { (timing.h_active, timing.v_active) };
        let window = if src == (timing.h_active, timing.v_active) { None } else { Some(scanout::scaler_window(src, (timing.h_active, timing.v_active), Fit::Stretch)) };
        let bpc = self.disc.panel_bpc();
        OutputConfig { timing: *timing, bpc, src, window, surf: cur.surf & 0xFFFF_F000, stride_bytes: (cur.stride & 0x3FF) * 64,
            link: LinkConfig { rate_khz: 0, lanes: 0, enhanced_framing: false, bpp: bpc * 3 } }
    }

    fn links_for(&self, t: &Timing, bpp: u8) -> Vec<LinkConfig> {
        let Some(caps) = self.disc.caps.as_ref() else { return Vec::new() };
        let fwl = self.disc.fw.config.map(|c| c.link);
        link::candidates(caps, skl::source_rates(self.disc.vco_khz), self.disc.source_lanes(), t, bpp, fwl)
    }

    /// Modeset completo para a temporizacao do modo `idx` (ou a nativa, para reinicializar a saida). Volta ao firmware se falhar.
    pub fn modeset<H: Hw + ?Sized>(&mut self, h: &mut H, idx: Option<usize>) -> Outcome {
        let Some(caps) = self.disc.caps else { return Outcome::Failed { error: "sem DPCD do painel: modeset recusado (nada foi alterado)".into() } };
        let timing = match idx { Some(i) => match self.disc.modes.get(i) { Some(m) => m.timing, None => return Outcome::Failed { error: "modo inexistente".into() } }, None => match self.disc.native { Some(t) => t, None => return Outcome::Failed { error: "sem temporizacao nativa".into() } } };
        let target = self.target_for(h, &timing);
        let links = self.links_for(&timing, target.link.bpp);
        if links.is_empty() { return Outcome::Failed { error: "nenhuma configuracao de enlace carrega esta temporizacao".into() }; }
        let mut log = Vec::new();
        let out = modeset::full_modeset(h, &mut self.aux, &caps, &self.disc.fw, &target, &links, &mut log);
        match &out {
            Outcome::Done { cfg, .. } => {
                self.timing = Some(cfg.timing);
                // a origem na tela nao muda no modeset; so passa a ser o modo `idx` se ele for exatamente ela (1:1)
                if let Some(i) = idx {
                    if cfg.window.is_none() && self.disc.modes.get(i).map(|m| (m.w, m.h)) == Some(cfg.src) { self.active = Some(i); }
                }
            }
            Outcome::Recovered { .. } => { self.timing = self.disc.fw.config.map(|c| c.timing); self.active = Driver::new(self.disc.clone(), self.aux).active; }
            Outcome::Failed { .. } => {}
        }
        self.asleep = false;
        self.log.extend(log);
        out
    }

    /// Desliga o painel de verdade (energia + enlace), para a tela apagada. `wake` religa e retreina.
    pub fn sleep<H: Hw + ?Sized>(&mut self, h: &mut H) -> Result<(), String> {
        if self.asleep { return Ok(()); }
        if self.disc.fw.config.is_none() || self.disc.caps.is_none() { return Err("sem estado do firmware/DPCD: nao desligo o painel (nao saberia religar)".into()); }
        let mut log = Vec::new();
        let r = modeset::disable(h, &mut self.aux, &self.disc.fw, &mut log);
        self.log.extend(log);
        if r.is_ok() { self.asleep = true; }
        r
    }

    pub fn wake<H: Hw + ?Sized>(&mut self, h: &mut H) -> Outcome {
        if !self.asleep { return Outcome::Recovered { error: "o painel ja estava ligado".into() }; }
        let caps = self.disc.caps.unwrap();
        let timing = self.timing.or(self.disc.native).unwrap();
        // o pipe esta desligado: a origem vem do ultimo estado programado (PIPESRC/plano preservam o valor)
        let target = self.target_for(h, &timing);
        let links = self.links_for(&timing, target.link.bpp);
        let mut log = Vec::new();
        let mut out = Outcome::Failed { error: "nenhuma configuracao de enlace".into() };
        for l in links.iter().take(3) {
            let cfg = OutputConfig { link: *l, ..target };
            match modeset::enable(h, &mut self.aux, &caps, &self.disc.fw, &cfg, &mut log) {
                Ok(trained) => { out = Outcome::Done { cfg, trained }; break; }
                Err(e) => { log.push(format!("religar: {}", e)); let _ = modeset::disable(h, &mut self.aux, &self.disc.fw, &mut log); out = Outcome::Failed { error: e }; }
            }
        }
        if let Outcome::Failed { error } = &out {
            if let Some(fwc) = self.disc.fw.config {
                if modeset::enable(h, &mut self.aux, &caps, &self.disc.fw, &fwc, &mut log).is_ok() { out = Outcome::Recovered { error: error.clone() }; }
                else { self.disc.fw.restore_raw(h); }
            }
        }
        self.asleep = false;
        self.log.extend(log);
        out
    }

    /// Relatorio completo (vai para /downloads/display-driver.txt, aberto pelo app Arquivos).
    pub fn report(&self) -> String {
        let d = &self.disc;
        let mut s = String::new();
        let mut line = |t: String| { s.push_str(&t); s.push('\n'); };
        line("Fer C3.173 — driver de exibição Intel HD Graphics 615 (Gen9.5 / Kaby Lake-Y)".into());
        line(format!("resumo: {}", d.summary()));
        line(String::new());
        line("== 1. PCI e BARs ==".into());
        line(format!("dispositivo {:02x}:{:02x}.{} id {:08x} subsistema {:08x} classe {:08x} COMMAND {:04x}", d.pci.bdf >> 8, (d.pci.bdf >> 3) & 31, d.pci.bdf & 7, d.pci.id, d.pci.subsys, d.pci.class, d.pci.cmd & 0xFFFF));
        line(format!("BAR0 GTTMMADR {} | BAR2 GMADR {} | BAR4 IOBAR {} | memoria roubada {} MiB | GGTT {} MiB | BSM {:08x} | ASLS (OpRegion) {:08x}",
            d.bars.gttmmadr.map_or("-".into(), |a| format!("{:#x}", a)), d.bars.gmadr.map_or("-".into(), |a| format!("{:#x}", a)),
            d.bars.iobar.map_or("-".into(), |a| format!("{:#x}", a)), d.bars.stolen_mib, d.bars.ggtt_mib, d.pci.bsm, d.pci.asls));
        line(format!("validacao: {}", if d.bars.ok { "ok" } else { "FALHOU" }));
        for n in &d.bars.notes { line(format!("  - {}", n)); }
        line(String::new());
        line("== 2. Inicializacao (passo a passo) ==".into());
        for l in &d.log { line(format!("  {}", l)); }
        line(String::new());
        line("== 3. Painel ==".into());
        match (&d.panel, &d.edid_err) {
            (Some(p), _) => {
                line(format!("EDID {}.{} · fabricante {} · produto {:04X} · serie {} · semana {}/{} · {} mm x {} mm · {} bpc · interface {}",
                    p.version.0, p.version.1, p.manufacturer_str(), p.product, p.serial, p.week, p.year, p.width_mm, p.height_mm,
                    p.bpc.map_or("?".into(), |b| format!("{}", b)), if p.displayport { "DisplayPort" } else { "nao declarada" }));
                if !p.name.is_empty() { line(format!("nome: {}", p.name)); }
                for t in &p.texts { line(format!("texto: {}", t)); }
                for (i, t) in p.timings.iter().enumerate() {
                    line(format!("  DTD {}{}: {} · pixel clock {} kHz · H {} {} {} {} · V {} {} {} {} · sinc {}{}", i, if i == 0 { " (preferido)" } else { "" }, t.label(), t.clock_khz,
                        t.h_active, t.h_sync_start, t.h_sync_end, t.h_total, t.v_active, t.v_sync_start, t.v_sync_end, t.v_total,
                        if t.hsync_pos { "+H" } else { "-H" }, if t.vsync_pos { "+V" } else { "-V" }));
                }
                let mut hex = String::new();
                for (i, b) in d.edid_raw.iter().enumerate() { if i % 32 == 0 { hex.push_str("\n    "); } hex.push_str(&format!("{:02x}", b)); }
                line(format!("EDID cru ({} bytes):{}", d.edid_raw.len(), hex));
            }
            (None, Some(e)) => line(format!("EDID indisponivel: {}", e)),
            _ => line("EDID nao lido".into()),
        }
        match &d.caps {
            Some(c) => {
                line(format!("DPCD rev {:x}.{:x} · eDP {} · max {} pistas · taxas {:?} kHz · TPS3 {} · enhanced framing {} · intervalo AUX CR {} us EQ {} us · luz por AUX {}",
                    c.rev >> 4, c.rev & 0xF, c.edp_version().unwrap_or("-"), c.max_lanes, c.link_rates(), on(c.tps3), on(c.enhanced_framing), c.cr_delay_us(), c.eq_delay_us(), on(c.aux_backlight())));
                line(format!("DPCD 0x000..0x00F: {:02x?} | 0x700..0x703: {:02x?}", c.raw, c.edp));
            }
            None => line(format!("DPCD indisponivel: {}", d.caps_err.clone().unwrap_or_default())),
        }
        line(format!("AUX: {} transacoes, {} repeticoes de hardware, {} DEFER, {} NACK", d.aux.transfers, d.aux.hw_retries, d.aux.defers, d.aux.nacks));
        line(String::new());
        line("== 4. Enlace e saida ==".into());
        if let Some(c) = &d.fw.config {
            line(format!("firmware: {} · {} pistas × {} Mb/s · enhanced framing {} · {} bpc · ocupacao {}.{}%", c.timing.label(), c.link.lanes, c.link.mbps(), on(c.link.enhanced_framing), c.bpc,
                c.link.usage_permille(c.timing.clock_khz) / 10, c.link.usage_permille(c.timing.clock_khz) % 10));
        }
        if let Some((calc, fw)) = d.mn_check { line(format!("M/N {}", if calc.data_m.abs_diff(fw.data_m) <= 1 && calc.link_m.abs_diff(fw.link_m) <= 1 && calc.data_n == fw.data_n { "confere com o firmware" } else { "DIFERENTE do firmware (o firmware usa outro N ou outro clock)" })); }
        line(format!("DDI_BUF_CTL_A {:08x} (DDI A com {} pistas possiveis) · DP_TP_CTL_A {:08x} · TRANS_DDI_FUNC_CTL {:08x} · TRANSCONF {:08x}", d.fw.ddi_buf_ctl, d.source_lanes(), d.fw.dp_tp_ctl, d.fw.ddi_func, d.fw.transconf));
        line(format!("DDI_BUF_TRANS (swing/pre-enfase): {}", d.trans_table.iter().map(|e| format!("{:08x}:{:08x}", e.0, e.1)).collect::<Vec<_>>().join(" ")));
        line(format!("DPLL_CTRL1 {:08x} DPLL_CTRL2 {:08x} CDCLK_CTL {:08x} ({} kHz) · DDB plano {:08x} cursor {:08x} WM0 {:08x}", d.fw.dpll_ctrl1, d.fw.dpll_ctrl2, d.fw.cdclk_ctl, d.cdclk_khz, d.fw.buf_cfg, d.fw.cur_buf_cfg, d.fw.wm[0]));
        let p = &d.fw.pps;
        line(format!("sequenciador do painel: PP_CONTROL {:08x} PP_STATUS {:08x} · T1+T3 {} ms · T8 {} ms · T9 {} ms · T10 {} ms · T11+T12 {} ms",
            d.fw.pp_control, d.fw.pp_status, p.power_up / 1000, p.backlight_on / 1000, p.backlight_off / 1000, p.power_down / 1000, p.power_cycle / 1000));
        line(format!("luz de fundo: PWM do PCH CTL1 {:08x} CTL2 {:08x} · BKLT_EN {}", d.fw.backlight.ctl1, d.fw.backlight.ctl2, on(d.fw.backlight.blc_enable)));
        line(String::new());
        line("== 5. Modos ==".into());
        for (i, m) in d.modes.iter().enumerate() {
            line(format!("  [{}] {}{}", i, m.label(), if Some(i) == self.active { "  <- atual" } else { "" }));
        }
        if !self.log.is_empty() {
            line(String::new());
            line("== 6. Operacoes desde o boot ==".into());
            for l in &self.log { line(format!("  {}", l)); }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_validated_without_writes() {
        let mut p = PciInfo { bdf: 0x10, id: 0x591E_8086, cmd: 0x0007, class: 0x0300_0002, bars: [0xDE00_0004, 0, 0xC000_000C, 0, 0xF001, 0], gmch: 0x0000_02C1, ..Default::default() };
        let b = check_bars(&p);
        assert!(b.ok, "{:?}", b.notes);
        assert_eq!(b.gttmmadr, Some(0xDE00_0000));
        assert_eq!(b.gmadr, Some(0xC000_0000));
        assert_eq!(b.iobar, Some(0xF000));
        assert_eq!((b.stolen_mib, b.ggtt_mib), (64, 8));
        p.cmd = 0x4;
        assert!(!check_bars(&p).ok, "sem decodificacao de memoria");
        p.cmd = 7; p.bars[0] = 0xDE80_0004;
        assert!(!check_bars(&p).ok, "BAR0 desalinhada");
        p.bars[0] = 0xE001;
        assert!(!check_bars(&p).ok, "BAR0 de E/S");
    }

    #[test]
    fn modes_list_native_first_then_scaled_and_extra_timings() {
        let t = Timing { clock_khz: 145_200, h_active: 1800, h_sync_start: 1848, h_sync_end: 1880, h_total: 1960, v_active: 1200, v_sync_start: 1203, v_sync_end: 1213, v_total: 1235, hsync_pos: true, vsync_pos: false, interlaced: false };
        let t48 = Timing { clock_khz: 116_160, ..t };
        let m = build_modes(&t, &[t48, t], Some((1024, 768)));
        assert_eq!(m[0].kind, ModeKind::Native);
        assert_eq!((m[0].w, m[0].h), (1800, 1200));
        assert_eq!(m[1].kind, ModeKind::Timing);
        assert_eq!(m.iter().filter(|x| x.kind == ModeKind::Timing).count(), 1, "a nativa repetida nao vira modo extra");
        let scaled: Vec<(u32, u32)> = m.iter().filter(|x| x.kind == ModeKind::Scaled).map(|x| (x.w, x.h)).collect();
        assert_eq!(scaled[0], (1680, 1050));
        assert!(scaled.contains(&(1500, 1000)) && scaled.contains(&(1200, 800)) && scaled.contains(&(1024, 768)));
        assert!(scaled.iter().all(|&(w, h)| w <= 1800 && h <= 1200 && w % 2 == 0 && h % 2 == 0));
        assert!(m[0].label().contains("1800 × 1200 nativa · 59,98 Hz"));
    }
}
