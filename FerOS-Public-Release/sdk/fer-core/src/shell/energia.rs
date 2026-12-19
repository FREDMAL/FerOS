//! C25: **bateria e energia** na interface.
//!
//! - o detalhe da bateria que a `acpi-svc` manda (saúde, ciclos, consumo, tensão), para Configurações → Bateria;
//! - o modo de energia (desempenho, equilibrado, economia), a economia automática abaixo de 20% e o desligamento do
//!   painel com a tela apagada, gravados em `/config/energia.cfg`;
//! - a dica de energia que a interface manda ao kernel (`SYS_POWER_HINT`): tela apagada, bateria, modo;
//! - o **testador da bateria** do Monitor: mede o consumo real enquanto roda (pela potência que a bateria informa e,
//!   sem ela, pela queda da carga), mais a potência do processador (RAPL) e as acordadas por segundo, e projeta quanto
//!   uma carga cheia dura nesse ritmo.
use super::*;

/// Igual ao `fer_rt::acpi_protocol::BatteryDetail` (o laço principal converte): capacidades em mWh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatteryDetail {
    pub pct: u8,
    /// 0 descarregando, 1 carregando, 2 carregada, 3 na tomada sem carregar.
    pub state: u8,
    pub ac: Option<bool>,
    pub critical: bool,
    pub count: u8,
    pub minutes: Option<u32>,
    pub volt_mv: u32,
    pub power_mw: Option<u32>,
    pub remaining_mwh: u32,
    pub full_mwh: u32,
    pub design_mwh: u32,
    pub design_mv: u32,
    pub cycles: Option<u32>,
}

impl BatteryDetail {
    pub fn discharging(&self) -> bool { self.state == 0 }
    pub fn health_pct(&self) -> Option<u32> {
        if self.design_mwh == 0 || self.full_mwh == 0 { return None; }
        Some(((self.full_mwh as u64 * 100 + self.design_mwh as u64 / 2) / self.design_mwh as u64).min(120) as u32)
    }
    pub fn state_label(&self) -> &'static str { ["Na bateria", "Carregando", "Carregada", "Na tomada (sem carregar)"][self.state.min(3) as usize] }
}

/// Como a saúde é chamada (as faixas usuais: acima de 80% a bateria ainda é considerada boa).
pub fn health_word(pct: u32) -> &'static str {
    match pct { 90.. => "ótima", 80..=89 => "boa", 65..=79 => "gasta", _ => "fraca: vale trocar" }
}

/// `1h05` / `45 min`.
pub fn hm(min: u32) -> String { if min >= 60 { format!("{} h {:02} min", min / 60, min % 60) } else { format!("{} min", min) } }
/// `5,2 W`.
pub fn watts(mw: u32) -> String { let d = (mw + 50) / 100; format!("{},{} W", d / 10, d % 10) }
/// `25,3 Wh`.
pub fn wh(mwh: u32) -> String { let d = (mwh + 50) / 100; format!("{},{} Wh", d / 10, d % 10) }

pub const PROFILE_NAMES: [&str; 3] = ["Equilibrado", "Desempenho", "Economia"];
/// Abaixo disto (%), na bateria, a economia automática liga o modo Economia.
pub const SAVER_AT_PCT: u8 = 20;

