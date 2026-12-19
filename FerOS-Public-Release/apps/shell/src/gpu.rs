//! Video Intel HD 615 (Surface Go): acha a GPU, mapeia a BAR0 e LE o estado de exibicao deixado pelo firmware.
//! Na partida so ha leituras (MMIO e AUX). Escritas: o PWM da luz (`brilho=1`), a troca de resolucao pedida pelo usuario
//! (plano/PIPESRC/escalador, com confirmacao) e, por pedido explicito, o modeset completo e o desligamento real do painel.
//! A decodificacao e a logica de seguranca estao em `gpucore` (testadas no host); aqui so ha o acesso ao hardware.
//!
//! C3.173: o driver de exibicao de verdade (`gpucore::driver`) roda aqui: valida as BARs, le DPCD e EDID pelo AUX,
//! confere o enlace, oferece os modos (troca de resolucao pelo escalador do pipe, sem modeset), faz o modeset completo
//! com treinamento do enlace quando pedido e desliga/religa o painel de verdade (opt-in `painel_desligar=1`).
use alloc::format;
use core::sync::atomic::{AtomicU64, Ordering};
use gpucore::driver::{Driver, ModeKind};
use gpucore::modeset::Outcome;
use gpucore::scanout::{Fit, ScanoutPlan};
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::abi::FbDesc;
use fer_rt::sys;

struct Regs(sys::MmioRegion);
impl gpucore::Mmio for Regs {
    fn rd(&mut self, off: usize) -> u32 { self.0.read32(off).unwrap_or(0xFFFF_FFFF) }
}
impl gpucore::MmioW for Regs {
    fn wr(&mut self, off: usize, v: u32) { let _ = self.0.write32(off, v); }
}

/// Ciclos de TSC por microssegundo (calibrado uma vez contra o relogio do kernel, que so tem milissegundos).
static CYC_PER_US: AtomicU64 = AtomicU64::new(0);
#[inline]
fn tsc() -> u64 { unsafe { core::arch::x86_64::_rdtsc() } }
fn cyc_per_us() -> u64 {
    let c = CYC_PER_US.load(Ordering::Relaxed);
    if c != 0 { return c; }
    // ~8 ms: espera a borda do milissegundo e conta ciclos por 8 ms inteiros
    let t0 = sys::time_ms();
    let mut a = t0;
    let mut guard = 0u32;
    while a == t0 && guard < 5_000_000 { a = sys::time_ms(); guard += 1; }
    let c0 = tsc();
    let mut b = a;
    guard = 0;
    while b < a + 8 && guard < 50_000_000 { b = sys::time_ms(); guard += 1; }
    let c1 = tsc();
    let us = (b.saturating_sub(a)) * 1000;
    let v = if us == 0 { 1600 } else { ((c1 - c0) / us).clamp(300, 6000) };
    CYC_PER_US.store(v, Ordering::Relaxed);
    v
}
/// C3.173: os registradores + relogio em microssegundos (TSC) = o `Hw` que o driver de exibicao usa.
impl gpucore::hw::Hw for Regs {
    fn now_us(&mut self) -> u64 { tsc() / cyc_per_us() }
    fn sleep_us(&mut self, us: u32) {
        let end = self.now_us() + us as u64;
        // esperas longas (sequenciador do painel: centenas de ms) dormem de verdade; o resto gira no TSC
        if us >= 3000 { sys::sleep_ms((us / 1000 - 1) as u64); }
        while self.now_us() < end { core::hint::spin_loop(); }
    }
}

const CFG: &str = fer_rt::paths::VIDEO;
const MARK_FILE: &str = "/downloads/video-brilho.txt";
const MARK: &str = "(aplicando o brilho por hardware";
/// C3.173: relatorio do driver (aberto pelo app Arquivos em Downloads) e marcadores de travamento das operacoes de risco.
pub const REPORT_FILE: &str = "/downloads/display-driver.txt";
pub const MODESET_MARK: &str = "/downloads/video-modeset.txt";
pub const MODE_MARK: &str = "/downloads/video-modo.txt";