/// O que o usuário escolhe na página Bateria. `profile`: 0 equilibrado, 1 desempenho, 2 economia (os números da dica).
/// C26: `deep` = sono profundo com a tela bloqueada e apagada; `deep_wifi`/`deep_panel` = o que ele desliga.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerCfg { pub profile: u8, pub auto_saver: bool, pub panel_sleep: bool, pub deep: bool, pub deep_wifi: bool, pub deep_panel: bool }
impl Default for PowerCfg { fn default() -> PowerCfg { PowerCfg { profile: 0, auto_saver: true, panel_sleep: false, deep: true, deep_wifi: true, deep_panel: true } } }
impl PowerCfg {
    pub fn to_text(&self) -> String {
        format!("perfil={} auto={} painel={} sono={} sono_wifi={} sono_painel={}\n", self.profile, self.auto_saver as u8, self.panel_sleep as u8, self.deep as u8, self.deep_wifi as u8, self.deep_panel as u8)
    }
    pub fn parse(t: &str) -> Option<PowerCfg> {
        let mut c = PowerCfg::default();
        let mut any = false;
        for kv in t.split_whitespace() {
            let Some((k, v)) = kv.split_once('=') else { continue };
            let Ok(n) = v.parse::<u8>() else { continue };
            match k {
                "perfil" => { c.profile = n.min(2); any = true; }
                "auto" => { c.auto_saver = n != 0; any = true; }
                "painel" => { c.panel_sleep = n != 0; any = true; }
                "sono" => { c.deep = n != 0; any = true; }
                "sono_wifi" => { c.deep_wifi = n != 0; any = true; }
                "sono_painel" => { c.deep_panel = n != 0; any = true; }
                _ => {}
            }
        }
        any.then_some(c)
    }
}

/// Modo que vale agora: o escolhido, ou Economia se a automática pegou (na bateria, até 20%).
pub fn effective_profile(c: &PowerCfg, b: Option<&BatteryDetail>) -> u8 {
    if c.auto_saver && b.is_some_and(|b| b.discharging() && b.pct <= SAVER_AT_PCT) { 2 } else { c.profile.min(2) }
}

/// C26: com a tela bloqueada e apagada, depois de quanto tempo (s) o sono profundo começa; sem bloqueio, depois de 2 min.
pub const DEEP_AFTER_LOCKED_S: f32 = 30.0;
pub const DEEP_AFTER_UNLOCKED_S: f32 = 120.0;
/// C26: dormindo, com esta carga (%) ou menos o aparelho desliga do jeito certo.
pub const LOW_OFF_PCT: u8 = 3;
/// C26: por quanto tempo (s) seguido uma atualização ou carga de página segura o sono.
pub const WORK_HOLDS_SLEEP_S: f32 = 3600.0;

/// C26: o que o laço principal faz ao entrar e sair do sono profundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepEvent {
    /// Entrou: desligar o rádio Wi-Fi (`wifi`) e o painel com a varredura (`panel`).
    Enter { wifi: bool, panel: bool },
    /// Acordou: religar o que foi desligado.
    Exit,
}

/// C26: quanto o aparelho gastou dormindo (mostrado ao acordar e na página Bateria).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SleepResult { pub secs: u64, pub from_pct: u8, pub to_pct: u8, pub used_mwh: u32, pub avg_mw: u32 }
impl SleepResult {
    pub fn line(&self) -> String {
        let mut a = format!("Dormiu {} · {}% → {}%", hm((self.secs / 60) as u32), self.from_pct, self.to_pct);
        if self.avg_mw > 0 { a.push_str(&format!(" · média {}", watts(self.avg_mw))); }
        a
    }
    /// Quanto uma carga cheia duraria dormindo nesse ritmo (h).
    pub fn full_hours(&self, full_mwh: u32) -> Option<u32> { (self.avg_mw > 0 && full_mwh > 0).then(|| full_mwh / self.avg_mw) }
}