/// Controle opt-in do video: brilho pelo PWM da luz de fundo e espera do vsync. Liga/desliga na hora (`enable`); devolve o ciclo original do firmware ao desligar ou ser descartado.
pub struct Hw { regs: Regs, bl: gpucore::Backlight, bl_on: bool, last: Option<u32>, vsync_ok: bool, vsync: bool, vs_fail: u8, window: u64, lights: Option<gpucore::panel::LightsOff>,
    /// C3.173: o driver de exibicao (descoberta + estado), se a descoberta reconheceu o painel.
    drv: Option<Driver>,
    /// O painel foi desligado de verdade por `lights(false)` (com `painel_desligar=1`).
    panel_off: bool,
    /// C26: o painel religou mal depois de desligado (o sono deixa de desligá-lo).
    panel_failed: bool,
    /// C3.176: periodo do quadro (µs, da taxa medida/nominal) e o instante do ultimo vblank visto: a espera dorme ate
    /// ~1,5 ms antes do proximo e so entao le o contador (antes girava lendo MMIO o quadro inteiro, ate 16 ms de CPU).
    vs_period_us: u64,
    vs_last_us: u64,
    /// C3.177: plano de video NV12 por hardware (overlay). `ov_allowed` = `overlay=1` em video.cfg e a partida anterior
    /// nao travou ligando-o; `ov` = ligado agora; `ov_failed` = deu underrun nesta sessao (fica no software).
    ov_allowed: bool,
    ov: Option<gpucore::overlay::Overlay>,
    /// C22.10: a linha do feixe (PIPEDSL) serve para o Compasso? `feixe=0` em video.cfg desliga. Uma linha que não anda
    /// em 3 leituras seguidas (>200 µs entre elas: painel em autorrefresco, pipe parado) suspende o feixe até ela voltar a
    /// andar. `beam_last` = (linha, µs) da última leitura.
    beam_on: bool,
    beam_last: (u32, u64),
    beam_stuck: u8,
    beam_frozen: bool,
    ov_surf: u32,
    ov_failed: bool,
    pub ov_flips: u64 }

/// C3.177: marca de "ligando o plano de video": se a partida travar ali, a proxima nao tenta de novo.
pub const OVERLAY_MARK_FILE: &str = "/downloads/video-overlay.txt";
const OVERLAY_TRYING: &str = "(ligando o plano de video por hardware";
impl Hw {
    // ───── C3.173: API de resolucao do driver de exibicao ─────
    /// Modos para a tela Configuracoes.
    pub fn shell_modes(&self) -> Vec<fer_core::shell::DisplayMode> {
        let Some(d) = &self.drv else { return Vec::new() };
        d.disc.modes.iter().map(|m| fer_core::shell::DisplayMode {
            w: m.w, h: m.h, tag: format!("{},{:02} Hz", m.refresh_millihz / 1000, (m.refresh_millihz % 1000) / 10),
            native: m.kind == ModeKind::Native, modeset: m.kind == ModeKind::Timing,
        }).collect()
    }
    pub fn mode_active(&self) -> Option<usize> { self.drv.as_ref().and_then(|d| d.active) }
    /// Indice do modo que varre o buffer do firmware (o "voltar ao que era").
    pub fn firmware_mode(&self) -> Option<usize> {
        let d = self.drv.as_ref()?;
        let c = d.disc.fw.config?;
        d.disc.modes.iter().position(|m| (m.w, m.h) == c.src && m.kind != ModeKind::Timing)
    }
    pub fn mode_index(&self, w: u32, h: u32) -> Option<usize> { self.drv.as_ref()?.disc.modes.iter().position(|m| (m.w, m.h) == (w, h) && m.kind != ModeKind::Timing) }
    pub fn display_info(&self) -> String { self.drv.as_ref().map(|d| d.disc.summary()).unwrap_or_default() }
    /// Plano da troca de resolucao para o modo `idx` (so le; nada e escrito).
    pub fn mode_plan(&mut self, idx: usize) -> Result<ScanoutPlan, String> {
        if self.panel_off { return Err("painel desligado".into()); }
        if !self.vsync_ok { return Err("o contador de quadros nao anda (preciso dele para trocar dentro do vblank)".into()); }
        let d = self.drv.as_ref().ok_or("driver de exibicao indisponivel")?;
        d.plan_mode(&mut self.regs, idx, self.window, Fit::KeepAspect)
    }
    /// Aplica dentro do vblank e confere pela releitura apos 2 quadros. Falhou -> volta ao buffer do firmware e devolve `Err`.
    /// O chamador JA limpou o buffer novo.
    pub fn mode_apply(&mut self, idx: usize, plan: &ScanoutPlan) -> Result<(), String> {
        self.overlay_hide(); // C3.177: o plano de video guarda o plano 1 de antes; volta antes de mexer na varredura
        let now = || sys::time_ms() as u32;
        if !gpucore::wait_frame(&mut self.regs, 40, now) {
            // o chamador volta a GUI ao buffer do firmware em qualquer `Err`: o hardware vai junto
            self.mode_to_firmware();
            return Err("o contador de quadros parou; voltei ao buffer do firmware".into());
        }
        plan.apply(&mut self.regs);
        for _ in 0..2 { let _ = gpucore::wait_frame(&mut self.regs, 40, now); }
        if plan.applied(&mut self.regs) {
            if let Some(d) = self.drv.as_mut() { d.committed(idx); d.log.push(format!("resolucao: {}x{} (buffer em +{:#x}, stride {} B, {})", plan.width, plan.height, plan.surf, plan.stride_bytes, plan.window.map_or("1:1".into(), |w| format!("escalador {}x{} em {},{}", w.2, w.3, w.0, w.1)))); }
            return Ok(());
        }
        self.mode_to_firmware();
        Err("o hardware nao aceitou os registradores; voltei ao buffer do firmware".into())
    }
    /// Volta a varrer o buffer do firmware (registradores capturados na partida).
    pub fn mode_to_firmware(&mut self) {
        self.overlay_hide(); // C3.177: o plano de video guarda o plano 1 de antes; volta antes de mexer na varredura
        let Some(d) = self.drv.as_mut() else { return };
        let now = || sys::time_ms() as u32;
        let _ = gpucore::wait_frame(&mut self.regs, 40, now);
        for (o, v) in d.disc.fw.baseline.writes() { gpucore::MmioW::wr(&mut self.regs, o, v); }
        for _ in 0..2 { let _ = gpucore::wait_frame(&mut self.regs, 40, now); }
        let fw = d.disc.fw.config.and_then(|c| d.disc.modes.iter().position(|m| (m.w, m.h) == c.src && m.kind != ModeKind::Timing));
        d.active = fw;
        d.log.push("resolucao: de volta ao buffer do firmware".into());
    }
    /// Modeset completo (desliga, treina o enlace e religa; volta ao firmware se falhar). `idx` = modo com outra
    /// temporizacao, ou `None` para reinicializar a saida na temporizacao nativa. Devolve (ligou o pedido?, mensagem).
    pub fn full_modeset(&mut self, idx: Option<usize>) -> (bool, String) {
        let Some(d) = self.drv.as_mut() else { return (false, "driver de exibicao indisponivel".into()) };
        crate::touch::save_text(MODESET_MARK, "(aplicando modeset — se este texto nao mudar, a partida travou no modeset)\n");
        let out = d.modeset(&mut self.regs, idx);
        let r = match &out {
            Outcome::Done { cfg, trained } => (true, format!("saida eDP reinicializada: {} · {} pistas × {} Mb/s (swing {}, pre-enfase {})", cfg.timing.label(), cfg.link.lanes, cfg.link.mbps(), trained.vs, trained.pe)),
            Outcome::Recovered { error } => (false, format!("modeset falhou ({}); voltou a configuracao do firmware", error)),
            Outcome::Failed { error } => (false, format!("modeset falhou: {}", error)),
        };
        crate::touch::save_text(MODESET_MARK, &format!("ok: {}\n", r.1));
        self.save_report();
        r
    }
    pub fn save_report(&self) { if let Some(d) = &self.drv { crate::touch::save_text(REPORT_FILE, &d.report()); } }

    /// C3.127: tela bloqueada/apagada = luz de fundo APAGADA de verdade (BKLT_EN do painel, PWM do PCH e a luz própria do
    /// painel pelo AUX do eDP, o que estiver ligado); ao acordar volta exatamente como estava. Desliga com
    /// `apagar_luz=0` em /config/video.cfg. Devolve o registro do que foi feito.
    pub fn lights(&mut self, on: bool) -> Vec<String> {
        self.overlay_hide(); // C3.177: o plano de video guarda o plano 1 de antes; volta antes de mexer na varredura
        // C3.173 (opt-in `painel_desligar=1`): desliga o PAINEL de verdade (energia + enlace) e retreina ao acordar
        let cfg = crate::touch::load_text(CFG).unwrap_or_default();
        let mut pre: Vec<String> = Vec::new();
        // C26: o painel desligado (pela linha do video.cfg ou pelo sono profundo) religa SEMPRE ao acordar, e a luz de
        // fundo que tinha sido apagada antes volta junto
        if on && self.panel_off {
            if let Some(d) = self.drv.as_mut() {
                self.panel_off = false;
                let out = d.wake(&mut self.regs);
                if matches!(out, Outcome::Failed { .. }) { self.panel_failed = true; }
                let mut v = alloc::vec![match out { Outcome::Done { cfg, .. } => format!("painel religado: {} · {} pistas × {} Mb/s", cfg.timing.label(), cfg.link.lanes, cfg.link.mbps()), Outcome::Recovered { error } => { self.panel_failed = true; format!("painel religado na configuracao do firmware ({})", error) } Outcome::Failed { error } => format!("painel NAO religou: {}", error) }];
                let mut now = || sys::time_ms() as u32;
                if let Some(off) = self.lights.take() { v.extend(gpucore::panel::lights_on(&mut self.regs, &off, &mut now)); }
                return v;
            }
        }
        if cfg.lines().any(|l| l.trim() == "painel_desligar=1") {
            if let Some(d) = self.drv.as_mut() {
                if !on && !self.panel_off && self.lights.is_none() {
                    match d.sleep(&mut self.regs) {
                        Ok(()) => { self.panel_off = true; return alloc::vec!["painel desligado de verdade (energia, enlace e luz); religa com treinamento do enlace".into()]; }
                        Err(e) => pre.push(format!("painel_desligar: {} (uso so a luz de fundo)", e)),
                    }
                }
            }
        }
        let mut now = || sys::time_ms() as u32;
        if !on {
            if self.lights.is_some() { return Vec::new(); }
            if cfg.lines().any(|l| l.trim() == "apagar_luz=0") { return alloc::vec!["luz de fundo: apagar desligado em video.cfg (apagar_luz=0)".into()]; }
            let (off, log) = gpucore::panel::lights_off(&mut self.regs, &mut now);
            if off.any() { self.lights = Some(off); }
            pre.extend(log);
            pre
        } else if let Some(off) = self.lights.take() {
            gpucore::panel::lights_on(&mut self.regs, &off, &mut now)
        } else { Vec::new() }
    }
    /// C26: sono profundo: desliga o painel e a varredura (a luz de fundo já apagou com a tela). Religa no `lights(true)`.
    pub fn deep_panel_off(&mut self) -> Option<String> {
        if self.panel_off { return None; }
        self.overlay_hide();
        let d = self.drv.as_mut()?;
        Some(match d.sleep(&mut self.regs) {
            Ok(()) => { self.panel_off = true; "sono: painel e varredura desligados".into() }
            Err(e) => format!("sono: painel continua ligado ({})", e),
        })
    }
    /// C26: o painel religou mal (não religou, ou só na configuração do firmware) desde a última pergunta.
    pub fn take_panel_failed(&mut self) -> bool { core::mem::take(&mut self.panel_failed) }
    /// A luz de fundo está apagada por nós agora?
    pub fn dark(&self) -> bool { self.lights.is_some() || self.panel_off }
    /// Ajusta o brilho (0..=1). Em qualquer falha devolve `false` e desliga o brilho por hardware; o chamador volta ao escurecimento por software.
    pub fn set_brightness(&mut self, level: f32) -> bool {
        if !self.bl_on { return false; }
        match self.bl.set(&mut self.regs, level) {
            Ok(d) => { if self.last.is_none() { crate::touch::save_text(MARK_FILE, "ok: primeira escrita no PWM da luz de fundo confirmada pela leitura de volta\n"); } self.last = Some(d); true }
            Err(e) => { fer_rt::println!("[video] brilho por hardware desligado: {}", e); crate::touch::save_text(MARK_FILE, &format!("desligado: {}\n", e)); self.bl_on = false; false }
        }
    }
    /// Espera o proximo quadro (so leitura). 3 estouros seguidos desligam o vsync (contador parado).
    /// C3.177: o plano de video por hardware pode ser usado (opcao ligada e sem falha nesta sessao)?
    pub fn overlay_allowed(&self) -> bool { self.ov_allowed && !self.ov_failed && self.vsync_ok }
    pub fn overlay_active(&self) -> bool { self.ov.is_some() }