/// C26: o sono profundo. Puro (testado no host): entra com a tela apagada e bloqueada (30 s) ou só apagada (2 min),
/// nada tocando nem baixando; sai em qualquer acordada.
#[derive(Clone, Debug, Default)]
pub struct DeepSleep {
    since: Option<f32>,
    pub active: bool,
    start_unix: u64,
    start: Option<BatteryDetail>,
    pub last: Option<SleepResult>,
    pub events: Vec<SleepEvent>,
}
impl DeepSleep {
    /// Uma volta. `eligible`: tela apagada, sono ligado e nada de fundo; `locked`: tela de bloqueio.
    pub fn tick(&mut self, t: f32, unix: u64, eligible: bool, locked: bool, cfg: &PowerCfg, b: Option<&BatteryDetail>) -> Option<SleepResult> {
        if !eligible {
            self.since = None;
            if self.active { return Some(self.exit(unix, b)); }
            return None;
        }
        let since = *self.since.get_or_insert(t);
        let wait = if locked { DEEP_AFTER_LOCKED_S } else { DEEP_AFTER_UNLOCKED_S };
        if !self.active && t - since >= wait {
            self.active = true;
            self.start_unix = unix;
            self.start = b.copied();
            if self.events.len() < 8 { self.events.push(SleepEvent::Enter { wifi: cfg.deep_wifi, panel: cfg.deep_panel }); }
        }
        None
    }
    fn exit(&mut self, unix: u64, b: Option<&BatteryDetail>) -> SleepResult {
        self.active = false;
        if self.events.len() < 8 { self.events.push(SleepEvent::Exit); }
        let secs = unix.saturating_sub(self.start_unix);
        let mut r = SleepResult { secs, ..Default::default() };
        if let (Some(s), Some(e)) = (self.start, b) {
            r.from_pct = s.pct;
            r.to_pct = e.pct;
            // carregou no meio (tomada): o que sumiu da bateria não dá para medir
            if s.discharging() && e.discharging() && s.remaining_mwh >= e.remaining_mwh {
                r.used_mwh = s.remaining_mwh - e.remaining_mwh;
                if secs >= 60 { r.avg_mw = (r.used_mwh as u64 * 3600 / secs) as u32; }
            }
        }
        self.last = Some(r);
        r
    }
}

/// Medições do kernel para o Monitor (o laço principal lê `SYS_ENERGY` duas vezes e divide).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnergySample {
    /// Os contadores RAPL existem (Skylake/Kaby Lake).
    pub rapl: bool,
    pub pkg_mw: u32,
    pub cores_mw: u32,
    pub gfx_mw: u32,
    /// Saídas do repouso por segundo, somando todos os processadores.
    pub wakes_per_s: f32,
    pub epp: u32,
}

/// O que o Monitor mostra do testador.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestView {
    pub running: bool,
    pub elapsed_s: u32,
    pub start_pct: u8,
    pub now_pct: u8,
    pub used_mwh: u32,
    /// Potência média tirada da bateria (mW); 0 = ainda sem dado.
    pub avg_mw: u32,
    pub pkg_avg_mw: u32,
    pub wakes_avg: f32,
    /// Quanto duraria uma carga cheia nesse ritmo (min).
    pub full_runtime_min: Option<u32>,
    /// Quanto dura o que resta nesse ritmo (min).
    pub left_min: Option<u32>,
    /// De onde veio a medida: "potência da bateria" ou "queda da carga".
    pub source: &'static str,
    /// Aviso (carregador ligado, sem bateria...).
    pub note: String,
    /// Veredito em uma linha, depois de ao menos 2 min.
    pub verdict: String,
}

/// O testador: começa, amostra a cada segundo e para. Puro (testado no host).
#[derive(Clone, Debug, Default)]
pub struct BatteryTest {
    pub running: bool,
    t0: f32,
    last_t: f32,
    start: Option<BatteryDetail>,
    last: Option<BatteryDetail>,
    /// Energia integrada pela potência que a bateria informa (mWh) e o tempo coberto por ela (s).
    int_mwh: f64,
    int_s: f64,
    pkg_mwh: f64,
    pkg_s: f64,
    wakes_sum: f64,
    wakes_n: u32,
    charging_seen: bool,
    pub view: TestView,
}

impl BatteryTest {
    pub fn start(&mut self, t: f32, b: Option<&BatteryDetail>) {
        *self = BatteryTest { running: true, t0: t, last_t: t, start: b.copied(), last: b.copied(), ..Default::default() };
        self.refresh(t);
    }
    pub fn stop(&mut self, t: f32) { if self.running { self.refresh(t); self.running = false; self.view.running = false; } }