    /// C3.177: mostra a superficie NV12 `surf` (endereco GGTT) no retangulo `dst`. Liga o plano na primeira vez (duas
    /// fases, cada uma logo depois de um vblank), confere underrun e desfaz se houver. `false` = use o software.
    pub fn overlay_show(&mut self, surf: u32, src: gpucore::overlay::Src, dst: (usize, usize, usize, usize)) -> bool {
        use gpucore::MmioW;
        if !self.overlay_allowed() || surf == 0 { return false; }
        let d = (dst.0 as u32, dst.1 as u32, dst.2 as u32 & !1, dst.3 as u32 & !1);
        let mut now = || sys::time_ms() as u32;
        if let Some(ov) = self.ov.as_mut() {
            if ov.compatible(src, d) {
                let w = if ov.dst != d { ov.move_to(d, surf) } else { ov.flip(surf).to_vec() };
                for (r, v) in w { self.regs.wr(r, v); }
                self.ov_surf = surf;
                self.ov_flips += 1;
                // a cada ~2 s de video, confere underrun de novo (a interface ou a memoria podem ter apertado a exibicao)
                if self.ov_flips % 60 == 0 && gpucore::overlay::underrun(&mut self.regs) {
                    fer_rt::println!("[video] overlay: underrun durante o video -> desligado; segue pelo software");
                    self.overlay_hide();
                    self.ov_failed = true;
                    crate::touch::save_text(OVERLAY_MARK_FILE, "plano de video por hardware: underrun DURANTE o video; desfeito, o video segue pelo software\n");
                    return false;
                }
                return true;
            }
            // outra origem (outro video) ou reducao impossivel: desliga e liga de novo
            self.overlay_hide();
        }
        let plan = match gpucore::overlay::plan(&mut self.regs, src, d) {
            Ok(p) => p,
            Err(e) => { fer_rt::println!("[video] overlay: nao da para ligar agora: {}", e); self.ov_failed = true; return false; }
        };
        crate::touch::save_text(OVERLAY_MARK_FILE, &format!("{} — se este texto nao mudar, a partida travou ligando o plano; apague o arquivo para tentar de novo)\n", OVERLAY_TRYING));
        for l in &plan.log { fer_rt::println!("[video] {}", l); }
        // limpa o evento de underrun, encolhe o plano 1 logo depois de um vblank e liga o plano 2 no quadro seguinte
        let (r, v) = gpucore::overlay::CLEAR_UNDERRUN;
        self.regs.wr(r, v);
        let _ = gpucore::wait_frame(&mut self.regs, 40, &mut now);
        for &(r, v) in &plan.shrink { self.regs.wr(r, v); }
        let _ = gpucore::wait_frame(&mut self.regs, 40, &mut now);
        for &(r, v) in &plan.enable { self.regs.wr(r, v); }
        for (r, v) in plan.flip(surf) { self.regs.wr(r, v); }
        // tres quadros para o hardware mostrar e acusar underrun
        for _ in 0..3 { let _ = gpucore::wait_frame(&mut self.regs, 40, &mut now); }
        let ctl_ok = gpucore::Mmio::rd(&mut self.regs, gpucore::overlay::PLANE_CTL_2A) == plan.ctl;
        let under = gpucore::overlay::underrun(&mut self.regs);
        self.ov = Some(plan);
        self.ov_surf = surf;
        if under || !ctl_ok {
            fer_rt::println!("[video] overlay: {} -> desligado; o video continua pelo software nesta sessao", if under { "UNDERRUN na exibicao" } else { "o plano nao aceitou a configuracao" });
            self.overlay_hide();
            self.ov_failed = true;
            crate::touch::save_text(OVERLAY_MARK_FILE, &format!("plano de video por hardware: FALHOU ({}) e foi desfeito; o video segue pelo software\n", if under { "underrun" } else { "configuracao recusada" }));
            return false;
        }
        crate::touch::save_text(OVERLAY_MARK_FILE, "plano de video por hardware: LIGADO sem underrun (NV12 no plano 2 + escalador)\n");
        fer_rt::println!("[video] overlay: LIGADO (o video vai da superficie NV12 direto para a tela, sem a CPU)");
        self.ov_flips += 1;
        true
    }

    /// C3.177: desliga o plano de video e devolve tudo como estava (plano 1 de volta a DDB inteira).
    pub fn overlay_hide(&mut self) {
        use gpucore::MmioW;
        let Some(ov) = self.ov.take() else { return };
        let mut now = || sys::time_ms() as u32;
        let _ = gpucore::wait_frame(&mut self.regs, 40, &mut now);
        for (r, v) in ov.disable() { self.regs.wr(r, v); }
        let _ = gpucore::wait_frame(&mut self.regs, 40, &mut now);
        for (r, v) in ov.restore() { self.regs.wr(r, v); }
        let _ = gpucore::wait_frame(&mut self.regs, 40, &mut now);
        self.ov_surf = 0;
    }

    /// C22.9: o contador de quadros anda (dá para prender o vídeo ao vblank)? Período do quadro em µs.
    pub fn vblank_ok(&self) -> bool { self.vsync_ok && !self.panel_off }
    pub fn frame_period_us(&self) -> u64 { if self.vs_period_us >= 4_000 { self.vs_period_us } else { 16_667 } }
    /// C22.9: leitura do contador de quadros (MMIO, ~1 µs).
    pub fn frame_count(&mut self) -> u32 { gpucore::frame_count(&mut self.regs) }
    /// C22.10: a linha do feixe agora e o contador de quadros, lidos juntos sem girar (~2 µs). `None` = sem feixe
    /// confiável (painel desligado, contador parado, `feixe=0`, ou a linha parou de andar).
    pub fn beam(&mut self) -> Option<(u32, u32)> {
        if !self.beam_on || !self.vblank_ok() { return None; }
        let line = gpucore::scanline(&mut self.regs)?;
        let count = gpucore::frame_count(&mut self.regs);
        let now = fer_rt::kernel_kit::system_time();
        if line == self.beam_last.0 && now.saturating_sub(self.beam_last.1) > 200 {
            self.beam_stuck = self.beam_stuck.saturating_add(1);
            if self.beam_stuck >= 3 && !self.beam_frozen { self.beam_frozen = true; fer_rt::println!("[video] Compasso: a linha do feixe (PIPEDSL) parou em {}; sigo pelo contador de quadros ate ela andar de novo", line); }
        } else if line != self.beam_last.0 {
            self.beam_stuck = 0;
            if self.beam_frozen { self.beam_frozen = false; fer_rt::println!("[video] Compasso: a linha do feixe voltou a andar"); }
        }
        if line != self.beam_last.0 || now.saturating_sub(self.beam_last.1) > 200 { self.beam_last = (line, now); }
        if self.beam_frozen || line >= 8191 { return None; }
        Some((line, count))
    }
    /// C22.10: linhas ativas e total da varredura (do transcoder EDP).
    pub fn v_timing(&mut self) -> Option<(u32, u32)> { gpucore::v_timing(&mut self.regs) }
    pub fn wait_vsync(&mut self) {
        if !self.vsync { return; }
        let now = fer_rt::kernel_kit::system_time();
        let p = self.vs_period_us;
        if p >= 4_000 && self.vs_last_us != 0 && now >= self.vs_last_us && now - self.vs_last_us < 1_000_000 {
            let next = self.vs_last_us + ((now - self.vs_last_us) / p + 1) * p;
            let wake = next.saturating_sub(1_500);
            if wake > now { fer_rt::kernel_kit::snooze_until(wake); }
        }
        if gpucore::wait_frame(&mut self.regs, 40, || sys::time_ms() as u32) { self.vs_fail = 0; self.vs_last_us = fer_rt::kernel_kit::system_time(); }
        else { self.vs_fail += 1; if self.vs_fail >= 3 { self.vsync = false; fer_rt::println!("[video] vsync desligado: o contador de quadros nao anda"); } }
    }
}
impl Drop for Hw {
    fn drop(&mut self) {
        // C3.173: painel desligado de verdade volta; resolucao trocada volta ao buffer do firmware (o kernel o conhece)
        self.overlay_hide();
        if self.panel_off { self.panel_off = false; if let Some(d) = self.drv.as_mut() { let _ = d.wake(&mut self.regs); } }
        if self.drv.as_ref().is_some_and(|d| d.active.is_some() && d.active != d.disc.fw.config.and_then(|c| d.disc.modes.iter().position(|m| (m.w, m.h) == c.src))) { self.mode_to_firmware(); }
        if let Some(off) = self.lights.take() { let mut now = || sys::time_ms() as u32; let _ = gpucore::panel::lights_on(&mut self.regs, &off, &mut now); }
        if self.last.is_some() { self.bl.restore(&mut self.regs); }
    }
}