    /// Uma amostra (no máximo uma por segundo conta; o resto só atualiza o tempo).
    pub fn sample(&mut self, t: f32, b: Option<&BatteryDetail>, e: Option<&EnergySample>) {
        if !self.running { return; }
        let dt = (t - self.last_t) as f64;
        if dt < 0.9 { return; }
        self.last_t = t;
        if let Some(b) = b {
            if self.start.is_none() { self.start = Some(*b); }
            if !b.discharging() { self.charging_seen = true; }
            if b.discharging() { if let Some(p) = b.power_mw { self.int_mwh += p as f64 * dt / 3600.0; self.int_s += dt; } }
            self.last = Some(*b);
        }
        if let Some(e) = e {
            if e.rapl && e.pkg_mw > 0 { self.pkg_mwh += e.pkg_mw as f64 * dt / 3600.0; self.pkg_s += dt; }
            if e.wakes_per_s > 0.0 { self.wakes_sum += e.wakes_per_s as f64; self.wakes_n += 1; }
        }
        self.refresh(t);
    }

    fn refresh(&mut self, t: f32) {
        let el = (t - self.t0).max(0.0);
        let mut v = TestView { running: self.running, elapsed_s: el as u32, ..Default::default() };
        let (Some(s), Some(l)) = (self.start, self.last) else {
            v.note = "Sem leitura da bateria: o testador mede só o processador".into();
            v.pkg_avg_mw = if self.pkg_s > 0.0 { (self.pkg_mwh * 3600.0 / self.pkg_s) as u32 } else { 0 };
            v.wakes_avg = if self.wakes_n > 0 { (self.wakes_sum / self.wakes_n as f64) as f32 } else { 0.0 };
            self.view = v;
            return;
        };
        v.start_pct = s.pct;
        v.now_pct = l.pct;
        // potência: a integrada pela bateria, se cobriu a maior parte do tempo; senão a queda da carga (em mWh)
        let drop_mwh = s.remaining_mwh.saturating_sub(l.remaining_mwh) as f64;
        let (used, secs, src) = if self.int_s >= (el as f64 * 0.6).max(5.0) { (self.int_mwh, self.int_s, "potência que a bateria informa") }
            else if drop_mwh > 0.0 && el > 60.0 { (drop_mwh, el as f64, "queda da carga") } else { (self.int_mwh, self.int_s, "potência que a bateria informa") };
        v.used_mwh = used as u32;
        v.source = src;
        if secs >= 5.0 && used > 0.0 {
            let mw = used * 3600.0 / secs;
            v.avg_mw = mw as u32;
            if mw > 1.0 {
                if l.full_mwh > 0 { v.full_runtime_min = Some((l.full_mwh as f64 * 60.0 / mw) as u32); }
                v.left_min = Some((l.remaining_mwh as f64 * 60.0 / mw) as u32);
            }
        }
        v.pkg_avg_mw = if self.pkg_s > 0.0 { (self.pkg_mwh * 3600.0 / self.pkg_s) as u32 } else { 0 };
        v.wakes_avg = if self.wakes_n > 0 { (self.wakes_sum / self.wakes_n as f64) as f32 } else { 0.0 };
        if !l.discharging() { v.note = "Carregador ligado: tire da tomada para medir o consumo da bateria".into(); }
        else if self.charging_seen { v.note = "O carregador ficou ligado em parte do teste: a média pode estar baixa".into(); }
        if el >= 120.0 && v.avg_mw > 0 { v.verdict = verdict(v.avg_mw, v.wakes_avg); }
        self.view = v;
    }

    /// Relatório em texto (o laço principal grava em `/downloads/teste-bateria.txt`).
    pub fn report(&self, b: Option<&BatteryDetail>, cfg: &PowerCfg) -> String {
        let v = &self.view;
        let mut a = format!("Fer — testador da bateria\nduração: {}\nmodo de energia: {}\n", hm(v.elapsed_s / 60), PROFILE_NAMES[cfg.profile.min(2) as usize]);
        a.push_str(&format!("carga: {}% -> {}% · energia usada {} · medida por: {}\n", v.start_pct, v.now_pct, wh(v.used_mwh), if v.source.is_empty() { "—" } else { v.source }));
        if v.avg_mw > 0 { a.push_str(&format!("consumo médio: {}\n", watts(v.avg_mw))); }
        if let Some(m) = v.full_runtime_min { a.push_str(&format!("uma carga cheia duraria: {}\n", hm(m))); }
        if let Some(m) = v.left_min { a.push_str(&format!("o que resta duraria: {}\n", hm(m))); }
        if v.pkg_avg_mw > 0 { a.push_str(&format!("processador e gráficos (RAPL): {}\n", watts(v.pkg_avg_mw))); }
        if v.wakes_avg > 0.0 { a.push_str(&format!("acordadas dos processadores: {:.0} por segundo\n", v.wakes_avg)); }
        if let Some(b) = b {
            if let Some(h) = b.health_pct() { a.push_str(&format!("saúde da bateria: {}% ({})\n", h, health_word(h))); }
            if let Some(c) = b.cycles { a.push_str(&format!("ciclos de carga: {}\n", c)); }
        }
        if !v.note.is_empty() { a.push_str(&format!("aviso: {}\n", v.note)); }
        if !v.verdict.is_empty() { a.push_str(&format!("veredito: {}\n", v.verdict)); }
        a
    }
}