pub struct Gpu {
    pub summary: String,
    pub log: Vec<String>,
    pub hw: Option<Hw>,
}

pub fn probe(fb: &FbDesc) -> Gpu {
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — diagnostico do video (Intel HD 615 8086:591E; leitura; so escreve o PWM da luz de fundo se video.cfg tiver brilho=1)", env!("CARGO_PKG_VERSION")));
    let done = |summary: String, mut log: Vec<String>| {
        log.push(format!("resultado: {}", summary));
        for l in &log { fer_rt::println!("[video] {}", l); }
        let mut text = String::new();
        for l in &log { text.push_str(l); text.push('\n'); }
        crate::touch::save_text("/downloads/gpu-diagnostico.txt", &text);
        Gpu { summary, log, hw: None }
    };
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { return done("sem CAP_PCI".into(), log); }
    let bdf = sys::pci_find(0x8086, 0x591E, 0);
    if bdf < 0 { return done(format!("GPU 8086:591E nao encontrada (errno {}); este aparelho/QEMU nao tem a HD 615", -bdf), log); }
    let bdf = bdf as u16;
    let c = |o: u16| sys::pci_cfg(bdf, o) as u32;
    let (id, cmd, cls, bar0, bar0h, bar2, bar2h, sub) = (c(0), c(4), c(8), c(0x10), c(0x14), c(0x18), c(0x1C), c(0x2C));
    let (gmch, bsm, asls) = (c(0x50), c(0x5C), c(0xFC));
    log.push(format!("PCI {:02x}:{:02x}.{} id {:08x} cmd/status {:08x} classe {:08x} subsis {:08x}", bdf >> 8, (bdf >> 3) & 31, bdf & 7, id, cmd, cls, sub));
    // C3.126: a decodificacao pela GPU vive no FerMedia Engine (processo media-svc), nao aqui: a GUI so le o estado de
    // exibicao. O VDBox (anel do VCS, GGTT, comandos MFX) e programado la, com autoteste e volta para o software.
    log.push("Decodificacao de video: FerMedia Engine (media-svc) — H.264 pelo VDBox/MFX da GPU, com autoteste e volta automatica para o software; VP8/VP9/HEVC detectados e roteados; AV1 por software. Veja as linhas [fermedia] da serial".into());
    log.push(format!("BAR0 (registradores+GGTT) {:08x}:{:08x}  BAR2 (abertura grafica) {:08x}:{:08x}  GMCH_CTL {:08x}  BSM (memoria roubada) {:08x}  ASLS {:08x}", bar0h, bar0, bar2h, bar2, gmch, bsm, asls));
    if cmd & 2 == 0 { return done("a GPU esta com a decodificacao de memoria DESLIGADA (cmd bit 1); nao mapeei a BAR0".into(), log); }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { return done(format!("mmio_map da BAR0 falhou (errno {})", -va), log); }
    // SEGURANCA: o kernel mapeou a BAR0 (16 MiB) em `va`; so ha leituras.
    let mut regs = Regs(unsafe { sys::MmioRegion::new(va as u64, gpucore::BAR0_LEN) });
    let mut rep = gpucore::probe(&mut regs, true);
    // C3.173: inicializacao real do driver de exibicao. Valida as BARs (so leitura da configuracao PCI), le o estado do
    // firmware, as capacidades DPCD e o EDID completo pelo AUX (I2C-over-AUX, com extensoes), confere o enlace e monta
    // a lista de modos. Nenhuma temporizacao, pipe, PLL, PWM ou luz de fundo e alterada aqui.
    let pci = gpucore::driver::PciInfo { bdf, id, cmd, class: cls, subsys: sub, bars: [bar0, bar0h, bar2, bar2h, c(0x20), c(0x24)], gmch, bsm, asls };
    let t_drv = sys::time_ms();
    let _ = cyc_per_us();
    let mut aux = gpucore::aux::Aux::port_a();
    let disc = gpucore::driver::discover(&mut regs, &mut aux, pci);
    for l in &disc.log { log.push(format!("driver: {}", l)); }
    log.push(format!("driver: inicializacao em {} ms (TSC {} ciclos/us)", sys::time_ms().saturating_sub(t_drv), cyc_per_us()));
    // C3.170: se a leitura completa do EDID falhar, tenta o leitor antigo (offset reenviado a cada 16 bytes), so leitura.
    let mut edid_now = || sys::time_ms() as u32;
    match &disc.panel {
        Some(p) => {
            if let Some(mode) = p.preferred() {
                crate::touch::save_text("/downloads/display-edid.txt", &format!("EDID_OK={}x{}\nrefresh_millihz={}\npixel_clock_khz={}\nphysical_mm={}x{}\npanel={}\nbpc={}\nextensions={}\n",
                    mode.h_active, mode.v_active, mode.refresh_millihz(), mode.clock_khz, p.width_mm, p.height_mm, p.label(), p.bpc.unwrap_or(0), p.extensions));
            }
        }
        None => match gpucore::panel::read_edid(&mut regs, &mut edid_now) {
            Ok(info) => {
                log.push(format!("EDID eDP (leitor C3.170): fabricante {:02x}-{:02x}-{:02x}, produto {:04x}, fisico {}x{} mm, extensoes {}", info.manufacturer[0], info.manufacturer[1], info.manufacturer[2], info.product_code, info.width_mm, info.height_mm, info.extensions));
                if let Some(mode) = info.preferred {
                    log.push(format!("EDID modo preferido: {}x{} @ {}.{:03} Hz, pixel clock {} kHz", mode.width, mode.height, mode.refresh_millihz / 1000, mode.refresh_millihz % 1000, mode.pixel_clock_khz));
                    crate::touch::save_text("/downloads/display-edid.txt", &format!("EDID_OK={}x{}\nrefresh_millihz={}\npixel_clock_khz={}\nphysical_mm={}x{}\n", mode.width, mode.height, mode.refresh_millihz, mode.pixel_clock_khz, info.width_mm, info.height_mm));
                }
            }
            Err(e) => log.push(format!("EDID eDP indisponivel: {} (mantendo modo GOP/GRUB sem alteracoes)", e)),
        },
    }
    let drv = Driver::new(disc, aux);
    crate::touch::save_text(REPORT_FILE, &drv.report());
    let cfg = crate::touch::load_text(CFG).unwrap_or_default();
    let has = |k: &str| cfg.lines().any(|l| l.trim() == k);
    // C3.120 (boot rapido): para saber se o contador de quadros anda basta ver UM quadro passar -- espera com teto curto
    // (40 ms; num painel de 60 Hz volta em <= ~17 ms). A medicao da taxa (dormir 250 ms e contar quadros) era uma espera
    // fixa em TODA partida; agora so roda se `/config/video.cfg` pedir `medir_taxa=1` (diagnostico). A taxa nominal
    // continua no relatorio, calculada pelo enlace eDP (M/N) sem esperar nada.
    let ticking = gpucore::wait_frame(&mut regs, 40, || sys::time_ms() as u32);
    if ticking && has("medir_taxa=1") {
        if let Some((frames, ms)) = gpucore::measure_refresh(&mut regs, |_| { let t = sys::time_ms(); sys::sleep_ms(250); (sys::time_ms().saturating_sub(t)) as u32 }) {
            rep.edp.measured_milli_hz = (frames as u64 * 1_000_000 / ms as u64) as u32;
        }
    }
    log.push(format!("contador de quadros 0x70040: {} (espera de no maximo 40 ms; medir a taxa: medir_taxa=1 em video.cfg)", if ticking { "anda" } else { "PARADO ou ilegivel" }));
    let bar2_base = if bar2 & 0x6 == 0x4 { (bar2 as u64 & !0xF) | (bar2h as u64) << 32 } else { bar2 as u64 & !0xF };
    log.push(format!("janela da abertura grafica mapeada pelo kernel para o Ring 3: {} MiB (0 = so o framebuffer)", fb.reserved >> 52));
    let fb_phys = fb.reserved & 0x000F_FFFF_FFFF_F000;
    let fbinfo = if fb_phys != 0 { Some((fb_phys, fb.width, fb.height, fb.pitch)) } else { None };
    for l in rep.lines(fbinfo, if bar2_base != 0 { Some(bar2_base) } else { None }) { log.push(l); }
    // C3.121: o plano 2 do pipe A serviria de plano de video NV12 por hardware; aqui so se LE o que falta (DDB, WM, escalador)
    for l in gpucore::overlay_preflight(&mut regs).lines() { log.push(l); }
    // Opt-in (`/config/video.cfg`): `brilho=1` (PWM da luz de fundo) e `vsync=1` (espera o quadro antes de copiar a imagem).
    let (want_bl, want_vs) = (has("brilho=1"), has("vsync=1"));
    let mut bl_on = false;
    if want_bl {
        if crate::touch::load_text(MARK_FILE).map_or(false, |t| t.starts_with(MARK)) {
            log.push("brilho por hardware: PULADO, a partida anterior travou ao aplicar; apague /downloads/video-brilho.txt para tentar de novo".into());
        } else if !rep.backlight.controllable() {
            log.push("brilho por hardware: nao disponivel, o PWM do PCH esta desligado ou sem periodo (a luz de fundo deve ser DPCD/EC); uso o escurecimento por software".into());
        } else {
            log.push(format!("brilho por hardware: LIGADO (PWM do PCH, periodo {}, ciclo original {}); o valor original e restaurado ao sair", rep.backlight.period, rep.backlight.duty));
            crate::touch::save_text(MARK_FILE, &format!("{} — se este texto nao mudar, a escrita travou)\n", MARK));
            bl_on = true;
        }
    } else {
        log.push("brilho por hardware: desligado (ligue em Configuracoes > Tela > Brilho e vsync por hardware)".into());
    }
    let vsync = want_vs && ticking;
    // C3.177: plano de video por hardware (opt-in). Se a partida anterior travou ligando-o, nao tenta (apague o arquivo)
    let ov_allowed = has("overlay=1") && ticking && !crate::touch::load_text(OVERLAY_MARK_FILE).is_some_and(|t| t.starts_with(OVERLAY_TRYING));
    if has("overlay=1") {
        log.push(if ov_allowed { "plano de video por hardware: PERMITIDO (overlay=1); liga com o primeiro video que couber".into() }
            else if !ticking { "plano de video por hardware: nao (o contador de quadros nao anda)".into() }
            else { "plano de video por hardware: PULADO, a partida anterior travou ligando-o; apague /downloads/video-overlay.txt para tentar de novo".into() });
    }
    let hz = if rep.edp.measured_milli_hz > 0 { rep.edp.measured_milli_hz } else { rep.edp.refresh_milli_hz };
    if want_vs && !vsync { log.push("vsync: nao ligado, o contador de quadros nao andou".into()); }
    else if vsync { log.push(format!("vsync: LIGADO (espera o contador de quadros 0x70040 antes de copiar a imagem; taxa {} {}.{:03} Hz)", if rep.edp.measured_milli_hz > 0 { "medida" } else { "nominal" }, hz / 1000, hz % 1000)); }
    else { log.push("vsync: desligado (ligue em Configuracoes > Tela > Brilho e vsync por hardware)".into()); }
    let mut g = done(rep.summary(), log);
    g.hw = Some(Hw { regs, bl: rep.backlight, bl_on, last: None, vsync_ok: ticking, vsync, vs_fail: 0, window: (fb.reserved >> 52) << 20, lights: None, drv: Some(drv), panel_off: false, panel_failed: false,
        vs_period_us: if hz > 0 { 1_000_000_000 / hz as u64 } else { 0 }, vs_last_us: 0,
        beam_on: ticking && !has("feixe=0"), beam_last: (u32::MAX, 0), beam_stuck: 0, beam_frozen: false,
        ov_allowed, ov: None, ov_surf: 0, ov_failed: false, ov_flips: 0 });
    g
}