/// Veredito para o Surface Go (bateria de ~27 Wh): parado com a tela acesa, um sistema bem ajustado fica perto de 3–4 W.
pub fn verdict(avg_mw: u32, wakes: f32) -> String {
    let base = match avg_mw { 0..=4_000 => "consumo baixo: bom para uso leve", 4_001..=6_500 => "consumo moderado", 6_501..=9_000 => "consumo alto", _ => "consumo muito alto" };
    if wakes > 400.0 { format!("{}; os processadores acordam {:.0} vezes por segundo (algo está acordando o sistema sem parar)", base, wakes) } else { base.into() }
}

impl Shell {
    /// C25: o detalhe da bateria que a `acpi-svc` manda (o laço principal converte).
    pub fn set_battery_detail(&mut self, b: Option<BatteryDetail>) {
        if self.battery_detail != b {
            self.battery_detail = b;
            if self.foreground() == Some(AppId::Settings) && self.settings.page == super::settings::BATTERY_PAGE { self.dirty = true; }
        }
    }
    pub fn battery_detail(&self) -> Option<BatteryDetail> { self.battery_detail }
    /// C25: `modelo\tfabricante\tquímica`.
    pub fn set_battery_names(&mut self, t: &str) {
        let mut it = t.split('\t').map(|s| String::from(s.trim()));
        self.battery_names = (it.next().unwrap_or_default(), it.next().unwrap_or_default(), it.next().unwrap_or_default());
    }
    pub fn power_cfg(&self) -> PowerCfg { self.power_cfg }
    pub fn set_power_cfg(&mut self, c: PowerCfg) {
        let c = PowerCfg { profile: c.profile.min(2), ..c };
        if c != self.power_cfg { self.power_cfg = c; self.power_changed = true; self.dirty = true; }
    }
    /// `Some(cfg)` uma vez depois de o usuário mudar a energia (o laço principal grava e aplica o painel).
    pub fn take_power_change(&mut self) -> Option<PowerCfg> { if core::mem::take(&mut self.power_changed) { Some(self.power_cfg) } else { None } }
    /// Modo que vale agora (com a economia automática).
    pub fn power_profile(&self) -> u8 { effective_profile(&self.power_cfg, self.battery_detail.as_ref()) }
    /// C25: a dica de energia para o kernel (`SYS_POWER_HINT`). O laço principal manda quando muda.
    /// C26: com o bit do sono profundo enquanto ele dura.
    pub fn power_hint(&self) -> u32 {
        let on_battery = self.battery_detail.map_or(false, |b| b.discharging());
        fer_abi::energia::encode(self.screen_off, on_battery, self.power_profile() as u32) | if self.deep.active && self.screen_off { fer_abi::energia::H_DEEP_SLEEP } else { 0 }
    }
    /// C26: algo de fundo que o sono profundo não pode cortar (música, vídeo, download, pedidos de rede). O laço principal
    /// avisa a cada volta.
    pub fn set_background_busy(&mut self, busy: bool) { self.bg_busy = busy; }
    /// C26: o aparelho está no sono profundo (o laço principal dorme 1 s por volta).
    pub fn deep_sleeping(&self) -> bool { self.deep.active }
    /// C26: entrar ou sair do sono profundo (o laço principal desliga e religa o Wi-Fi e o painel).
    pub fn take_sleep_event(&mut self) -> Option<SleepEvent> { if self.deep.events.is_empty() { None } else { Some(self.deep.events.remove(0)) } }
    pub fn last_sleep(&self) -> Option<SleepResult> { self.deep.last }
    /// C26: o painel não religou depois do sono: o sono deixa de desligá-lo (só a luz de fundo apaga).
    pub fn panel_wake_failed(&mut self) {
        let c = PowerCfg { deep_panel: false, ..self.power_cfg };
        self.set_power_cfg(c);
        self.push_notice("Tela", "O painel demorou a religar depois do sono: daqui em diante o sono só apaga a luz de fundo");
    }
    /// C25: medições de energia do kernel (para o testador; chegam junto com as do Monitor).
    pub fn set_energy(&mut self, e: EnergySample) { self.energy = Some(e); }
    /// Testador do Monitor: liga e desliga (o botão do Monitor).
    pub fn battery_test_toggle(&mut self) {
        let t = self.time;
        if self.bat_test.running {
            self.bat_test.stop(t);
            self.bat_report = Some(self.bat_test.report(self.battery_detail.as_ref(), &self.power_cfg));
            self.say("Teste da bateria parado: o resultado está em Downloads/teste-bateria.txt".into());
        } else {
            self.bat_test.start(t, self.battery_detail.as_ref());
            self.say("Testador da bateria ligado: use o aparelho normalmente; o Monitor mostra o consumo".into());
        }
        self.perf.bat = self.bat_test.view.clone();
        self.dirty = true;
    }
    pub fn battery_test_running(&self) -> bool { self.bat_test.running }
    /// C26: linhas novas do registro dos sonos (o laço principal acrescenta em `/downloads/sono.txt`).
    pub fn take_sleep_log(&mut self) -> Option<String> { if self.sleep_log.is_empty() { None } else { Some(core::mem::take(&mut self.sleep_log)) } }
    /// O relatório do teste que acabou de parar (o laço principal grava em `/downloads/teste-bateria.txt`).
    pub fn take_battery_report(&mut self) -> Option<String> { self.bat_report.take() }
    /// Uma volta: amostra o testador (no máximo uma vez por segundo).
    pub(super) fn energy_tick(&mut self) {
        // C26: sono profundo
        // uma atualização baixando ou o navegador carregando também seguram o sono (ele desliga o Wi-Fi), mas no máximo
        // 1 h seguida: um pedido travado não pode deixar o aparelho acordado a noite inteira
        let work = self.installer_working() || self.net_busy();
        let since = if work { Some(*self.work_since.get_or_insert(self.time)) } else { self.work_since = None; None };
        let work_holds = since.is_some_and(|t0| self.time - t0 < WORK_HOLDS_SLEEP_S);
        let eligible = self.screen_off && self.power_cfg.deep && !self.bg_busy && !self.video.playing && !self.app_mode && !work_holds;
        let locked = self.screen == Screen::Lock;
        let (t, unix, cfg, b) = (self.time, self.unix_now, self.power_cfg, self.battery_detail);
        if let Some(r) = self.deep.tick(t, unix, eligible, locked, &cfg, b.as_ref()) {
            // só vale contar sonos de verdade (10 min ou mais)
            if r.secs >= 600 {
                let mut body = r.line();
                if let Some(h) = b.and_then(|b| r.full_hours(b.full_mwh)) { body.push_str(&format!(" · uma carga cheia duraria ~{} h dormindo", h)); }
                self.push_notice("Bateria", &body);
                if self.sleep_log.len() < 4096 { self.sleep_log.push_str(&format!("{}\n", body)); }
            }
        }
        // C26: dormindo com a bateria no fim: desliga do jeito certo (grava o que falta) antes que ela acabe de vez
        if self.deep.active && !self.low_off_done && b.is_some_and(|b| b.discharging() && b.pct <= LOW_OFF_PCT) {
            self.low_off_done = true;
            self.push_notice("Bateria", &format!("Desligado com {}% para não perder nada", b.map_or(0, |b| b.pct)));
            self.qs.action = Some(PowerAction::Shutdown);
        }
        if !self.bat_test.running { return; }
        let (t, b, e) = (self.time, self.battery_detail, self.energy);
        self.bat_test.sample(t, b.as_ref(), e.as_ref());
        if self.bat_test.view != self.perf.bat {
            self.perf.bat = self.bat_test.view.clone();
            if self.foreground() == Some(AppId::Tasks) && !self.screen_off { self.dirty = true; }
        }
        // a cada 5 min o relatório parcial vai para o disco (o teste pode durar horas e a bateria acabar no meio)
        let el = self.bat_test.view.elapsed_s;
        if el >= 300 && el / 300 != self.bat_saved_at / 300 { self.bat_saved_at = el; self.bat_report = Some(self.bat_test.report(self.battery_detail.as_ref(), &self.power_cfg)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bat(pct: u8, rem: u32, power: Option<u32>, state: u8) -> BatteryDetail {
        BatteryDetail { pct, state, ac: Some(state != 0), count: 1, power_mw: power, remaining_mwh: rem, full_mwh: 25_300, design_mwh: 27_500, design_mv: 7_660, cycles: Some(142), volt_mv: 7_900, ..Default::default() }
    }

    #[test]
    fn c26_sono_profundo_entra_depois_de_30_s_bloqueado_sai_ao_acordar_e_mede_o_gasto() {
        let cfg = PowerCfg::default();
        let mut d = DeepSleep::default();
        let b0 = bat(64, 16_200, None, 0);
        // tela apagada e bloqueada: 29 s ainda não
        for s in 0..30 { assert!(d.tick(s as f32, 1_000 + s, true, true, &cfg, Some(&b0)).is_none()); }
        assert!(!d.active);
        d.tick(30.5, 1_030, true, true, &cfg, Some(&b0));
        assert!(d.active);
        assert_eq!(d.events, [SleepEvent::Enter { wifi: true, panel: true }]);
        // 8 h depois, 1,2 Wh a menos: acorda
        let b1 = bat(59, 15_000, None, 0);
        let r = d.tick(28_830.0, 1_030 + 8 * 3600, false, true, &cfg, Some(&b1)).expect("acordou");
        assert!(!d.active && d.events.last() == Some(&SleepEvent::Exit));
        assert_eq!((r.secs, r.from_pct, r.to_pct, r.used_mwh, r.avg_mw), (8 * 3600, 64, 59, 1_200, 150));
        assert_eq!(r.line(), "Dormiu 8 h 00 min · 64% → 59% · média 0,2 W");
        assert_eq!(r.full_hours(25_300), Some(168));
        // sem bloqueio, só depois de 2 min; tocando/baixando (inelegível), nunca
        let mut e = DeepSleep::default();
        e.tick(0.0, 0, true, false, &cfg, None);
        e.tick(119.0, 119, true, false, &cfg, None);
        assert!(!e.active);
        e.tick(121.0, 121, true, false, &cfg, None);
        assert!(e.active);
        // carregando no meio: tempo sim, gasto não
        let mut f = DeepSleep::default();
        f.tick(0.0, 0, true, true, &cfg, Some(&b0));
        f.tick(31.0, 31, true, true, &cfg, Some(&b0));
        let r = f.tick(4_000.0, 4_000, false, true, &cfg, Some(&bat(80, 20_000, None, 1))).unwrap();
        assert_eq!((r.used_mwh, r.avg_mw), (0, 0));
        // configuração nova ida e volta (e a antiga, sem os campos do sono, vale com o sono ligado)
        let c = PowerCfg { deep: false, deep_wifi: false, deep_panel: true, ..cfg };
        assert_eq!(PowerCfg::parse(&c.to_text()), Some(c));
        assert!(PowerCfg::parse("perfil=0 auto=1 painel=0").unwrap().deep);
    }

    #[test]
    fn c25_config_de_energia_ida_e_volta_e_economia_automatica() {
        let c = PowerCfg { profile: 1, auto_saver: false, panel_sleep: true, ..Default::default() };
        assert_eq!(PowerCfg::parse(&c.to_text()), Some(c));
        assert_eq!(PowerCfg::parse("lixo"), None);
        assert_eq!(PowerCfg::parse("perfil=9").unwrap().profile, 2);
        let d = PowerCfg::default();
        assert_eq!(effective_profile(&d, Some(&bat(19, 5_000, None, 0))), 2, "na bateria, abaixo de 20%: economia");
        assert_eq!(effective_profile(&d, Some(&bat(19, 5_000, None, 1))), 0, "carregando: o escolhido");
        assert_eq!(effective_profile(&PowerCfg { auto_saver: false, ..d }, Some(&bat(5, 1_000, None, 0))), 0);
        assert_eq!(effective_profile(&PowerCfg { profile: 1, ..d }, None), 1);
    }

    #[test]
    fn c25_testador_integra_a_potencia_e_projeta_a_duracao() {
        let mut t = BatteryTest::default();
        t.start(0.0, Some(&bat(80, 20_240, Some(5_000), 0)));
        let e = EnergySample { rapl: true, pkg_mw: 1_800, wakes_per_s: 150.0, ..Default::default() };
        for s in 1..=600 {
            let rem = 20_240 - (s as u32 * 5_000 / 3600);
            t.sample(s as f32, Some(&bat(80 - (s / 300) as u8, rem, Some(5_000), 0)), Some(&e));
        }
        let v = &t.view;
        assert_eq!(v.elapsed_s, 600);
        assert!((v.avg_mw as i32 - 5_000).abs() < 30, "{}", v.avg_mw);
        assert!((v.used_mwh as i32 - 833).abs() < 5, "10 min a 5 W = 833 mWh, deu {}", v.used_mwh);
        assert_eq!(v.full_runtime_min, Some(25_300 * 60 / 5_000), "25,3 Wh a 5 W = 5 h 03");
        assert_eq!(v.source, "potência que a bateria informa");
        assert_eq!(v.pkg_avg_mw, 1_800);
        assert!((v.wakes_avg - 150.0).abs() < 0.1);
        assert_eq!(v.verdict, "consumo moderado");
        let r = t.report(Some(&bat(78, 19_400, Some(5_000), 0)), &PowerCfg::default());
        for k in ["consumo médio: 5,0 W", "uma carga cheia duraria: 5 h 03 min", "saúde da bateria: 92% (ótima)", "ciclos de carga: 142"] { assert!(r.contains(k), "{k}\n{r}"); }
    }

    #[test]
    fn c25_sem_potencia_mede_pela_queda_da_carga_e_avisa_o_carregador() {
        let mut t = BatteryTest::default();
        t.start(0.0, Some(&bat(80, 20_000, None, 0)));
        for s in 1..=900 { t.sample(s as f32, Some(&bat(79, 20_000 - s as u32 * 2, None, 0)), None); }
        assert_eq!(t.view.source, "queda da carga");
        assert!((t.view.avg_mw as i32 - 7_200).abs() < 50, "1800 mWh em 15 min = 7,2 W, deu {}", t.view.avg_mw);
        t.sample(901.0, Some(&bat(79, 18_200, None, 1)), None);
        assert!(t.view.note.contains("Carregador ligado"));
        t.stop(902.0);
        assert!(!t.view.running);
        // sem bateria: só o processador
        let mut u = BatteryTest::default();
        u.start(0.0, None);
        u.sample(1.0, None, Some(&EnergySample { rapl: true, pkg_mw: 2_000, wakes_per_s: 90.0, ..Default::default() }));
        assert!(u.view.note.contains("Sem leitura"));
        assert_eq!(u.view.pkg_avg_mw, 2_000);
    }

    #[test]
    fn c25_textos_de_potencia_energia_e_saude() {
        assert_eq!(watts(5_240), "5,2 W");
        assert_eq!(watts(980), "1,0 W");
        assert_eq!(wh(25_300), "25,3 Wh");
        assert_eq!(hm(303), "5 h 03 min");
        assert_eq!(hm(45), "45 min");
        assert_eq!(health_word(92), "ótima");
        assert_eq!(health_word(70), "gasta");
        assert!(verdict(12_000, 900.0).contains("acordam 900 vezes"));
    }
}
