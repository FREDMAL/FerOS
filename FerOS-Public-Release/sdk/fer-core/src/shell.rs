//! O shell Fer (fase 1 no Fer): tela de bloqueio, home com grade de apps, busca,
//! barra de status e cursor. Puro: entra ponteiro/teclado/tempo, sai um canvas ARGB.
//!
//! Visual e gestos seguem o shell original (MeeGo Harmattan × Phosh); o que depende de
//! recursos que o Fer ainda nao tem (Wi-Fi, audio, apps de verdade) NAO e desenhado:
//! nada de bateria, sinal ou Wi-Fi falsos na barra de status.
use crate::anim::*;
use crate::calendar::{self, fold, Civil, WD_ABBR, WEEKDAYS};
#[allow(unused_imports)] // em testes (com std) os metodos inerentes ja existem
use crate::fmath::F32Ext;
use crate::gfx::*;
use crate::icons::*;
use crate::keymap::{Key, KeyMap};
use crate::sound::Sound;
use crate::wallpaper;
use alloc::{format, string::String, vec::Vec};
use hashbrown::HashMap;

mod browser;
mod files;
mod perf;
mod somui;
pub use somui::VOL_BOOST_MAX;
mod qs;
mod clock;
mod music;
mod settings;
mod stylekit;
use stylekit::{ferstyle_toggle, rainbow_line, round_button, style_slider, window_buttons_preview};
mod text;
mod photos;
mod win;
mod wifi;
mod osk;
mod video;
mod vids;
mod webremote;
mod webapp;
mod filesremote;
mod filesapp;
mod mediaremote;
mod photosapp;
mod vidsapp;
mod installer;
/// C20: Calculadora.
mod calc;
/// C25: bateria, modo de energia, dica ao kernel e o testador do Monitor.
mod energia;
pub use energia::{BatteryDetail, PowerCfg, EnergySample, SleepEvent, SleepResult, TestView as BatteryTestView};
pub use installer::{BgProgress, BootInfo, ScanTask, InstallerHost, InstallerUi, NET_ID_BASE as INSTALLER_NET_ID_BASE};
/// C17: a biblioteca do Instalador (o laço principal monta os discos e a mídia com os mesmos tipos).
pub use fer_install;
pub use webapp::WebApp;
pub use filesapp::FilesApp;
pub use mediaremote::RemoteApp;
pub use photosapp::PhotosApp;
pub use vidsapp::VidsApp;
pub use webremote::RemoteState;
pub use vids::{VidMeta, POSTER_H, POSTER_W};
pub use wifi::{WifiInfo, WifiRequest};
pub use video::{VideoCmd, VideoInfo, is_video_name};

/// C3.173: um modo de video oferecido pelo driver Intel (Configurações → Tela → Resolução).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayMode {
    pub w: u32,
    pub h: u32,
    /// Texto curto do botão, ex. "59,98 Hz".
    pub tag: String,
    pub native: bool,
    /// Exige modeset completo (outra temporização do painel).
    pub modeset: bool,
}
#[cfg(test)]
mod feel;
pub use qs::PowerAction;
pub use perf::{PerfData, BootMapRegion, BootMapAudit, extra_lines as perf_extra_lines, advise as perf_advise};
pub use files::FsEntry;
pub use browser::{NetInfo, NetRequest};
pub use settings::SysInfo;
pub use text::{is_text_name, MAX_TEXT};
pub use files::THUMB_SIDE;
pub use photos::{is_image_name, cover as cover_image, PhotoData, PhotoReq};
pub use music::{analyze_wav, is_audio_name, MusicTrack, PEAKS as MUSIC_PEAKS};
use qs::QsState;
use files::FilesState;
use browser::BrowserState;
use settings::SettingsState;
use text::TextState;
use photos::PhotoState;
use music::MusicState;
use win::WinState;

pub const TEXT: Color = rgb(0xf2, 0xf2, 0xf6);
pub const DIM: Color = rgb(0x8c, 0x8c, 0x98);
pub const ACCENT: Color = rgb(0x2f, 0x8c, 0xff);

/// Bateria para o icone da barra de status.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BatteryInfo { pub pct: u8, pub charging: bool }

impl BatteryInfo {
    /// Quantos dos 4 segmentos acendem (0 = vazia).
    pub fn segments(&self) -> u8 { if self.pct == 0 { 0 } else { ((self.pct as u16 + 24) / 25).min(4) as u8 } }
    /// Vermelho (<= 25 %) e fora da tomada: o icone pisca.
    pub fn blinking(&self) -> bool { self.pct <= 25 && !self.charging }
    /// Alpha de cada um dos 4 segmentos na animacao de carga (`phase` em 0..1, ciclo de ~1,6 s).
    /// Abaixo de 100 %: os acesos ficam fixos e o proximo segmento vai enchendo. Com os 4 cheios: uma onda de brilho passa da esquerda para a direita.
    pub fn charge_alpha(&self, phase: f32) -> [f32; 4] {
        let segs = self.segments() as usize;
        let mut a = [0.0f32; 4];
        if !self.charging { for (i, v) in a.iter_mut().enumerate() { *v = if i < segs { 1.0 } else { 0.0 }; } return a; }
        if segs < 4 {
            for (i, v) in a.iter_mut().enumerate() { *v = if i < segs { 1.0 } else if i == segs { phase.clamp(0.0, 1.0) } else { 0.0 }; }
        } else {
            let pos = phase * 5.5 - 0.75;
            for (i, v) in a.iter_mut().enumerate() { *v = 0.5 + 0.5 * (1.0 - (i as f32 - pos).abs() / 1.3).clamp(0.0, 1.0); }
        }
        a
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Lock,
    Home,
}

#[derive(Clone, Copy)]
enum Drag {
    /// Arrasto vertical na tela de bloqueio (y inicial).
    Lock { y0: f32 },
    /// Rolagem da grade (y inicial, rolagem inicial); `moved` vira true apos passar do limiar de toque.
    Grid { y0: f32, s0: f32, moved: bool },
    /// Puxar de cima (a partir da barra de status) para abrir o painel de ajustes rapidos.
    Top { y0: f32 },
    /// Toque ou arrasto dentro do painel de ajustes (`moved` depois do limiar de toque).
    Qs { y0: f32, moved: bool },
    /// Arrastando o controle de brilho.
    Slider,
    /// Arrastando o controle de volume do painel de ajustes.
    VolSlider,
    /// Pressionando algo no menu de energia (a acao e decidida ao soltar).
    PowerTap,
    /// Dentro de um app: 0 = voltar (minimizar), 1 = fechar (decidido ao soltar).
    AppBtn(u8),
    /// Arrinha de baixo: puxar para cima minimiza.
    AppEdge { y0: f32 },
    /// Toque no corpo do app.
    AppBody,
    /// Deslize horizontal entre janelas abertas, acompanhando o dedo.
    AppSwipe { x0: f32 },
    /// Arrastando o controle de brilho dentro de Configurações.
    AppSlider,
    /// Rolagem vertical por gesto dentro de Configurações.
    AppSettingsScroll,
    /// Arrastando o volume dentro do app Musica.
    AppVol,
    /// Deslizando entre as abas da tela inicial.
    Pane { x0: f32, p0: f32 },
    /// Toque nas abas Hoje/abertos (cartoes); vira `Pane` se andar para os lados. C3.122: na aba de abertos, andar na
    /// vertical rola a lista (`vert`), a partir da rolagem `s0` do momento do toque.
    Cards { x0: f32, y0: f32, moved: bool, s0: f32, vert: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalAppSurface { pub pid: u32, pub title: String, pub width: usize, pub height: usize, pub pixels: Vec<u32>, pub fullscreen: bool }

pub const MAX_EXTERNAL_APP_WINDOWS: usize = 4;
/// C22.9: uma janela saindo que já encolheu abaixo disto não engole mais o toque na home.
const HOME_TAP_SHRINK: f32 = 0.35;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApp {
    pub path: String,
    pub name: String,
    pub icon: String,
    pub version: String,
    pub running: bool,
    pub runtime_title: Option<String>,
}

pub struct Shell {
    pub w: usize,
    pub h: usize,
    u: f32,
    fonts: Fonts,
    cv: Canvas,
    wall: Canvas,
    /// Foto escolhida como papel de parede (original reduzido), para refazer o recorte se a tela mudar de tamanho/rotação.
    wall_src: Option<Canvas>,
    time: f32,
    civil: Civil,
    screen: Screen,
    lock: Spring,
    enter_t: f32,
    /// 0 = gaveta aberta; 1 = gaveta recolhida para baixo.
    apps_drawer: f32,
    apps_drawer_target: f32,
    /// Segundos desde que a gaveta foi aberta sem iniciar um aplicativo.
    apps_drawer_wait: f32,
    debug: Vec<String>,
    perf: PerfData,
    lock_dbg: String,
    ptr: (f32, f32),
    cursor_visible: bool,
    down: bool,
    drag: Option<Drag>,
    pressed: Option<AppId>,
    keys: KeyMap,
    search: String,
    search_focus: bool,
    scroll: Spring,
    /// Velocidade da rolagem da grade (px/s): arremesso com atrito e mola nas bordas, como no Fer original.
    scroll_v: f32,
    max_scroll: f32,
    toast: Option<(String, f32)>,
    sprites: HashMap<(AppId, u32, u32), Sprite>,
    /// C32: o estilo mudou e os apps separados ainda não sabem.
    style_changed: bool,
    hit_icons: Vec<(Rect, AppId)>,
    installed_apps: Vec<InstalledApp>,
    /// C17: app Instalador (instalar no modo live, atualizar com slots A/B).
    pub(super) installer: installer::InstallerUi,
    external_app_surfaces: Vec<ExternalAppSurface>,
    /// C3.184: este shell roda dentro de um app em processo próprio (o navegador) e o que ele pediu do teclado de toque.
    pub(super) app_mode: bool,
    pub(super) app_osk: Option<bool>,
    external_app_capture: Option<u32>,
    /// C30: apps que saíram da tela cheia pela tecla Super (o laço manda o tamanho novo).
    ext_mode_changes: Vec<u32>,
    app_launch_request: Option<String>,
    hit_search: Option<Rect>,
    dirty: bool,
    /// C22.9: só estas áreas precisam ser redesenhadas (ex.: o ícone da bateria carregando); `dirty` = tela inteira.
    /// C22.10: várias áreas (antes um retângulo só: a bateria em cima e a barra do vídeo embaixo viravam a tela inteira).
    dirty_rects: Vec<Rect>,
    /// C24: há painel de toque (o "Nunca apagar" vira 10 min; ver `idle_limit`).
    touch_guard: bool,
    /// Área do último `render` (pixels; `None` = tela inteira) e quantos quadros parciais/inteiros desde o boot.
    last_damage: Option<(i32, i32, i32, i32)>,
    /// C22.10: as passadas do último `render` parcial (retângulos `(x0, y0, x1, y1)` planejados pelo custo).
    last_rects: Vec<(i32, i32, i32, i32)>,
    /// C22.10: custo de uma passada de desenho (µs) e por Mpx (µs), aprendidos pelo Compasso (planejam as passadas).
    damage_costs: (f32, f32),
    /// C22.10: quanto o relógio das animações (`time`) está à frente do tempo real (s): o quadro é calculado para o
    /// instante em que aparece; a entrada (rastro do dedo) continua no tempo real.
    clock_lead: f32,
    /// C24 (N2½): esta volta produz um quadro do Compasso (o `requestAnimationFrame` das páginas roda só nelas).
    frame_planned: bool,
    pub frames_partial: u64,
    pub frames_full: u64,
    /// Onde o toque atual comecou.
    start: (f32, f32),
    /// Tamanho FISICO da tela (w,h mudam com a rotacao).
    phys: (usize, usize),
    /// Resolucao: escolha atual, o que o sistema sabe da tela/memoria e pedido pendente (o laco principal aplica).
    pub(super) disp_cfg: crate::display::DisplayCfg,
    pub(super) disp_env: crate::display::DisplayEnv,
    disp_req: Option<crate::display::DisplayCfg>,
    qs: QsState,
    win: WinState,
    settings: SettingsState,
    files: FilesState,
    text: TextState,
    music: MusicState,
    photos: PhotoState,
    vids: vids::VidsState,
    browser: BrowserState,
    /// Deslocamento horizontal da aba de apps durante o deslize (0 = parada no meio).
    ox: f32,
    /// Ultimas amostras do dedo (tempo, x, y) para medir a velocidade e reconhecer um 'flick'.
    trail: Vec<(f32, f32, f32)>,
    wall_idx: usize,
    wall_changed: bool,
    /// Segundos sem nenhuma entrada (toque, mouse, tecla).
    idle: f32,
    /// C18: quando chegou a ultima entrada (toque, tecla, mouse), em segundos de `time`: a atualizacao em segundo plano
    /// so mexe no disco com a pessoa parada.
    pub(super) input_t: f32,
    lock_cfg: LockCfg,
    lock_changed: bool,
    /// Há quanto tempo a tela está apagada (para o bloqueio com atraso).
    off_t: f32,
    notices: Vec<Notice>,
    /// Tela apagada por inatividade (so por software: o painel continua aceso; veja docs/legacy/SURFACE-GO.md).
    screen_off: bool,
    /// O toque que acordou a tela nao aciona nada (so acorda).
    swallow: bool,
    /// Teclado na tela (ícone na barra da janela).
    osk: osk::Osk,
    video: video::VideoState,
    woke_t: f32,
    last_pwr: f32,
    /// C3.132: quando o botao de energia apagou a tela (para engolir o eco da mesma pressao).
    pwr_off_t: f32,
    /// C3.132: de onde veio o ultimo evento de energia (0 tecla, 1 ACPI, 2 duplicata ja descartada).
    last_pwr_src: u8,
    /// HUD de volume no topo (Fer original): segundos restantes e entrada/saida
    vol_hud_t: f32,
    vol_hud: Spring,
    /// tela apagada: instante e posicao do ultimo toque (2 toques seguidos acordam)
    off_tap: (f32, f32, f32),
    pwr_count: u8,
    battery: Option<BatteryInfo>,
    /// C25: detalhe da bateria, nomes (modelo, fabricante, química), escolhas de energia, medições do kernel e o testador.
    battery_detail: Option<energia::BatteryDetail>,
    battery_names: (String, String, String),
    power_cfg: energia::PowerCfg,
    power_changed: bool,
    energy: Option<energia::EnergySample>,
    bat_test: energia::BatteryTest,
    bat_report: Option<String>,
    bat_saved_at: u32,
    /// C26: sono profundo, o que de fundo o impede, a hora real (s desde 1970) e o registro dos sonos.
    deep: energia::DeepSleep,
    bg_busy: bool,
    work_since: Option<f32>,
    low_off_done: bool,
    unix_now: u64,
    sleep_log: String,
    blink_drawn: bool,
    charge_drawn: u32,
    alarm_on: bool,
    calc: calc::CalcState,
    wifi2: bool,
    wifi_ce_preflight: bool,
    wifi_rom_reset: bool,
    wifi_rom_diag: bool,
    wifi_c345_diag: bool,
    wifi_c346_profile: bool,
    wifi_c347_dma_plan: bool,
    wifi_c348_dma_alloc: bool,
    wifi_c349_dma_prepare: bool,
    wifi_c350_cache_test: bool,
    wifi_c351_sync_test: bool,
    wifi_c352_bmi_preflight: bool,
    wifi_c353_dmar_audit: bool,
    wifi_c354_full_safe_suite: bool,
    wifi_c356_dmar_scopes: bool,
    wifi_c357_pci_topology: bool,
    wifi_c359_dmar_path: bool,
    wifi_c360_dmar_units: bool,
    wifi_c361_iommu_preflight: bool,
    wifi_c363_iommu_tables: bool,
    wifi_c364_iommu_audit: bool,
    wifi_c366_rmrr_detail: bool,
    wifi_c367_scope_correlation: bool,
    wifi_c368_dma_policy: bool,
    wifi_c369_context_plan: bool,
    wifi_c370_pci_policy_audit: bool,
    wifi_c371_global_pci_audit: bool,
    wifi_c385_vtd_dma_audit: bool,
    wifi_c386_pci_isolation_audit: bool,
    wifi_c387_dmar_scope_classification: bool,
    wifi_c388_dma_isolation_eligibility: bool,
    wifi_c389_root_context_plan: bool,
    /// C3.173: modos de video oferecidos pelo driver Intel (vazio = sem driver), o ativo, a linha de informacao do painel
    /// e os pedidos do usuario (troca de modo; modeset completo).
    disp_modes: Vec<DisplayMode>,
    disp_mode_active: Option<usize>,
    disp_info: String,
    mode_req: Option<usize>,
    modeset_req: bool,
    /// O cartão do modeset foi tocado uma vez (o segundo toque seguido confirma).
    modeset_armed: bool,
    /// Volume do sistema (0..1). Sem driver de som ainda: so o valor e a interface existem.
    volume: f32,
    /// C27.5: som envolvente, volume acima de 100 % e o aviso.
    som_ui: somui::SomUi,
    /// Sons pedidos pela interface desde a ultima chamada de `take_sounds` (o laco principal toca).
    sfx: Vec<Sound>,
    /// ultimo volume que soou um "tique" ao arrastar a barra (-1 = nenhum)
    tick_vol: f32,
}

/// Atraso para apagar a tela por inatividade: (rótulo, segundos; 0 = nunca).
pub const BLANK_OPTS: [(&str, f32); 10] = [("1 minuto", 60.0), ("2 minutos", 120.0), ("3 minutos", 180.0), ("4 minutos", 240.0), ("5 minutos", 300.0),
    ("8 minutos", 480.0), ("10 minutos", 600.0), ("12 minutos", 720.0), ("15 minutos", 900.0), ("Nunca", 0.0)];
/// Atraso entre a tela apagar e o bloqueio automático: (rótulo, segundos).
/// C24: com um app na frente ou música tocando, a tela espera pelo menos isto (s) antes de apagar.
pub const APP_IDLE_S: f32 = 300.0;
/// C24: com "Nunca" e painel de toque, a tela apaga (e bloqueia) depois disto (s) parada.
pub const TOUCH_GUARD_S: f32 = 600.0;
pub const LOCK_DELAY_OPTS: [(&str, f32); 8] = [("Ao desligar a tela", 0.0), ("30 segundos", 30.0), ("1 minuto", 60.0), ("2 minutos", 120.0),
    ("3 minutos", 180.0), ("5 minutos", 300.0), ("30 minutos", 1800.0), ("1 hora", 3600.0)];

/// Ajustes da **tela de bloqueio** (Configurações → Privacidade e segurança). Salvos pelo laço principal em
/// `/config/sleep.cfg` (`LockCfg::to_text`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockCfg {
    /// Índice em `BLANK_OPTS`.
    pub blank: usize,
    /// Bloqueia depois que a tela apaga.
    pub auto_lock: bool,
    /// Índice em `LOCK_DELAY_OPTS`.
    pub delay: usize,
    /// Mostra a música tocando e as notificações recentes na tela de bloqueio.
    pub notif: bool,
}
impl Default for LockCfg { fn default() -> LockCfg { LockCfg { blank: 1, auto_lock: true, delay: 0, notif: true } } }
impl LockCfg {
    pub fn to_text(&self) -> String { format!("blank={} lock={} delay={} notif={}\n", self.blank, self.auto_lock as u8, self.delay, self.notif as u8) }
    /// Lê o arquivo; aceita também o formato antigo (só o índice da "suspensão": 30 s, 1, 2, 5 min, nunca).
    pub fn parse(t: &str) -> Option<LockCfg> {
        let t = t.trim();
        if let Ok(old) = t.parse::<usize>() {
            let blank = [0, 0, 1, 4, 9].get(old).copied()?;
            return Some(LockCfg { blank, ..LockCfg::default() });
        }
        let mut c = LockCfg::default();
        let mut any = false;
        for kv in t.split_whitespace() {
            let Some((k, v)) = kv.split_once('=') else { continue };
            let n = v.parse::<usize>().ok();
            match (k, n) {
                ("blank", Some(n)) => { c.blank = n.min(BLANK_OPTS.len() - 1); any = true; }
                ("lock", Some(n)) => { c.auto_lock = n != 0; any = true; }
                ("delay", Some(n)) => { c.delay = n.min(LOCK_DELAY_OPTS.len() - 1); any = true; }
                ("notif", Some(n)) => { c.notif = n != 0; any = true; }
                _ => {}
            }
        }
        any.then_some(c)
    }
}

/// Uma notificação do sistema (Wi-Fi, downloads…): aparece na tela de bloqueio se `LockCfg::notif`.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice { pub title: String, pub body: String, pub hhmm: String }
pub const MAX_NOTICES: usize = 5;

/// Velocidade (px/s) a partir das amostras dos ultimos ~120 ms; 0 se nao ha tempo medido.
pub fn trail_velocity(t: &[(f32, f32, f32)]) -> (f32, f32) {
    let Some(&(tl, xl, yl)) = t.last() else { return (0.0, 0.0) };
    let first = t.iter().find(|s| tl - s.0 <= 0.12).copied().unwrap_or((tl, xl, yl));
    let dt = tl - first.0;
    if dt < 0.004 { (0.0, 0.0) } else { ((xl - first.1) / dt, (yl - first.2) / dt) }
}

/// Resistência do elástico: quanto o conteúdo anda para `x` px de arrasto além da borda (satura em `lim`).
fn rubber(x: f32, lim: f32) -> f32 { (1.0 - 1.0 / (x * 0.55 / lim + 1.0)) * lim }

/// Um passo da física de rolagem (grade e, desde a C3.122, a lista de aplicativos abertos): atrito exponencial integrado
/// de forma exata e, fora das bordas `0..=max`, mola crítica de volta. Devolve se ainda está em movimento.
pub(super) fn fling_step(x: &mut f32, v: &mut f32, max: f32, dt: f32, u: f32) -> bool {
    let max = max.max(0.0);
    let dts = dt.min(0.05);
    let x0 = *x;
    let over = if x0 < 0.0 { -x0 } else if x0 > max { x0 - max } else { 0.0 };
    if over > 0.0 {
        let target = x0.clamp(0.0, max);
        let k = 170.0f32;
        let c = 2.0 * k.sqrt();
        let a = -k * (x0 - target) - c * *v;
        *v += a * dts;
        let nx = x0 + *v * dts;
        if (nx - target).abs() < 0.3 && v.abs() < 10.0 { *x = target; *v = 0.0; } else { *x = nx; }
        true
    } else if v.abs() > 12.0 * u {
        let kf = 3.6f32;
        let e = (-kf * dts).exp();
        *x = x0 + *v / kf * (1.0 - e);
        *v *= e;
        true
    } else {
        let was = *v != 0.0;
        *v = 0.0;
        was
    }
}

/// Elástico além das bordas `0..=max` (o conteúdo segue o dedo com resistência).
pub(super) fn rubber_clamp(raw: f32, max: f32, lim: f32) -> f32 {
    let max = max.max(0.0);
    if raw < 0.0 { -rubber(-raw, lim) } else if raw > max { max + rubber(raw - max, lim) } else { raw }
}

/// Velocidade minima de um 'flick' em unidades de interface por segundo.
pub const FLICK_U: f32 = 520.0;

/// Quanto o dedo precisa andar para deixar de ser um "toque".
const TAP_SLOP: f32 = 10.0;
/// C3.132: energia pelos dois caminhos (8042 e ACPI) mais perto que isto e a mesma pressao.
const POWER_DEDUP_S: f32 = 0.3;
/// C3.132: depois de o botao apagar a tela, entradas que nao sao o botao (eco da pressao) nao acordam por este tempo.
const POWER_ECHO_S: f32 = 0.5;

impl Shell {
    /// C3.156: ao trocar de janela por swipe, pausa a mídia da janela que saiu do primeiro plano.
    /// O estado e a posição permanecem no app; voltar à janela não reinicia a reprodução sozinho.
    pub(super) fn pause_media_for_swipe_away(&mut self, app: AppId) {
        match app {
            AppId::Videos => {
                if self.music_external_owner() == Some(music::ExternalMediaOwner::Video) {
                    self.video.clock = self.music_pos();
                    self.music_external_pause(music::ExternalMediaOwner::Video);
                }
                self.video.playing = false;
            }
            AppId::Web => {
                if self.music_external_owner() == Some(music::ExternalMediaOwner::Video) {
                    self.video.clock = self.music_pos();
                    self.music_external_pause(music::ExternalMediaOwner::Video);
                }
                self.video.playing = false;
                self.music_external_pause(music::ExternalMediaOwner::Browser);
            }
            AppId::Music => { self.music.playing = false; }
            _ => {}
        }
        self.dirty = true;
    }

    pub fn new(w: usize, h: usize) -> Shell { Shell::with_wallpaper(w, h, wallpaper::DEFAULT) }

    /// Como `new`, mas já com o papel de parede salvo. C3.120 (boot rápido): a GUI criava o shell com o padrão e logo
    /// trocava para o salvo, desenhando o papel de parede (tela inteira, procedural) duas vezes antes do primeiro quadro.
    pub fn with_wallpaper(w: usize, h: usize, wall: usize) -> Shell { Shell::make(w, h, wall, false) }
    /// C3.184: shell de um app em processo próprio (o navegador): sem papel de parede nem bloqueio.
    pub(super) fn for_app(w: usize, h: usize) -> Shell { Shell::make(w, h, wallpaper::DEFAULT, true) }
    fn make(w: usize, h: usize, wall: usize, app_mode: bool) -> Shell {
        let wall = if wall < wallpaper::COUNT { wall } else { wallpaper::DEFAULT };
        let (w, h) = (w.max(64), h.max(64));
        let u = (h as f32 / 800.0).clamp(0.7, 1.8);
        let mut s = Shell {
            w, h, u,
            fonts: Fonts::new(),
            cv: Canvas::new(w, h),
            wall: if app_mode { Canvas::new(1, 1) } else { wallpaper::render(wall, w, h) },

            app_mode,
            app_osk: None,
            wall_src: None,
            time: 0.0,
            civil: Civil::EPOCH,
            screen: Screen::Lock,
            lock: Spring::new(0.0, 150.0, 22.0),
            enter_t: 0.0,
            apps_drawer: 1.0,
            apps_drawer_target: 1.0,
            apps_drawer_wait: 0.0,
            debug: Vec::new(),
            perf: PerfData::default(),
            lock_dbg: String::new(),
            ptr: (w as f32 * 0.5, h as f32 * 0.5),
            cursor_visible: false,
            down: false,
            drag: None,
            pressed: None,
            keys: KeyMap::new(),
            search: String::new(),
            search_focus: false,
            scroll: Spring::soft(0.0),
            scroll_v: 0.0,
            max_scroll: 0.0,
            toast: None,
            sprites: HashMap::new(),
            style_changed: false,
            hit_icons: Vec::new(),
            installed_apps: Vec::new(),
            installer: installer::InstallerUi::default(),
            external_app_surfaces: Vec::new(),
            external_app_capture: None,
            ext_mode_changes: Vec::new(),
            app_launch_request: None,
            hit_search: None,
            dirty: true,
            dirty_rects: Vec::new(),
            touch_guard: false,
            last_damage: None,
            last_rects: Vec::new(),
            damage_costs: (1_000.0, 8_000.0),
            clock_lead: 0.0,
            frame_planned: true,
            frames_partial: 0,
            frames_full: 0,
            start: (0.0, 0.0),
            phys: (w, h),
            disp_cfg: crate::display::DisplayCfg::default(),
            disp_env: crate::display::DisplayEnv { panel: (w, h), heap_limit: 32 << 20 },
            disp_req: None,
            qs: QsState::new(),
            win: WinState::new(),
            settings: SettingsState::new(),
            files: FilesState::new(),
            text: TextState::new(),
            music: MusicState::new(),
            photos: PhotoState::new(),
            vids: vids::VidsState::new(),
            browser: BrowserState::new(),
            ox: 0.0,
            trail: Vec::new(),
            wall_idx: wall,
            wall_changed: false,
            idle: 0.0,
            input_t: 0.0,
            lock_cfg: LockCfg::default(),
            lock_changed: false,
            off_t: 0.0,
            notices: Vec::new(),
            screen_off: false,
            swallow: false,
            osk: Default::default(),
            video: Default::default(),
            woke_t: -10.0,
            last_pwr: -10.0,
            pwr_off_t: -10.0,
            last_pwr_src: 2,
            vol_hud_t: 0.0,
            vol_hud: Spring::new(0.0, 230.0, 24.0),
            off_tap: (-10.0, 0.0, 0.0),
            pwr_count: 0,
            battery: None,
            battery_detail: None,
            battery_names: Default::default(),
            power_cfg: energia::PowerCfg::default(),
            power_changed: false,
            energy: None,
            bat_test: Default::default(),
            bat_report: None,
            bat_saved_at: 0,
            deep: Default::default(),
            bg_busy: false,
            work_since: None,
            low_off_done: false,
            unix_now: 0,
            sleep_log: String::new(),
            blink_drawn: true,
            charge_drawn: 0,
            alarm_on: false,
            calc: calc::CalcState::default(),
            wifi2: false,
            wifi_ce_preflight: false,
            wifi_rom_reset: false,
            wifi_rom_diag: false,
            wifi_c345_diag: false,
            wifi_c346_profile: false,
            wifi_c347_dma_plan: false,
            wifi_c348_dma_alloc: false,
            wifi_c349_dma_prepare: false,
            wifi_c350_cache_test: false,
            wifi_c351_sync_test: false,
            wifi_c352_bmi_preflight: false,
            wifi_c353_dmar_audit: false,
            wifi_c354_full_safe_suite: false,
            wifi_c356_dmar_scopes: false,
            wifi_c357_pci_topology: false,
            wifi_c359_dmar_path: false,
            wifi_c360_dmar_units: false,
            wifi_c361_iommu_preflight: false,
            wifi_c363_iommu_tables: false,
            wifi_c364_iommu_audit: false,
            wifi_c366_rmrr_detail: false,
            wifi_c367_scope_correlation: false,
            wifi_c368_dma_policy: false,
            wifi_c369_context_plan: false,
            wifi_c370_pci_policy_audit: false,
            wifi_c371_global_pci_audit: false,
            wifi_c385_vtd_dma_audit: false,
            wifi_c386_pci_isolation_audit: false,
            wifi_c387_dmar_scope_classification: false,
            wifi_c388_dma_isolation_eligibility: false,
            wifi_c389_root_context_plan: false,
            disp_modes: Vec::new(),
            disp_mode_active: None,
            disp_info: String::new(),
            mode_req: None,
            modeset_req: false,
            modeset_armed: false,
            volume: 0.6,
            som_ui: Default::default(),
            sfx: Vec::new(),
            tick_vol: -1.0,
        };
        s.civil = calendar::from_unix(0);
        s
    }

    pub fn screen(&self) -> Screen { self.screen }
    /// Atualiza o catálogo que o app Instalador/Gerenciador apresenta.
    pub fn set_installed_apps(&mut self, apps: Vec<InstalledApp>) { self.installed_apps = apps; self.dirty = true; }
    /// Pedido de iniciar um pacote `.fer`, consumido pelo processo GUI com as capabilities do pai.
    pub fn take_app_launch_request(&mut self) -> Option<String> { self.app_launch_request.take() }
    pub fn set_external_app_surface(&mut self, pid: u32, title: String, width: usize, height: usize, pixels: Vec<u32>) {
        if pid == 0 || width == 0 || height == 0 || width.saturating_mul(height) != pixels.len() { return; }
        if let Some(i) = self.external_app_surfaces.iter().position(|s| s.pid == pid) {
            let fullscreen = self.external_app_surfaces[i].fullscreen;
            self.external_app_surfaces[i] = ExternalAppSurface { pid, title, width, height, pixels, fullscreen };
        } else if self.external_app_surfaces.len() < MAX_EXTERNAL_APP_WINDOWS {
            self.external_app_surfaces.push(ExternalAppSurface { pid, title, width, height, pixels, fullscreen: false });
        } else { return; }
        self.dirty = true;
    }
    pub fn update_external_app_surface(&mut self, pid: u32, title: String, width: usize, height: usize, pixels: &[u32]) {
        if pid == 0 || width == 0 || height == 0 || width.saturating_mul(height) != pixels.len() { return; }
        let index = match self.external_app_surfaces.iter().position(|s| s.pid == pid) {
            Some(i) => i,
            None if self.external_app_surfaces.len() < MAX_EXTERNAL_APP_WINDOWS => {
                self.external_app_surfaces.push(ExternalAppSurface { pid, title: String::new(), width, height, pixels: Vec::new(), fullscreen: false });
                self.external_app_surfaces.len() - 1
            }
            None => return,
        };
        let surface = &mut self.external_app_surfaces[index];
        if surface.width != width || surface.height != height || surface.pixels.len() != pixels.len() {
            surface.pixels.resize(width.saturating_mul(height), 0xFF00_0000);
        }
        surface.title = title; surface.width = width; surface.height = height;
        surface.pixels.copy_from_slice(pixels); self.dirty = true;
    }
    pub fn remove_external_app_surface(&mut self, pid: u32) {
        let before = self.external_app_surfaces.len();
        self.external_app_surfaces.retain(|s| s.pid != pid);
        if self.external_app_capture == Some(pid) { self.external_app_capture = None; }
        if self.external_app_surfaces.len() != before { self.dirty = true; }
    }
    pub fn activate_external_app_surface(&mut self, pid: u32) -> bool {
        let Some(i) = self.external_app_surfaces.iter().position(|s| s.pid == pid) else { return false; };
        if i + 1 != self.external_app_surfaces.len() {
            let surface = self.external_app_surfaces.remove(i);
            self.external_app_surfaces.push(surface);
            self.dirty = true;
        }
        true
    }
    pub fn clear_external_app_surface(&mut self) { if !self.external_app_surfaces.is_empty() { self.external_app_surfaces.clear(); self.dirty = true; } self.external_app_capture = None; }
    pub fn has_external_app_surface(&self) -> bool { !self.external_app_surfaces.is_empty() }
    /// C30: app `.fer` em tela cheia (jogos): cobre a tela inteira, barra de status inclusive, e fica com o toque e as
    /// teclas. A tecla Windows/Super o devolve para a janela.
    pub fn set_external_app_fullscreen(&mut self, pid: u32, on: bool) -> bool {
        let Some(i) = self.external_app_surfaces.iter().position(|s| s.pid == pid) else { return false };
        self.external_app_surfaces[i].fullscreen = on;
        if on { let _ = self.activate_external_app_surface(pid); }
        self.external_app_capture = None;
        self.dirty = true;
        true
    }
    /// C30: o app da frente está em tela cheia (na tela inicial, sem o bloqueio por cima).
    pub fn external_app_fullscreen(&self) -> Option<u32> {
        if self.screen != Screen::Home { return None; }
        self.external_app_surfaces.last().filter(|s| s.fullscreen).map(|s| s.pid)
    }
    fn ext_window_geom(&self, i: usize) -> (f32, f32, f32, f32, f32) {
        let u = self.u; let ww = self.w as f32 * 0.76; let wh = self.h as f32 * 0.68;
        let offset = i as f32 * 26.0 * u;
        let wx = ((self.w as f32 - ww) * 0.5 + offset).min((self.w as f32 - ww - 8.0*u).max(8.0*u));
        let wy = (self.h as f32 * 0.10 + offset).min((self.h as f32 - wh - 8.0*u).max(8.0*u));
        (wx, wy, ww, wh, 42.0 * u)
    }
    /// C30: o tamanho (pixels) que a superfície do app ocupa agora: a tela inteira em tela cheia, a área da janela
    /// fora dela. O laço principal manda isso ao app (`KIND_RESIZE`) para ele desenhar 1:1.
    pub fn external_app_target_size(&self, pid: u32) -> Option<(u16, u16, bool)> {
        let i = self.external_app_surfaces.iter().position(|s| s.pid == pid)?;
        if self.external_app_surfaces[i].fullscreen { return Some((self.w.min(2048) as u16, self.h.min(2048) as u16, true)); }
        let (_, _, ww, wh, bar) = self.ext_window_geom(i);
        let u = self.u;
        Some(((ww - 16.0 * u).max(64.0) as u16, (wh - bar - 8.0 * u).max(64.0) as u16, false))
    }
    /// C30: apps que saíram da tela cheia pela tecla Super desde a última chamada (o laço avisa cada um).
    pub fn take_external_mode_changes(&mut self) -> Vec<u32> { core::mem::take(&mut self.ext_mode_changes) }
    pub fn external_app_window_count(&self) -> usize { self.external_app_surfaces.len() }
    /// Resolve a janela superior sob o ponteiro e devolve PID + coordenadas locais.
    pub fn external_app_pointer(&mut self, x: f32, y: f32) -> Option<(u32, u16, u16, u8)> {
        // C30: em tela cheia o app da frente fica com a tela toda
        if let Some(pid) = self.external_app_fullscreen() {
            let s = self.external_app_surfaces.last()?;
            let lx = (x * s.width as f32 / self.w.max(1) as f32).clamp(0.0, s.width.saturating_sub(1) as f32) as u16;
            let ly = (y * s.height as f32 / self.h.max(1) as f32).clamp(0.0, s.height.saturating_sub(1) as f32) as u16;
            return Some((pid, lx, ly, self.down as u8));
        }
        let u = self.u; let ww = self.w as f32 * 0.76; let wh = self.h as f32 * 0.68;
        let bar = 42.0 * u;
        let captured = self.external_app_capture;
        let hit = if let Some(pid) = captured {
            self.external_app_surfaces.iter().enumerate().find(|(_, s)| s.pid == pid).map(|(i, _)| (i, pid))
        } else {
            self.external_app_surfaces.iter().enumerate().rev().find_map(|(i, s)| {
                let offset = i as f32 * 26.0 * u;
                let wx = ((self.w as f32 - ww) * 0.5 + offset).min((self.w as f32 - ww - 8.0*u).max(8.0*u));
                let wy = (self.h as f32 * 0.10 + offset).min((self.h as f32 - wh - 8.0*u).max(8.0*u));
                if x >= wx && x <= wx + ww && y >= wy && y <= wy + wh { Some((i, s.pid)) } else { None }
            })
        };
        let Some((i, pid)) = hit else { return None; };
        let offset = i as f32 * 26.0 * u;
        let wx = ((self.w as f32 - ww) * 0.5 + offset).min((self.w as f32 - ww - 8.0*u).max(8.0*u));
        let wy = (self.h as f32 * 0.10 + offset).min((self.h as f32 - wh - 8.0*u).max(8.0*u));
        let s = &self.external_app_surfaces[i];
        let cw = ww - 16.0 * u; let ch = wh - bar - 8.0 * u; // C30: a mesma área que o desenho usa
        let lx = ((x - wx - 8.0*u) * s.width as f32 / cw).clamp(0.0, s.width.saturating_sub(1) as f32) as u16;
        let ly = ((y - wy - bar) * s.height as f32 / ch).clamp(0.0, s.height.saturating_sub(1) as f32) as u16;
        if self.down { self.external_app_capture = Some(pid); }
        else if captured.is_some() { self.external_app_capture = None; }
        Some((pid, lx, ly, self.down as u8))
    }
    /// O canvas do último `render` (sem redesenhar).
    /// Informa a tela fisica, o heap e a escolha vigente (o laco principal chama no inicio e depois de aplicar uma troca).
    pub fn set_display(&mut self, env: crate::display::DisplayEnv, cfg: crate::display::DisplayCfg) { self.disp_env = env; self.disp_cfg = cfg; self.dirty = true; }
    pub fn display_cfg(&self) -> crate::display::DisplayCfg { self.disp_cfg }
    /// Pedido de troca de resolucao/proporcao feito nas Configuracoes (consumido uma vez).
    pub fn take_display_request(&mut self) -> Option<crate::display::DisplayCfg> { self.disp_req.take() }
    pub(super) fn request_display(&mut self, c: crate::display::DisplayCfg) { self.disp_cfg = c; self.disp_req = Some(c); self.dirty = true; }
    /// Tamanho interno atual (w, h LOGICOS, ja girados).
    pub fn internal_size(&self) -> (usize, usize) { (self.w, self.h) }
    /// Tamanho interno ANTES de girar (o que cai na tela fisica, escalonado).
    pub fn physical_size(&self) -> (usize, usize) { self.phys }
    pub fn civil(&self) -> Civil { self.civil }
    pub fn search_text(&self) -> &str { &self.search }
    pub fn toast_text(&self) -> Option<&str> { self.toast.as_ref().map(|t| t.0.as_str()) }
    pub fn pointer(&self) -> (f32, f32) { self.ptr }
    pub fn lock_progress(&self) -> f32 { self.lock.x }
    /// Medicoes do laco principal para o app Monitor; so redesenha se o Monitor estiver na frente (o resto nao depende disto).
    pub fn set_perf(&mut self, p: PerfData) {
        if self.foreground() == Some(AppId::Tasks) && self.screen == Screen::Home { self.dirty = true; }
        // C25: o testador vive na interface; a medição nova chega sem ele
        let bat = core::mem::take(&mut self.perf.bat);
        self.perf = p;
        self.perf.bat = if self.bat_test.running || bat.elapsed_s > 0 { self.bat_test.view.clone() } else { bat };
    }
    /// Linhas de diagnostico desenhadas no canto da tela de bloqueio (vazio = nada). So redesenha se mudarem.
    pub fn set_debug(&mut self, lines: Vec<String>) { if lines != self.debug { self.debug = lines; self.dirty = true; } }
    /// Estado interno do arrastar, para o diagnostico: tela, botao, arrasto ativo, ponteiro, progresso do bloqueio e a ultima decisao ao soltar.
    pub fn debug_state(&self) -> String {
        alloc::format!("shell: {} botao {} arrasto {} ptr({:.0},{:.0}) lock {:.2} | {}",
            if self.screen == Screen::Lock { "bloqueio" } else { "home" }, self.down as u8,
            match self.drag { Some(Drag::Lock { y0 }) => alloc::format!("lock y0={:.0}", y0), Some(_) => "outro".into(), None => "nenhum".into() },
            self.ptr.0, self.ptr.1, self.lock.x, if self.lock_dbg.is_empty() { "sem soltura ainda" } else { &self.lock_dbg })
    }
    pub fn needs_redraw(&self) -> bool { self.dirty || !self.dirty_rects.is_empty() }
    /// C22.9: o próximo `render` redesenha a tela inteira (não só uma área).
    pub fn needs_full_redraw(&self) -> bool { self.dirty }
    /// C22.9: pede o redesenho só de `r` (somado ao que já estava pedido).
    /// C22.10: cada pedido fica com a sua área; o `render` decide pelo custo quais se juntam numa passada.
    pub fn request_redraw_rect(&mut self, r: Rect) {
        if r.w <= 0.0 || r.h <= 0.0 { return; }
        let inside = |a: &Rect| r.x >= a.x && r.y >= a.y && r.x + r.w <= a.x + a.w && r.y + r.h <= a.y + a.h;
        if self.dirty_rects.iter().any(inside) { return; }
        self.dirty_rects.push(r);
        if self.dirty_rects.len() > 16 {
            let b = self.dirty_rects.iter().fold(r, |a, q| { let (x0, y0) = (a.x.min(q.x), a.y.min(q.y)); Rect::new(x0, y0, (a.x + a.w).max(q.x + q.w) - x0, (a.y + a.h).max(q.y + q.h) - y0) });
            self.dirty_rects.clear();
            self.dirty_rects.push(b);
        }
    }
    /// Área que o último `render` mudou (pixels x0, y0, x1, y1; o contorno de todas as passadas); `None` = a tela inteira.
    pub fn last_damage(&self) -> Option<(i32, i32, i32, i32)> { self.last_damage }
    /// C22.10: as passadas do último `render` parcial (vazio = tela inteira).
    pub fn last_damage_rects(&self) -> &[(i32, i32, i32, i32)] { if self.last_damage.is_some() { &self.last_rects } else { &[] } }
    /// C22.10: custos aprendidos pelo Compasso para planejar as passadas: µs por passada e µs por Mpx.
    pub fn set_damage_costs(&mut self, passada_us: f32, mpx_us: f32) {
        if passada_us.is_finite() && mpx_us.is_finite() && passada_us > 0.0 && mpx_us > 0.0 { self.damage_costs = (passada_us, mpx_us); }
    }
    /// C22.10: o relógio das animações está `s` segundos à frente do tempo real (o quadro é do instante em que aparece).
    /// C24 (N2½): o laço avisa, antes do `update`, se esta volta vai desenhar um quadro (com o Compasso, o tempo do
    /// `update` é então a hora em que o quadro aparece). Sem aviso, toda volta conta como quadro.
    pub fn set_frame_planned(&mut self, yes: bool) { self.frame_planned = yes; }
    pub fn set_clock_lead(&mut self, s: f32) { self.clock_lead = if s.is_finite() { s.clamp(0.0, 0.1) } else { 0.0 }; }
    /// C22.10: o instante (relógio do shell) em que a entrada chega: o tempo real, não o do quadro.
    fn input_now(&self) -> f32 { self.time - self.clock_lead }
    /// C22.10: megapixels e passadas do próximo `render` (para o Compasso prever o custo antes de começar).
    pub fn pending_work(&self) -> (f32, u32) {
        let full = (self.w * self.h) as f32 / 1e6;
        if self.dirty || self.dirty_rects.is_empty() { return (full, 1); }
        let mut plan = Vec::new();
        crate::compasso::planejar_dano(&self.pixel_rects(), self.damage_costs.0, self.damage_costs.1, &mut plan);
        let mpx: f32 = plan.iter().map(|r| ((r.2 - r.0) as f32) * ((r.3 - r.1) as f32)).sum::<f32>() / 1e6;
        (mpx.min(full), plan.len().max(1) as u32)
    }
    /// Os pedidos de área em pixels inteiros, cortados pela tela.
    fn pixel_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        self.dirty_rects.iter().map(|r| ((r.x.floor() as i32).max(0), (r.y.floor() as i32).max(0), ((r.x + r.w).ceil() as i32).min(self.w as i32), ((r.y + r.h).ceil() as i32).min(self.h as i32)))
            .filter(|r| r.2 > r.0 && r.3 > r.1).collect()
    }
    /// Faixa da barra de status onde ficam bateria e Wi-Fi.
    pub(crate) fn status_icons_rect(&self) -> Rect { Rect::new(self.w as f32 * 0.5, 0.0, self.w as f32 * 0.5, 32.0 * self.u) }
    /// C3.176: a tela foi pintada por outro processo (o App Server devolveu a tela): o proximo quadro sai inteiro.
    pub fn request_redraw(&mut self) { self.dirty = true; }
    /// `true` quando ha animacao em andamento (o laco principal deve manter ~60 quadros).
    pub fn is_animating(&self) -> bool {
        !self.lock.settled() || self.scroll_busy() || self.qs_busy() || self.win_busy() || (self.lock.x > 0.2 && self.enter_t < 1.6) || self.toast.is_some() || self.drag.is_some() || self.volume_hud_visible() || self.fs_busy() || self.browser_scrolling() || self.browser_wants_frames() || self.vids.fs.moving()
    }
    /// A tela de bloqueio tem uma seta que pulsa: pede quadros baixos (~15/s) mesmo parada.
    pub fn is_ambient(&self) -> bool { self.screen == Screen::Lock || self.battery.map_or(false, |b| b.blinking() || b.charging) }

    pub fn set_unix_time(&mut self, secs: u64) {
        self.unix_now = secs;
        let c = calendar::from_unix(secs);
        self.browser.epoch_ms = secs * 1000;
        if (c.min, c.hour, c.day) != (self.civil.min, self.civil.hour, self.civil.day) {
            // C22.9: vídeo tocando no plano com um app cobrindo a tela: a virada do minuto só muda o relógio da barra de
            // status (o redesenho inteiro, uma vez por minuto, passava da borda do vblank)
            if c.day == self.civil.day && self.video.playing && self.video.plane.is_some() && self.screen == Screen::Home && self.win_covers_screen() {
                self.request_redraw_rect(Rect::new(0.0, 0.0, self.w as f32, 32.0 * self.u));
            } else { self.dirty = true; }
        }
        self.civil = c;
    }

    pub fn volume(&self) -> f32 { self.volume }
    /// Sons pedidos desde a ultima chamada (na ordem). O laco principal toca cada um no driver de som.
    pub fn take_sounds(&mut self) -> Vec<Sound> { core::mem::take(&mut self.sfx) }
    pub(super) fn sound(&mut self, s: Sound) { if self.sfx.len() < 16 { self.sfx.push(s); } }
    /// Um "tique" a cada 5% ao arrastar um controle de volume (o som sai no volume novo).
    pub(super) fn volume_tick(&mut self, v: f32) {
        if (v - self.tick_vol).abs() >= 0.05 || self.tick_vol < 0.0 { self.tick_vol = v; self.sound(Sound::VolumeTick); }
    }
    pub fn set_volume(&mut self, v: f32) {
        let v = if v.is_finite() { v.clamp(0.0, self.volume_max()) } else { 0.6 };
        if v == self.volume { return; }
        let crossed = v > 1.0 && self.volume <= 1.0; // C27.5
        self.volume = v;
        self.dirty = true;
        if crossed { self.vol_crossed(); }
    }
    pub fn lock_cfg(&self) -> LockCfg { self.lock_cfg }
    pub fn set_lock_cfg(&mut self, c: LockCfg) {
        let c = LockCfg { blank: c.blank.min(BLANK_OPTS.len() - 1), delay: c.delay.min(LOCK_DELAY_OPTS.len() - 1), ..c };
        if c != self.lock_cfg { self.lock_cfg = c; self.lock_changed = true; }
        self.idle = 0.0;
        self.dirty = true;
    }
    /// `Some(cfg)` uma vez depois de o usuário mudar a tela de bloqueio (o laço principal grava).
    pub fn take_lock_change(&mut self) -> Option<LockCfg> { if core::mem::take(&mut self.lock_changed) { Some(self.lock_cfg) } else { None } }
    /// Registra uma notificação (a mais nova primeiro; guarda as últimas `MAX_NOTICES`).
    pub fn push_notice(&mut self, title: &str, body: &str) {
        self.notices.insert(0, Notice { title: title.into(), body: body.into(), hhmm: self.civil.hhmm() });
        self.notices.truncate(MAX_NOTICES);
        self.dirty = true;
    }
    pub fn notices(&self) -> &[Notice] { &self.notices }
    /// A tela esta apagada por inatividade: o laco principal nao desenha e dorme mais.
    pub fn screen_off(&self) -> bool { self.screen_off }
    pub fn idle_seconds(&self) -> f32 { self.idle }
    /// Qualquer entrada zera a ociosidade; se a tela estava apagada, acorda e devolve `true`.
    fn wake_check(&mut self) -> bool { self.wake_check_from(false) }
    /// C3.132: logo depois de o botao de energia apagar a tela, o "eco" da mesma pressao (a tecla soltando, o dedo saindo
    /// do vidro, a segunda via do mesmo botao) NAO acorda: e engolido por `POWER_ECHO_S`. So o proprio botao acorda.
    fn wake_check_from(&mut self, power: bool) -> bool {
        self.idle = 0.0;
        self.input_t = self.time;
        if self.screen_off {
            if !power && self.time - self.pwr_off_t < POWER_ECHO_S { return true; }
            self.screen_off = false; self.woke_t = self.time; self.dirty = true; return true;
        }
        false
    }

    /// Atividade que exige o display permanentemente acordado. Um app em primeiro plano mantém a tela visível;
    /// áudio em reprodução continua protegendo o display mesmo quando o player está minimizado, e vídeo ativo
    /// também inibe o apagamento. Pausar/parar ou minimizar/fechar o app libera novamente o temporizador.
    /// C24: só o vídeo tocando segura a tela acesa sem prazo (a pessoa está assistindo).
    fn display_activity_inhibits_idle(&self) -> bool { self.video.playing }

    /// C24: o painel de toque existe (a interface avisa). Com ele, "Nunca apagar" vira 10 min: o painel do Surface às
    /// vezes fica mudo sem dar erro, e a única saída é a tela apagar/bloquear e a pessoa acordar pelo botão (que
    /// reabre o painel). Sem painel (teclado e mouse), "Nunca" continua nunca.
    pub fn set_touch_guard(&mut self, on: bool) { self.touch_guard = on; }

    /// C24: quanto tempo parado até a tela apagar. Antes, qualquer app aberto (ou música tocando) segurava a tela acesa
    /// PARA SEMPRE: com o painel de toque mudo (defeito do ELAN no Surface), nada apagava nem bloqueava, e o toque só
    /// voltava se a pessoa apertasse o botão. Agora o app aberto e a música só esticam o prazo para pelo menos 5 min.
    fn idle_limit(&self) -> Option<f32> {
        let base = BLANK_OPTS[self.lock_cfg.blank].1;
        let base = if base > 0.0 { base } else if self.touch_guard { TOUCH_GUARD_S } else { return None };
        Some(if self.win_app_active() || self.music.playing { base.max(APP_IDLE_S) } else { base })
    }

    /// Ociosidade (Configurações → Privacidade e segurança → Tela de bloqueio): apaga a tela depois do atraso escolhido e,
    /// com o bloqueio automático ligado, bloqueia quando ela apaga ou o tanto de tempo escolhido depois. Acordar antes
    /// disso volta direto para onde estava, sem tela de bloqueio.
    fn idle_tick(&mut self, dt: f32) {
        if self.app_mode { return; } // o processo do navegador nunca bloqueia nem apaga a tela (a interface cuida disso)
        let c = self.lock_cfg;
        // Não apaga nem inicia bloqueio automático durante uso de um app ou reprodução de mídia.
        // O contador volta a zero para que o prazo completo comece quando a atividade terminar.
        if self.display_activity_inhibits_idle() {
            self.idle = 0.0;
            self.off_t = 0.0;
            return;
        }
        if self.screen_off {
            if c.auto_lock && self.screen != Screen::Lock {
                self.off_t += dt;
                if self.off_t >= LOCK_DELAY_OPTS[c.delay].1 { self.lock_now(); }
            }
            return;
        }
        let Some(limit) = self.idle_limit() else { return };
        // dedo na tela ou arrastando: nao esta ocioso
        if self.down { self.idle = 0.0; return; }
        self.idle += dt;
        if self.idle >= limit {
            self.screen_off = true;
            self.off_t = 0.0;
            if c.auto_lock && LOCK_DELAY_OPTS[c.delay].1 <= 0.0 && self.screen != Screen::Lock { self.lock_now(); }
        }
    }

    pub fn wallpaper(&self) -> usize { self.wall_idx }
    /// C32: o estilo do sistema (`theme::FER`, o padrão, ou `theme::FERSTYLE`).
    pub fn style(&self) -> u8 { crate::theme::get() }
    /// C32: troca o estilo (paleta, fonte, cantos, ícones e controles): tudo é redesenhado no estilo novo.
    pub fn set_style(&mut self, s: u8) {
        let s = if s < crate::theme::COUNT { s } else { crate::theme::FER };
        let changed = s != crate::theme::get();
        crate::theme::set(s);
        self.sprites.clear();
        self.dirty = true;
        if changed { self.style_changed = true; }
    }
    /// `Some(estilo)` uma vez depois de o estilo mudar (o laço principal avisa os apps separados).
    pub fn take_style_change(&mut self) -> Option<u8> { if core::mem::take(&mut self.style_changed) { Some(crate::theme::get()) } else { None } }
    pub fn set_wallpaper(&mut self, i: usize) {
        // índice de uma foto embutida antiga (saíram na C3.103) ou inválido: volta ao padrão
        let i = if i < wallpaper::COUNT { i } else { wallpaper::DEFAULT };
        self.wall_idx = i;
        self.wall_src = None;
        self.wall = wallpaper::render(i, self.w, self.h);
        self.wall_changed = true;
        self.dirty = true;
    }
    /// `Some(indice)` uma vez depois de o usuario trocar o papel de parede (o laco principal grava a escolha).
    /// Usa uma imagem pronta (do tamanho da tela) como papel de parede. O índice passa a ser `wallpaper::COUNT` (personalizado).
    pub fn set_wallpaper_image(&mut self, src: Canvas) {
        self.wall_idx = wallpaper::COUNT;
        self.wall = photos::cover(&src, self.w, self.h);
        self.wall_src = Some(src);
        self.wall_changed = true;
        self.dirty = true;
    }
    /// C22.4: a foto que esta como papel de parede (para o laco principal gravar no disco); `None` com um predefinido.
    pub fn wallpaper_image(&self) -> Option<&Canvas> { if self.wall_idx == wallpaper::COUNT { self.wall_src.as_ref() } else { None } }
    /// C22.4: volta a foto gravada no disco como papel de parede, no boot: igual a `set_wallpaper_image`, mas sem pedir
    /// para gravar de novo (veio do arquivo).
    pub fn restore_wallpaper_image(&mut self, src: Canvas) {
        self.set_wallpaper_image(src);
        self.wall_changed = false;
    }
    pub fn take_wallpaper_change(&mut self) -> Option<usize> { if core::mem::take(&mut self.wall_changed) { Some(self.wall_idx) } else { None } }

    pub fn lock_now(&mut self) {
        let from_home = self.screen == Screen::Home;
        self.screen = Screen::Lock;
        self.tick_vol = -1.0;
        self.search.clear();
        self.search_focus = false;
        self.drag = None;
        self.pressed = None;
        self.down = false;
        // como no Fer original: a tela de bloqueio desce cobrindo a home (Fluent da Start), o painel e os apps recolhem junto
        if from_home {
            self.lock.snap(1.0);
            self.lock.animate_motion(0.0, fluent::START_FLYOUT);
            self.qs.p.animate_motion(0.0, fluent::ACTION_CENTER);
            self.qs.power_p.animate_motion(0.0, fluent::ACTION_CENTER);
        } else {
            self.lock.snap(0.0);
            self.qs.p.snap(0.0);
            self.qs.power_p.snap(0.0);
        }
        self.win_on_lock();
        self.sound(Sound::Lock);
        self.dirty = true;
    }

    fn unlock(&mut self) { self.unlock_in(None); }

    /// Desbloqueia com a curva Fluent da Start (333 ms; `ms` = duração própria quando soltou no meio do caminho).
    fn unlock_in(&mut self, ms: Option<f32>) {
        self.win_on_unlock();
        match ms {
            Some(ms) => self.lock.animate_to(1.0, ms, fluent::START_FLYOUT.curve),
            None => self.lock.animate_motion(1.0, fluent::START_FLYOUT),
        }
        self.sound(Sound::Unlock);
        self.dirty = true;
    }

    /// O usuario tocou no cartao "Wi-Fi · etapa 2" em Ajustes: o laco principal deve rodar o experimento (uma vez por toque).
    /// Resultado de uma operacao de video pedida em Configuracoes → Tela (troca de modo, modeset): mostra o aviso.
    pub fn video_result(&mut self, msg: String) { self.say(msg); }
    /// C3.173: modos que o driver Intel oferece, qual esta na tela e a linha "Informações do display" (EDID + enlace).
    /// Lista vazia = sem driver (a tela Configurações volta ao cartão "Automática" do framebuffer do firmware).
    pub fn set_display_modes(&mut self, modes: Vec<DisplayMode>, active: Option<usize>, info: String) {
        self.disp_modes = modes;
        self.disp_mode_active = active;
        self.disp_info = info;
        self.mode_req = None;
        self.dirty = true;
    }
    pub fn set_display_mode_active(&mut self, active: Option<usize>) { self.disp_mode_active = active; self.mode_req = None; self.dirty = true; }
    pub fn display_modes(&self) -> &[DisplayMode] { &self.disp_modes }
    pub fn display_mode_active(&self) -> Option<usize> { self.disp_mode_active }
    /// O usuario tocou num modo (indice em `set_display_modes`).
    pub fn take_mode_request(&mut self) -> Option<usize> { self.mode_req.take() }
    /// O usuario pediu o modeset completo da saida eDP.
    pub fn take_modeset_request(&mut self) -> bool { core::mem::take(&mut self.modeset_req) }
    pub fn take_wifi_step2(&mut self) -> bool { core::mem::take(&mut self.wifi2) }
    /// Pedido explicito para criar o marcador e executar o preflight CE/DMA Qualcomm.
    pub fn take_wifi_ce_preflight(&mut self) -> bool { core::mem::take(&mut self.wifi_ce_preflight) }
    /// Pedido explicito para executar cold reset + CPU warm reset controlados do QCA6174.
    pub fn take_wifi_rom_reset(&mut self) -> bool { core::mem::take(&mut self.wifi_rom_reset) }
    /// Pedido explicito para observar a ROM QCA6174 sem executar reset ou DMA.
    pub fn take_wifi_rom_diag(&mut self) -> bool { core::mem::take(&mut self.wifi_rom_diag) }
    /// Pedido explicito para auditoria PCIe/CE do QCA6174, somente leitura.
    pub fn take_wifi_c345_diag(&mut self) -> bool { core::mem::take(&mut self.wifi_c345_diag) }
    /// Pedido explicito para gerar o perfil CE/BMI QCA6174 baseado no ath10k.
    pub fn take_wifi_c346_profile(&mut self) -> bool { core::mem::take(&mut self.wifi_c346_profile) }
    pub fn take_wifi_c347_dma_plan(&mut self) -> bool { core::mem::take(&mut self.wifi_c347_dma_plan) }
    /// Pedido explicito para alocar e testar a arena QCA6174 em RAM, sem publicar filas nem ativar bus-master.
    pub fn take_wifi_c348_dma_alloc(&mut self) -> bool { core::mem::take(&mut self.wifi_c348_dma_alloc) }
    pub fn take_wifi_c349_dma_prepare(&mut self) -> bool { core::mem::take(&mut self.wifi_c349_dma_prepare) }
    pub fn take_wifi_c350_cache_test(&mut self) -> bool { core::mem::take(&mut self.wifi_c350_cache_test) }
    pub fn take_wifi_c351_sync_test(&mut self) -> bool { core::mem::take(&mut self.wifi_c351_sync_test) }
    pub fn take_wifi_c352_bmi_preflight(&mut self) -> bool { core::mem::take(&mut self.wifi_c352_bmi_preflight) }
    pub fn take_wifi_c353_dmar_audit(&mut self) -> bool { core::mem::take(&mut self.wifi_c353_dmar_audit) }
    pub fn take_wifi_c354_full_safe_suite(&mut self) -> bool { core::mem::take(&mut self.wifi_c354_full_safe_suite) }
    pub fn take_wifi_c356_dmar_scopes(&mut self) -> bool { core::mem::take(&mut self.wifi_c356_dmar_scopes) }
    pub fn take_wifi_c357_pci_topology(&mut self) -> bool { core::mem::take(&mut self.wifi_c357_pci_topology) }
    pub fn take_wifi_c359_dmar_path(&mut self) -> bool { core::mem::take(&mut self.wifi_c359_dmar_path) }
    pub fn take_wifi_c360_dmar_units(&mut self) -> bool { core::mem::take(&mut self.wifi_c360_dmar_units) }
    pub fn take_wifi_c361_iommu_preflight(&mut self) -> bool { core::mem::take(&mut self.wifi_c361_iommu_preflight) }
    pub fn take_wifi_c363_iommu_tables(&mut self) -> bool { core::mem::take(&mut self.wifi_c363_iommu_tables) }
    pub fn take_wifi_c364_iommu_audit(&mut self) -> bool { core::mem::take(&mut self.wifi_c364_iommu_audit) }
    pub fn take_wifi_c366_rmrr_detail(&mut self) -> bool { core::mem::take(&mut self.wifi_c366_rmrr_detail) }
    pub fn take_wifi_c367_scope_correlation(&mut self) -> bool { core::mem::take(&mut self.wifi_c367_scope_correlation) }
    pub fn take_wifi_c368_dma_policy(&mut self) -> bool { core::mem::take(&mut self.wifi_c368_dma_policy) }
    pub fn take_wifi_c369_context_plan(&mut self) -> bool { core::mem::take(&mut self.wifi_c369_context_plan) }
    pub fn take_wifi_c370_pci_policy_audit(&mut self) -> bool { core::mem::take(&mut self.wifi_c370_pci_policy_audit) }
    pub fn take_wifi_c371_global_pci_audit(&mut self) -> bool { core::mem::take(&mut self.wifi_c371_global_pci_audit) }
    pub fn take_wifi_c385_vtd_dma_audit(&mut self) -> bool { core::mem::take(&mut self.wifi_c385_vtd_dma_audit) }
    pub fn take_wifi_c386_pci_isolation_audit(&mut self) -> bool { core::mem::take(&mut self.wifi_c386_pci_isolation_audit) }
    pub fn take_wifi_c387_dmar_scope_classification(&mut self) -> bool { core::mem::take(&mut self.wifi_c387_dmar_scope_classification) }
    pub fn take_wifi_c388_dma_isolation_eligibility(&mut self) -> bool { core::mem::take(&mut self.wifi_c388_dma_isolation_eligibility) }
    pub fn take_wifi_c389_root_context_plan(&mut self) -> bool { core::mem::take(&mut self.wifi_c389_root_context_plan) }
    /// Bateria lida pelo driver ACPI (None = sem bateria/sem dado: o icone some). `pct` 0..=100.
    pub fn set_battery(&mut self, b: Option<BatteryInfo>) {
        if b == self.battery { return; }
        let (was_chg, was_low) = self.battery.map_or((false, false), |x| (x.charging, x.blinking()));
        if let Some(n) = b {
            // liga o carregador (só depois de já termos lido a bateria uma vez: não toca na partida)
            if self.battery.is_some() && n.charging && !was_chg { self.sound(Sound::Charging); }
            else if self.battery.is_some() {
                // tirou o carregador da tomada
                if was_chg && !n.charging { self.sound(Sound::ChargerOff); }
                if n.blinking() && !was_low { self.sound(Sound::BatteryLow); }
            }
        }
        self.battery = b;
        self.dirty = true;
    }
    /// Um periférico USB (ou cabo USB-C com dispositivo) foi conectado (`true`) ou removido (`false`): toca o som correspondente.
    /// Ainda não há driver USB no Fer; quando existir, é só chamar isto.
    pub fn device_plugged(&mut self, plugged: bool) { self.sound(if plugged { Sound::DeviceOn } else { Sound::DeviceOff }); }
    pub fn battery(&self) -> Option<BatteryInfo> { self.battery }
    #[cfg(test)]
    fn is_blinking_battery(&self) -> bool { self.battery.map_or(false, |b| b.blinking()) }
    /// Botao FISICO: 0 = energia, 1 = volume +, 2 = volume -.
    /// Energia: um toque BLOQUEIA e apaga a tela (ou acorda, se ja estava apagada); tres toques seguidos (cada um a menos de 0,8 s do anterior) abrem o menu de
    /// energia. O firmware so avisa o INICIO do aperto (nao da para medir "segurar"), por isso o menu fica no toque duplo.
    /// Botao fisico vindo do motor ACPI/GPIO (0 energia, 1 volume+, 2 volume-).
    pub fn hw_button(&mut self, kind: u8) { self.hw_button_from(kind, 1); }

    /// `src`: 0 = tecla do firmware (8042), 1 = motor ACPI/GPIO.
    fn hw_button_from(&mut self, kind: u8, src: u8) {
        // C3.132: a MESMA pressao chega por dois caminhos no Surface (tecla E0 5E do 8042 e o evento ACPI/GPIO do motor de
        // botoes, dezenas de ms depois). Antes o primeiro bloqueava e apagava e o segundo, achando a tela apagada,
        // acordava: o botao "nao bloqueava". Energia pelo OUTRO caminho em menos de `POWER_DEDUP_S` e a mesma pressao.
        if kind == 0 && src != self.last_pwr_src && self.time - self.last_pwr < POWER_DEDUP_S { self.last_pwr_src = 2; return; }
        if kind == 0 { self.last_pwr_src = src; }
        let chain = self.time - self.last_pwr < 0.8;
        let was_off = self.wake_check_from(kind == 0);
        match kind {
            0 => {
                self.pwr_count = if chain { self.pwr_count.saturating_add(1) } else { 1 };
                self.last_pwr = self.time;
                if self.power_menu_open() { self.power_menu_hide(); }
                else if self.pwr_count >= 3 { self.pwr_count = 0; self.screen_off = false; self.power_menu_show(); }
                else if !was_off { self.lock_now(); self.lock.snap(0.0); self.qs.p.snap(0.0); self.qs.power_p.snap(0.0); self.win_snap_closed(); self.screen_off = true; self.pwr_off_t = self.time; }
                self.dirty = true;
            }
            1 | 2 => {
                // C27.5: no teto de 100 %, o botão diz onde liberar mais
                if kind == 1 && self.volume >= 1.0 && !self.volume_boost() { self.say("Volume no máximo. Para ir até 200%: painel de ajustes rápidos".into()); }
                let v = self.volume + if kind == 1 { 0.1 } else { -0.1 };
                self.set_volume(v);
                self.show_volume_hud();
                self.sound(Sound::VolumeTick);
            }
            _ => {}
        }
    }
    /// Mostra a barra de volume no alto da tela (como no Fer original) por ~1,6 s.
    pub fn show_volume_hud(&mut self) {
        self.vol_hud_t = 1.6;
        if self.vol_hud.target < 0.5 { self.vol_hud.animate_motion(1.0, fluent::FLYOUT); }
        self.dirty = true;
    }
    pub fn volume_hud_visible(&self) -> bool { self.vol_hud_t > 0.0 || self.vol_hud.x > 0.01 }
    fn draw_vol_hud(&mut self, w: f32, u: f32) {
        let p = self.vol_hud.x.clamp(0.0, 1.0);
        if p < 0.01 { return; }
        let (pw, ph) = (250.0 * u, 46.0 * u);
        let r = Rect::new((w - pw) * 0.5, self.status_h() + 8.0 * u - (1.0 - p) * (ph + 20.0 * u), pw, ph);
        let (vol, frac, alto) = (self.volume, self.vol_frac(), self.volume > 1.0);
        self.cv.shadow(r, 23.0 * u, 12.0 * u, 4.0 * u, argb((170.0 * p) as u8, 0, 0, 0));
        self.cv.rrect(r, 23.0 * u, Paint::Solid(fade(rgb(0x22, 0x22, 0x2a), p)), 1.0);
        self.cv.rrect_stroke(r, 23.0 * u, 1.0, argb((60.0 * p) as u8, 255, 255, 255));
        let (ix, iy) = (r.x + 26.0 * u, r.cy());
        let col = fade(WHITE, p);
        self.cv.rrect(Rect::new(ix - 8.0 * u, iy - 4.0 * u, 5.0 * u, 8.0 * u), 1.0 * u, Paint::Solid(col), 1.0);
        self.cv.tri((ix - 3.0 * u, iy - 4.0 * u), (ix + 4.0 * u, iy - 9.0 * u), (ix + 4.0 * u, iy + 9.0 * u), col);
        self.cv.tri((ix - 3.0 * u, iy + 4.0 * u), (ix + 4.0 * u, iy - 9.0 * u), (ix + 4.0 * u, iy + 9.0 * u), col);
        if vol > 0.02 { self.cv.arc(ix + 4.0 * u, iy, 6.0 * u, -0.9, 0.9, 1.6 * u, col); }
        else {
            self.cv.line(ix + 6.0 * u, iy - 4.0 * u, ix + 12.0 * u, iy + 4.0 * u, 1.8 * u, col);
            self.cv.line(ix + 12.0 * u, iy - 4.0 * u, ix + 6.0 * u, iy + 4.0 * u, 1.8 * u, col);
        }
        let bar = Rect::new(r.x + 54.0 * u, r.cy() - 3.0 * u, pw - 54.0 * u - 62.0 * u, 6.0 * u);
        self.cv.rrect(bar, 3.0 * u, Paint::Solid(argb((90.0 * p) as u8, 255, 255, 255)), 1.0);
        if vol > 0.0 { self.cv.rrect(Rect::new(bar.x, bar.y, bar.w * frac, bar.h), 3.0 * u, Paint::Solid(if alto { fade(somui::ALERTA, p) } else { col }), 1.0); }
        let pct = format!("{}", (vol * 100.0).round() as u32);
        self.cv.text(&mut self.fonts, Weight::Semi, 15.0 * u, &pct, r.x + r.w - 20.0 * u, r.y + 13.0 * u, Align::Right, fade(if alto { somui::ALERTA } else { TEXT }, p));
    }
    /// Mostra um aviso (toast) vindo do laco principal.
    pub fn notify(&mut self, msg: String) { self.say(msg); }
    fn say(&mut self, msg: String) {
        self.toast = Some((msg, 2.6));
        self.dirty = true;
    }

    // ───────────── layout ─────────────
    fn status_h(&self) -> f32 { 34.0 * self.u }
    fn cols(&self) -> usize {
        // C3.168: no modo paisagem a Home usa nove colunas, como no launcher de tablet.
        // Em retrato, reduz a quantidade para preservar o tamanho legível dos ícones.
        if self.w > self.h { 9 } else { ((self.w as f32 / (150.0 * self.u)).round() as usize).clamp(3, 6) }
    }
    fn cell(&self) -> (f32, f32, f32) {
        let cw = self.w as f32 / self.cols() as f32;
        // Ícones compactos no estilo da referência: seis colunas em 1017 px.
        let s = (cw * 0.56).min(80.0 * self.u);
        (cw, s + 35.0 * self.u, s)
    }
    /// A grade começa logo abaixo da busca; novas entradas são acrescentadas ao fim de APPS.
    fn apps_grid_top(&self) -> f32 { (self.h as f32 * 0.209).max(112.0 * self.u) }
    fn filtered(&self) -> Vec<&'static AppInfo> {
        let q = fold(&self.search);
        APPS.iter().filter(|a| q.is_empty() || fold(a.name).contains(&q)).collect()
    }
    fn icon_rect(&self, i: usize, scroll: f32) -> Rect {
        let (cw, ch, s) = self.cell();
        let cols = self.cols();
        let (col, row) = ((i % cols) as f32, (i / cols) as f32);
        Rect::new(self.ox + col * cw + (cw - s) * 0.5, self.apps_grid_top() + row * ch + 6.0 * self.u - scroll, s, s)
    }
    /// Posição e velocidade da rolagem de uma vez (busca nova, rotação, volta ao topo).
    fn scroll_to(&mut self, s: f32) { self.scroll.snap(s); self.scroll_v = 0.0; }
    /// A rolagem ainda anda: arremesso em curso ou fora das bordas voltando.
    fn scroll_busy(&self) -> bool { self.scroll_v != 0.0 || self.scroll.x < -0.001 || self.scroll.x > self.max_scroll + 0.001 }
    fn recompute_scroll_limit(&mut self) {
        let (_, ch, _) = self.cell();
        let rows = self.filtered().len().div_ceil(self.cols());
        self.max_scroll = (self.apps_grid_top() + rows as f32 * ch + 40.0 * self.u - self.h as f32).max(0.0);
        if self.scroll.target > self.max_scroll { self.scroll.target = self.max_scroll; }
    }

    // ───────────── entrada ─────────────
    pub fn pointer_move_rel(&mut self, dx: f32, dy: f32) {
        // o mouse anda nos eixos FISICOS; com a tela girada o movimento e girado junto
        let (dx, dy) = match self.qs.rot { 0 => (dx, dy), 1 => (dy, -dx), 2 => (-dx, -dy), _ => (-dy, dx) };
        let (x, y) = ((self.ptr.0 + dx).clamp(0.0, self.w as f32 - 1.0), (self.ptr.1 + dy).clamp(0.0, self.h as f32 - 1.0));
        self.cursor_visible = true;
        self.pointer_move(x, y);
    }

    /// C27.5: o dedo subiu perto de onde desceu: é um toque. A folga acompanha o tamanho da tela: 10 pixels fixos, numa
    /// tela de 1800x1200, são 1 mm, e um dedo anda mais que isso num toque normal (o toque se perdia e parecia que o
    /// app não respondia).
    pub(crate) fn is_tap(&self, x: f32, y: f32) -> bool {
        let s = TAP_SLOP * self.u.max(1.0);
        (x - self.start.0).abs() < s && (y - self.start.1).abs() < s
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) {
        if self.swallow { self.ptr = (x, y); return; }
        // C30: app em tela cheia: o toque é só dele (a interface só guarda onde o dedo está)
        if self.external_app_fullscreen().is_some() && !self.qs_is_open() && !self.power_menu_open() { self.ptr = (x, y); return; }
        let moved = (x - self.ptr.0).abs() + (y - self.ptr.1).abs() > 0.5;
        if moved || self.down { self.wake_check(); }
        self.ptr = (x, y);
        self.dirty = true;
        if self.down { let t = self.input_now(); self.trail.push((t, x, y)); if self.trail.len() > 12 { self.trail.remove(0); } }
        match self.drag {
            Some(Drag::Lock { y0 }) => {
                let p = ((y0 - y) / (self.h as f32 * 0.6)).clamp(0.0, 1.0);
                self.lock.snap(p);
                // Assim que o dedo começa a mover a tela, mostra o app retomado
                // por baixo da camada de bloqueio, acompanhando todo o arrasto.
                if p > 0.002 { self.win_preview_unlock(); }
                else { self.win_cancel_unlock_preview(); }
            }
            Some(Drag::Grid { y0, s0, moved }) => {
                let (dx, dy) = (x - self.start.0, y - self.start.1);
                if !moved && dx.abs() > TAP_SLOP * self.u && dx.abs() > dy.abs() {
                    // deslize horizontal: troca de aba em vez de rolar a grade
                    self.pressed = None;
                    self.drag = Some(Drag::Pane { x0: self.start.0, p0: self.win.pane.x });
                    self.win_pointer_move(x, y);
                    return;
                }
                let moved = moved || (y - y0).abs() > TAP_SLOP * self.u;
                if moved { self.pressed = None; }
                self.drag = Some(Drag::Grid { y0, s0, moved });
                if moved {
                    // elástico: além das bordas o conteúdo segue o dedo com resistência
                    let raw = s0 - (y - y0);
                    let max = self.max_scroll.max(0.0);
                    let lim = self.h as f32 * 0.35;
                    let s = if raw < 0.0 { -rubber(-raw, lim) } else if raw > max { max + rubber(raw - max, lim) } else { raw };
                    self.scroll_to(s);
                }
            }
            Some(Drag::Cards { x0, y0, moved, s0, vert }) => {
                let (dx, dy) = (x - x0, y - y0);
                if vert {
                    // C3.122: rolando a lista de aplicativos abertos (arrastar para cima mostra as de baixo)
                    self.win_switcher_drag(s0 - dy);
                } else if dx.abs() > TAP_SLOP * self.u && dx.abs() > dy.abs() {
                    self.drag = Some(Drag::Pane { x0, p0: self.win.pane.x });
                    self.win_pointer_move(x, y);
                } else if dy.abs() > TAP_SLOP * self.u && self.win_switcher_settled() {
                    self.drag = Some(Drag::Cards { x0, y0, moved: true, s0, vert: true });
                    self.win_switcher_drag(s0 - dy);
                } else if dx.abs().max(dy.abs()) > TAP_SLOP * self.u && !moved {
                    self.drag = Some(Drag::Cards { x0, y0, moved: true, s0, vert });
                }
            }
            Some(Drag::AppEdge { .. } | Drag::Pane { .. }) => self.win_pointer_move(x, y),
            Some(Drag::AppSlider) => self.settings_drag(x, y),
            Some(Drag::AppSettingsScroll) => self.settings_drag(x, y),
            Some(Drag::AppVol) => self.music_vol_drag(x),
            Some(Drag::AppBody) => {
                let dx = x - self.start.0;
                let dy = y - self.start.1;
                let middle_band = self.start.1 > self.h as f32 * 0.18 && self.start.1 < self.h as f32 * 0.82;
                if middle_band && dx.abs() > TAP_SLOP * self.u && dx.abs() > dy.abs() * 1.2 {
                    if let Some((current, neighbor, direction)) = self.win_swipe_candidate(dx) {
                        self.win_swipe_begin(current, neighbor, direction, dx);
                        self.drag = Some(Drag::AppSwipe { x0: self.start.0 });
                    } else {
                        self.win_pointer_move(x, y);
                    }
                } else {
                    self.win_pointer_move(x, y);
                }
            }
            Some(Drag::AppSwipe { x0 }) => self.win_swipe_drag(x - x0),
            Some(Drag::AppBtn(_)) => {}
            Some(Drag::Top { .. } | Drag::Qs { .. } | Drag::Slider | Drag::VolSlider) => self.qs_pointer_move(x, y),
            Some(Drag::PowerTap) | None => {}
        }
    }

    pub fn pointer_down(&mut self, x: f32, y: f32) {
        // tela apagada: um toque so NAO acorda (evita acordar no bolso); DOIS toques seguidos (perto um do outro, em ate 0,6 s) acordam na tela de bloqueio
        if self.screen_off {
            let (t0, x0, y0) = self.off_tap;
            let double = self.time - t0 < 0.6 && (x - x0).abs() + (y - y0).abs() < 200.0 * self.u;
            self.off_tap = (self.time, x, y);
            self.swallow = true; self.down = true; self.ptr = (x, y);
            if double { self.off_tap = (-10.0, 0.0, 0.0); self.wake_check(); }
            return;
        }
        if self.wake_check() || self.time - self.woke_t < 0.35 { self.swallow = true; self.down = true; self.ptr = (x, y); return; }
        self.ptr = (x, y);
        self.down = true;
        self.dirty = true;
        self.qs.open0 = self.qs.p.target > 0.5;
        self.start = (x, y);
        self.trail.clear();
        self.trail.push((self.input_now(), x, y));
        match self.screen {
            Screen::Lock => {
                // pegar a tela no meio da animação continua dali (sem pular para 0)
                self.drag = Some(Drag::Lock { y0: y + self.lock.x.clamp(0.0, 1.0) * self.h as f32 * 0.6 });
            }
            Screen::Home => {
                if self.qs_pointer_down(x, y) { return; }
                if y < self.status_h() { self.drag = Some(Drag::Top { y0: y }); return; }
                if self.osk_pointer_down(x, y) { self.swallow = true; return; }
                if self.win_pointer_down(x, y) { return; }
                // FOCO: enquanto uma janela ainda esta encolhendo (minimizando/fechando) por cima da home, o toque nao chega nos
                // icones de fundo (antes um toque durante a animacao abria outro app por engano)
                // C22.9: engole só enquanto a janela ainda cobre a home (abrindo, ou saindo mas ainda com mais de 35% do
                // tamanho: o toque ali é o eco do "voltar"). Já encolhida, a home está à vista: a animação termina na hora e
                // o toque vale (antes era engolido até o fim da animação e era preciso tocar duas vezes no ícone)
                if self.win.wins.iter().any(|w| w.t.x > 0.03 && (w.t.target > 0.5 || w.t.x > HOME_TAP_SHRINK)) { self.swallow = true; return; }
                for w in self.win.wins.iter_mut().filter(|w| w.t.x > 0.03 && w.t.target < 0.5) { w.t.snap(0.0); }
                if (self.win.pane.x - 1.0).abs() > 0.02 || self.win.pane.target != 1.0 {
                    self.win.sw_v = 0.0; // pegar a lista em movimento a para
                    self.drag = Some(Drag::Cards { x0: x, y0: y, moved: false, s0: self.win.sw_scroll, vert: false });
                    return;
                }
                if self.hit_search.is_some_and(|r| r.contains(x, y)) { self.search_focus = true; self.osk_auto(); return; }
                self.pressed = self.hit_icons.iter().find(|(r, _)| r.inset(-4.0 * self.u).contains(x, y)).map(|(_, id)| *id);
                self.scroll_v = 0.0;
                self.drag = Some(Drag::Grid { y0: y, s0: self.scroll.x, moved: false });
            }
        }
    }

    pub fn pointer_up(&mut self, x: f32, y: f32) {
        self.idle = 0.0;
        if self.swallow { self.swallow = false; self.down = false; self.ptr = (x, y); return; }
        self.ptr = (x, y);
        self.down = false;
        self.dirty = true;
        self.trail.push((self.input_now(), x, y));
        let drag = self.drag.take();
        // da borda de baixo para cima, com as abas laterais abertas e nenhum app: volta para a aba do meio
        if self.screen == Screen::Home && !self.win_app_active() && (self.win.pane.target - 1.0).abs() > 0.01 {
            let u = self.u;
            if self.start.1 >= self.h as f32 - 40.0 * u && self.start.1 - y > 56.0 * u && (x - self.start.0).abs() < (self.start.1 - y) {
                self.win.pane.target = 1.0;
                self.pressed = None;
                return;
            }
        }
        if let Some(d @ (Drag::Top { .. } | Drag::Qs { .. } | Drag::Slider | Drag::VolSlider | Drag::PowerTap)) = drag {
            self.qs_pointer_up(x, y, d);
            self.pressed = None;
            return;
        }
        if let Some(d) = drag {
            if self.screen == Screen::Home && self.win_pointer_up(x, y, d) { self.pressed = None; return; }
        }
        match (self.screen, drag) {
            (Screen::Lock, Some(Drag::Lock { .. })) => {
                let (_, vy) = trail_velocity(&self.trail);
                let moved = (y - self.start.1).abs() > TAP_SLOP * self.u || self.lock.x > 0.01;
                let open = self.lock.x > 0.3 || (vy < -800.0 * self.u && moved);
                self.lock_dbg = alloc::format!("soltou lock={:.2} y={:.0} vy={:.0} -> {}", self.lock.x, y, vy, if open { "DESBLOQUEIA" } else { "volta (precisa > 0.3 ou deslize rapido)" });
                if open {
                    // solto no meio do caminho: termina em 333 ms (proporcional ao que falta), curva Fluent
                    let ms = fluent::START_FLYOUT.open_ms * (0.45 + 0.55 * (1.0 - self.lock.x).clamp(0.0, 1.0));
                    self.unlock_in(Some(ms));
                } else {
                    // Gesto incompleto: esconde a prévia do app antes de recolher o lock.
                    self.win_cancel_unlock_preview();
                    // volta com a mola; um toque sem arrastar dá um empurrãozinho (dica de que é para deslizar)
                    self.lock.tw = None;
                    self.lock.target = 0.0;
                    self.lock.v = if moved { 0.0 } else { 1.6 };
                }
            }
            (Screen::Home, Some(Drag::Grid { moved: false, .. })) => {
                if let Some(id) = self.pressed.take() {
                    let hit = self.hit_icons.iter().find(|(r, _)| r.inset(-4.0 * self.u).contains(x, y)).map(|(_, i)| *i);
                    if hit == Some(id) {
                        let r = self.hit_icons.iter().find(|(_, i)| *i == id).map(|(r, _)| *r).unwrap_or(Rect::new(x, y, 1.0, 1.0));
                        self.apps_drawer_target = 1.0;
                        self.apps_drawer_wait = 0.0;
                        self.search_focus = false;
                        self.win_open(id, r);
                    }
                } else if self.search_focus && !self.hit_search.is_some_and(|r| r.contains(x, y)) {
                    self.search_focus = false;
                }
            }
            (Screen::Home, Some(Drag::Grid { moved: true, .. })) => {
                // dedo parado antes de soltar => sem arremesso (evita "tranco")
                let idle = self.trail.iter().rev().nth(1).map_or(0.0, |t| self.input_now() - t.0);
                let (_, vy) = trail_velocity(&self.trail);
                let v = if idle > 0.07 { 0.0 } else { -vy };
                self.scroll_v = v.clamp(-9000.0 * self.u, 9000.0 * self.u);
            }
            _ => {}
        }
        self.pressed = None;
    }

    /// O sistema tomou o toque (ex.: ACTION_CANCEL): desfaz o gesto e volta ao estado de repouso, sem acionar nada.
    pub fn pointer_cancel(&mut self) {
        self.down = false;
        self.dirty = true;
        self.pressed = None;
        self.files_cancel_ui();
        let Some(d) = self.drag.take() else { return };
        match d {
            Drag::Lock { .. } => {
                self.win_cancel_unlock_preview();
                self.lock.target = if self.lock.target > 0.999 { 1.0 } else { 0.0 };
            }
            Drag::Top { .. } | Drag::Qs { .. } => {
                self.qs.p.target = if self.qs.open0 { 1.0 } else { 0.0 };
            }
            Drag::Grid { s0, .. } => { self.scroll_to(s0); }
            Drag::Pane { p0, .. } => { self.win.pane.target = p0.round().clamp(0.0, 2.0); }
            Drag::Cards { s0, .. } => {
                self.win.sw_scroll = s0.clamp(0.0, self.win.sw_max);
                self.win.sw_v = 0.0;
                self.win.pane.target = self.win.pane.x.round().clamp(0.0, 2.0);
            }
            Drag::AppEdge { .. } => {
                if let Some(i) = self.win_fg_index() { self.win.wins[i].t.target = 1.0; }
            }
            Drag::AppSwipe { .. } => self.win_swipe_cancel(),
            Drag::Slider | Drag::VolSlider | Drag::PowerTap | Drag::AppBtn(_) |
            Drag::AppBody | Drag::AppSlider | Drag::AppSettingsScroll | Drag::AppVol => {}
        }
    }

    pub fn button_state(&mut self, buttons: u8) {
        let left = buttons & 1 != 0;
        let (x, y) = self.ptr;
        if self.external_app_fullscreen().is_some() && !self.qs_is_open() && !self.power_menu_open() {
            if left && !self.down { self.wake_check(); }
            self.down = left;
            return;
        }
        if left && !self.down { self.pointer_down(x, y); }
        if !left && self.down { self.pointer_up(x, y); }
    }

    /// Teclas logicas (ja passadas pelo `KeyMap`).
    pub fn key(&mut self, k: Key) {
        self.dirty = true;
        if self.wake_check() { return; }
        // C30: app em tela cheia: as teclas são dele
        if self.external_app_fullscreen().is_some() { return; }
        if self.screen == Screen::Home && self.qs_key(k) { return; }
        if self.screen == Screen::Home && self.foreground() == Some(AppId::Settings) && self.settings_key(k) { return; }
        if self.screen == Screen::Home && self.foreground() == Some(AppId::Installer) && self.installer_key(k) { return; }
        if self.screen == Screen::Home && self.files_active() && self.files_key(k) { return; }
        if self.screen == Screen::Home && self.calc_active() && self.calc_key(k) { return; }
        if self.screen == Screen::Home && self.text_active() && self.text_key(k) { return; }
        if self.screen == Screen::Home && self.photos_active() && self.photos_key(k) { return; }
        if self.screen == Screen::Home && self.browser_active() && self.browser_key(k) { return; }
        if self.screen == Screen::Home && self.vids_active() && self.vids_key(k) { return; }
        match self.screen {
            Screen::Lock => {
                if matches!(k, Key::Enter | Key::Up | Key::Char(' ')) { self.unlock(); }
            }
            // FOCO: com um app em primeiro plano as teclas so valem para ele; nada vaza para a busca/grade de fundo
            // (digitar mudava a busca da home e Enter abria outro app); so Esc, que minimiza o app
            Screen::Home if self.win_app_active() && !matches!(k, Key::Escape) => {}
            Screen::Home => match k {
                Key::Escape => {
                    if self.win_app_active() { self.win_minimize(); }
                    else if self.win.pane.target != 1.0 { self.win.pane.target = 1.0; }
                    else if !self.search.is_empty() { self.search.clear(); self.recompute_scroll_limit(); self.scroll_to(0.0); }
                    else if self.search_focus { self.search_focus = false; }
                    else { self.lock_now(); }
                }
                Key::Backspace => { self.search.pop(); self.recompute_scroll_limit(); self.scroll_to(0.0); }
                Key::Char(c) if !c.is_control() && self.search.chars().count() < 40 => {
                    self.search.push(c);
                    self.search_focus = true;
                    self.recompute_scroll_limit();
                    self.scroll_to(0.0);
                }
                Key::Enter => {
                    if let [only] = self.filtered().as_slice() {
                        let id = only.id;
                        let r = self.hit_icons.iter().find(|(_, i)| *i == id).map(|(r, _)| *r).unwrap_or(Rect::new(self.w as f32 * 0.5 - 30.0, self.h as f32 * 0.5, 60.0, 60.0));
                        self.apps_drawer_target = 1.0;
                        self.apps_drawer_wait = 0.0;
                        self.search_focus = false;
                        self.win_open(id, r);
                    }
                }
                // um empurrão que percorre ~90 u com o atrito da rolagem (3,6/s)
                Key::Down => { if self.scroll.x < self.max_scroll { self.scroll_v = 324.0 * self.u; } }
                Key::Up => { if self.scroll.x > 0.0 { self.scroll_v = -324.0 * self.u; } }
                _ => {}
            },
        }
    }

    /// Evento bruto de tecla (scancode set 1): passa pelo mapa e vira `key`.
    pub fn raw_key(&mut self, code: u16, pressed: bool) {
        // Botoes fisicos que o firmware entrega como teclas do 8042 (E0 30 volume+, E0 2E volume-, E0 5E energia ACPI): visto no Surface Go 1
        // (volume+ chegou como 0x130). Volume-/energia: codigos padrao do conjunto 1, ainda NAO confirmados no aparelho.
        if matches!(code, 0x130 | 0x12E | 0x15E) { if pressed { self.hw_button_from(match code { 0x130 => 1, 0x12E => 2, _ => 0 }, 0); } return; }
        // C17: tecla Windows/Super (E0 5B / E0 5C) = "início": minimiza o app da frente mesmo quando ele é um processo
        // separado (Arquivos, Navegador) que fica com todas as outras teclas, Esc inclusive
        if matches!(code, 0x15B | 0x15C) { if pressed { self.home_key(); } return; }
        if let Some(k) = self.keys.feed(code, pressed) { self.key(k); }
    }

    /// Volta para a tela inicial: fecha o painel/menu Energia, minimiza o app da frente e limpa a busca.
    pub fn home_key(&mut self) {
        self.dirty = true;
        if self.wake_check() { return; }
        if self.screen != Screen::Home { return; }
        // C30: Super num app em tela cheia: ele volta para a janela (e é avisado do tamanho novo)
        if let Some(pid) = self.external_app_fullscreen() { self.set_external_app_fullscreen(pid, false); self.ext_mode_changes.push(pid); return; }
        if self.volume_warning_open() { self.vol_warn_answer(false); return; }
        if self.power_menu_open() { self.power_menu_hide(); return; }
        if self.qs_is_open() { self.close_qs(); return; }
        if self.win_app_active() { self.win_minimize(); }
        if !self.search.is_empty() { self.search.clear(); self.recompute_scroll_limit(); self.scroll_to(0.0); }
        self.search_focus = false;
    }

    // ───────────── tempo ─────────────
    pub fn update(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.time += dt;
        // C3.118: a grade de aplicativos faz parte permanente da Home; não existe gaveta retrátil.
        self.apps_drawer = 0.0;
        self.apps_drawer_target = 0.0;
        self.apps_drawer_wait = 0.0;
        self.idle_tick(dt);
        self.energy_tick();
        self.osk_follow_window();
        if self.osk_animating() { self.dirty = true; }
        self.web_tick();
        self.files_tick();
        self.media_remote_tick();
        self.browser_media_sync();
        self.browser_js_update();
        if self.browser_scrolling() { self.browser_fling(dt); }
        self.video_update(dt);
        self.vids_fs_update(dt); // C28
        // C22.9: a bateria piscando/carregando muda só o ícone dela: redesenha só aquele canto (antes: a tela inteira 10x/s)
        if self.battery.map_or(false, |b| b.blinking()) && self.blink_on() != self.blink_drawn { let r = self.status_icons_rect(); self.request_redraw_rect(r); }
        if self.battery.map_or(false, |b| b.charging) && self.charge_step() != self.charge_drawn { let r = self.status_icons_rect(); self.request_redraw_rect(r); }
        self.music_update(dt);
        if self.lock.update(dt) { self.dirty = true; }
        if self.screen == Screen::Lock && self.lock.x >= 0.999 && self.lock.target >= 0.999 && self.drag.is_none() {
            self.screen = Screen::Home;
            self.recompute_scroll_limit();
            self.scroll_to(0.0);
            self.dirty = true;
        }
        // os ícones entram em cascata enquanto o bloqueio sobe (mesma regra do original: zera abaixo de 5%, corre acima de 20%)
        if self.lock.x < 0.05 { self.enter_t = 0.0; } else if self.lock.x > 0.2 && self.enter_t < 2.0 { self.enter_t += dt; self.dirty = true; }
        if self.scroll_physics(dt) { self.dirty = true; }
        if self.win_switcher_physics(dt) { self.dirty = true; }
        if self.qs_update(dt) { self.dirty = true; }
        self.win_update(dt);
        self.files_update(dt);
        self.vids_sel_update(dt); // C27.5
        if let Some((_, ttl)) = self.toast.as_mut() {
            *ttl -= dt;
            self.dirty = true;
            if *ttl <= 0.0 { self.toast = None; }
        }
        if self.vol_hud_t > 0.0 {
            self.vol_hud_t -= dt;
            self.dirty = true;
            if self.vol_hud_t <= 0.0 { self.vol_hud.animate_motion(0.0, fluent::FLYOUT); }
        }
        if self.vol_hud.update(dt) { self.dirty = true; }
        if self.screen == Screen::Lock { self.dirty = true; }
    }

    /// Física da rolagem da grade (igual ao original): atrito exponencial integrado de forma exata e, fora das bordas, mola crítica.
    fn scroll_physics(&mut self, dt: f32) -> bool {
        if matches!(self.drag, Some(Drag::Grid { moved: true, .. })) { return false; }
        let (mut x, mut v) = (self.scroll.x, self.scroll_v);
        let busy = fling_step(&mut x, &mut v, self.max_scroll, dt, self.u);
        self.scroll.x = x;
        self.scroll_v = v;
        busy
    }

    // ───────────── desenho ─────────────
    fn icon_sprite(&mut self, id: AppId, cx: f32, cy: f32, size: f32, scale: f32, alpha: f32, press: f32) {
        let variant = match id {
            AppId::Clock => self.civil.hour * 60 + self.civil.min,
            AppId::Calendar => self.civil.day,
            _ => 0,
        };
        let key = (id, size.round() as u32, variant);
        if self.sprites.len() > 160 { self.sprites.clear(); }
        if !self.sprites.contains_key(&key) {
            let m = (size * 1.5).ceil() as usize;
            let ic = IconCtx { hour: self.civil.hour as f32, min: self.civil.min as f32, sec: self.civil.sec as f32, day: self.civil.day, wday: WD_ABBR[self.civil.wday % 7] };
            let fonts = &mut self.fonts;
            let off = (m as f32 - size) / 2.0;
            let sp = Sprite::capture(m, m, |c| draw_icon(c, fonts, id, Rect::new(off, off, size, size), 1.0, 0.0, &ic));
            self.sprites.insert(key, sp);
        }
        self.cv.blit_sprite(&self.sprites[&key], cx, cy, scale, alpha, 1.0 - 0.35 * press);
    }

    /// Papel de parede ja escurecido por `a` (uma passada so; com `a` ~ 0 e so a copia).
    pub(super) fn draw_wall_dark(&mut self, a: f32) {
        if a <= 0.002 { self.draw_wall(0); } else { self.cv.copy_darkened_from(&self.wall, a); }
    }

    fn draw_wall(&mut self, dy: i32) {
        // linha `y` do papel vai para a linha `y + dy` da tela (dentro do clip: redesenho parcial)
        self.cv.copy_rows_from(&self.wall, -dy);
    }

    /// O canvas do último `render` (sem redesenhar).
    pub fn canvas(&self) -> &Canvas { &self.cv }
    /// C30: o app em tela cheia cobre a tela: 1:1 quando a superfície tem o tamanho da tela (o caso normal, depois do
    /// `KIND_RESIZE`), senão escala pelo vizinho mais próximo com a tabela de colunas calculada uma vez por quadro.
    fn draw_external_fullscreen(&mut self) {
        let Some(s) = self.external_app_surfaces.last() else { return };
        if s.width == 0 || s.height == 0 || s.pixels.len() < s.width * s.height { return; }
        let (w, h) = (self.w, self.h);
        let cl = self.cv.get_clip();
        let (x0, y0) = (cl.0.max(0) as usize, cl.1.max(0) as usize);
        let (x1, y1) = ((cl.2.max(0) as usize).min(w), (cl.3.max(0) as usize).min(h));
        if x0 >= x1 || y0 >= y1 { return; }
        if s.width == w && s.height == h {
            for y in y0..y1 {
                let src = &s.pixels[y * w + x0..y * w + x1];
                let dst = &mut self.cv.px[y * w + x0..y * w + x1];
                for (d, p) in dst.iter_mut().zip(src) { *d = 0xFF00_0000 | (p & 0x00FF_FFFF); }
            }
            return;
        }
        let cols: Vec<usize> = (x0..x1).map(|x| ((x * s.width) / w).min(s.width - 1)).collect();
        for y in y0..y1 {
            let sy = ((y * s.height) / h).min(s.height - 1);
            let row = &s.pixels[sy * s.width..sy * s.width + s.width];
            let dst = &mut self.cv.px[y * w + x0..y * w + x1];
            for (d, &sx) in dst.iter_mut().zip(&cols) { *d = 0xFF00_0000 | (row[sx] & 0x00FF_FFFF); }
        }
    }

    fn draw_external_app_surface(&mut self) {
        let u = self.u; let screen_w = self.w as f32; let screen_h = self.h as f32;
        let ww = screen_w * 0.76; let wh = screen_h * 0.68; let bar = 42.0 * u;
        for i in 0..self.external_app_surfaces.len() {
            let offset = i as f32 * 26.0 * u;
            let wx = ((screen_w - ww) * 0.5 + offset).min((screen_w - ww - 8.0*u).max(8.0*u));
            let wy = (screen_h * 0.10 + offset).min((screen_h - wh - 8.0*u).max(8.0*u));
            let s = &self.external_app_surfaces[i];
            let outer = Rect::new(wx, wy, ww, wh);
            self.cv.shadow(outer, 18.0*u, 22.0*u, 7.0*u, 0x9900_0000);
            self.cv.rrect(outer, 18.0*u, Paint::Solid(rgb(24, 27, 34)), 1.0);
            self.cv.rrect(Rect::new(wx, wy, ww, bar + 8.0*u), 18.0*u, Paint::Solid(rgb(38, 43, 53)), 1.0);
            self.cv.text(&mut self.fonts, Weight::Semi, 15.0*u, &s.title, wx + 18.0*u, wy + 27.0*u, Align::Left, rgb(245, 247, 250));
            let content = Rect::new(wx + 8.0*u, wy + bar, ww - 16.0*u, wh - bar - 8.0*u);
            self.cv.rrect(content, 7.0*u, Paint::Solid(rgb(8, 10, 14)), 1.0);
            let cl = self.cv.get_clip();
            let x0 = (content.x.max(0.0) as usize).max(cl.0.max(0) as usize); let y0 = (content.y.max(0.0) as usize).max(cl.1.max(0) as usize);
            let x1 = ((content.x + content.w).min(screen_w).max(0.0) as usize).min(cl.2.max(0) as usize);
            let y1 = ((content.y + content.h).min(screen_h).max(0.0) as usize).min(cl.3.max(0) as usize);
            if s.width > 0 && s.height > 0 {
                for y in y0..y1 { let sy = (((y as f32 + 0.5 - content.y) * s.height as f32 / content.h).max(0.0) as usize).min(s.height-1);
                    for x in x0..x1 { let sx = (((x as f32 + 0.5 - content.x) * s.width as f32 / content.w).max(0.0) as usize).min(s.width-1);
                        self.cv.px[y*self.w+x] = 0xFF00_0000 | (s.pixels[sy*s.width+sx] & 0x00FF_FFFF);
                    }
                }
            }
        }
    }


    pub fn render(&mut self) -> &Canvas {
        // C22.9: redesenho parcial (só a área pedida; nada de vídeo na tela, que tem regras próprias de buraco/plano)
        // C22.9: com o plano de vídeo na tela, o parcial só vale fora dele (a barra de progresso embaixo do vídeo)
        // C22.10: várias áreas; o Compasso (custo por passada contra custo por pixel) decide quais viram uma passada só
        let mut plan: Vec<(i32, i32, i32, i32)> = Vec::new();
        if !self.dirty {
            let rects = self.pixel_rects();
            let over_plane = self.video_plane().is_some_and(|(px, py, pw, ph)| rects.iter().any(|p| p.0 < (px + pw) as i32 && p.2 > px as i32 && p.1 < (py + ph) as i32 && p.3 > py as i32));
            if !over_plane { crate::compasso::planejar_dano(&rects, self.damage_costs.0, self.damage_costs.1, &mut plan); }
        }
        self.dirty_rects.clear();
        let partial = !plan.is_empty();
        self.last_damage = plan.iter().copied().reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        if partial { self.frames_partial += 1; } else { self.frames_full += 1; }
        self.video_plane_begin();
        if partial {
            for &r in &plan { self.cv.set_limit(Some(r)); self.draw_scene(); }
        } else {
            self.cv.set_limit(None);
            self.draw_scene();
        }
        self.last_rects = plan;
        self.dirty = false;
        self.video_plane_finish(partial); // C3.121: depois de TUDO desenhado; pode pedir redesenho (dirty) se algo cobriu o vídeo
        self.cv.set_limit(None);
        &self.cv
    }

    /// Uma passada do quadro (dentro do limite do canvas).
    fn draw_scene(&mut self) {
        let (w, h, u) = (self.w as f32, self.h as f32, self.u);
        // C27.6: painel andando: o fundo vem pronto (e os toques dos ícones de baixo ficam como estavam)
        let pronto = self.qs_fundo_pronto(self.cv.sem_limite());
        if !pronto { self.hit_icons.clear(); self.hit_search = None; }
        // a home fica por baixo enquanto a tela de bloqueio sobe ou desce (como no original); a camada do bloqueio vem por cima
        if !pronto && (self.screen == Screen::Home || self.lock.x > 0.001) {
            // C22.9: app aberto em tela cheia (parado) cobre tudo: a home e as outras janelas por baixo não aparecem
            if self.external_app_fullscreen().is_some() && self.screen == Screen::Home {
                // C30: app .fer em tela cheia: nada da home nem das outras janelas aparece por baixo
                self.draw_external_fullscreen();
            } else {
                if self.win_covers_screen() { self.win.cards.clear(); self.win.close_all = None; } else { self.draw_home_panes(w, h, u); }
                self.draw_windows();
                self.draw_external_app_surface();
            }
            self.draw_osk();
            self.qs_fundo_guarda(w, h);
        }
        if self.screen == Screen::Lock { self.draw_lock(w, h, u); }
        if self.external_app_fullscreen().is_none() { self.draw_status(w, u); }
        // C28: vídeo em tela cheia (ou abrindo/fechando) cobre também a barra de status
        self.draw_vids_fullscreen();
        self.draw_qs();
        self.draw_power_menu();
        self.draw_vol_warn();
        self.draw_power_pending();
        self.draw_toast(w, h, u);
        self.draw_vol_hud(w, u);
        if self.cursor_visible { self.draw_cursor(u); }
    }

    fn draw_lock(&mut self, w: f32, h: f32, u: f32) {
        let p = self.lock.x.clamp(0.0, 1.0);
        let dy = -(p * h) as i32;
        // fundo: o papel de parede desliza para cima e a home aparece por baixo
        self.draw_wall(dy);
        let alpha = (1.0 - p * 1.4).clamp(0.0, 1.0);
        let oy = dy as f32;
        let hhmm = self.civil.hhmm();
        let y0 = h * 0.15 + oy * 0.5;
        self.cv.text(&mut self.fonts, Weight::Light, 112.0 * u, &hhmm, w * 0.5, y0, Align::Center, fade(TEXT, alpha));
        let date = format!("{}, {}", WEEKDAYS[self.civil.wday % 7], self.civil.date_long());
        self.cv.text(&mut self.fonts, Weight::Regular, 19.0 * u, &date, w * 0.5, y0 + 136.0 * u, Align::Center, fade(rgb(0xb8, 0xb8, 0xc4), alpha));
        let bob = (self.time * 3.0).sin() * 4.0 * u;
        let (cx, cy) = (w * 0.5, h - 92.0 * u + oy * 1.2 + bob);
        self.cv.polyline(&[(cx - 12.0 * u, cy + 5.0 * u), (cx, cy - 6.0 * u), (cx + 12.0 * u, cy + 5.0 * u)], 3.0 * u, fade(WHITE, alpha * 0.85));
        self.cv.text(&mut self.fonts, Weight::Regular, 14.0 * u, "Deslize para cima para desbloquear", cx, h - 66.0 * u + oy * 1.2, Align::Center, fade(DIM, alpha));
        if self.lock_cfg.notif { self.draw_lock_notices(w, h, u, y0 + 186.0 * u, alpha); }
    }

    /// Cartões na tela de bloqueio (só com "Notificações na tela de bloqueio" ligado): a música tocando e as notificações
    /// mais recentes, até onde couber acima da dica de deslizar.
    fn draw_lock_notices(&mut self, w: f32, h: f32, u: f32, top: f32, alpha: f32) {
        let cw = (w - 48.0 * u).min(520.0 * u);
        let x = (w - cw) * 0.5;
        let ch = 62.0 * u;
        let bottom = h - 120.0 * u;
        let mut y = top;
        let mut cards: Vec<(String, String, String, bool)> = Vec::new();
        if let Some(t) = self.music.current().filter(|_| self.music.playing) {
            let who = if t.artist.trim().is_empty() || t.artist == "Desconhecido" { String::new() } else { format!(" — {}", t.artist.trim()) };
            cards.push(("Tocando agora".into(), format!("{}{}", t.title, who), String::new(), true));
        }
        for n in &self.notices { cards.push((n.title.clone(), n.body.clone(), n.hhmm.clone(), false)); }
        for (title, body, hhmm, music) in cards {
            if y + ch > bottom { break; }
            let r = Rect::new(x, y, cw, ch);
            self.cv.rrect(r, 16.0 * u, Paint::Solid(argb(175, 18, 18, 24)), alpha);
            let ix = r.x + 30.0 * u;
            if music {
                self.cv.circle(ix, r.cy(), 15.0 * u, Paint::Solid(ACCENT), alpha);
                self.cv.tri((ix - 4.0 * u, r.cy() - 7.0 * u), (ix - 4.0 * u, r.cy() + 7.0 * u), (ix + 7.0 * u, r.cy()), fade(WHITE, alpha));
            } else {
                self.cv.circle(ix, r.cy(), 15.0 * u, Paint::Solid(rgb(0x3a, 0x40, 0x4c)), alpha);
                self.cv.rrect(Rect::new(ix - 1.5 * u, r.cy() - 8.0 * u, 3.0 * u, 10.0 * u), 1.5 * u, Paint::Solid(WHITE), alpha);
                self.cv.circle(ix, r.cy() + 6.5 * u, 1.8 * u, Paint::Solid(WHITE), alpha);
            }
            let tx = r.x + 58.0 * u;
            let tw = r.w - 70.0 * u - if hhmm.is_empty() { 0.0 } else { 50.0 * u };
            let t1 = self.fonts.fit(Weight::Semi, 15.0 * u, &title, tw);
            let t2 = self.fonts.fit(Weight::Regular, 13.0 * u, &body, r.w - 70.0 * u);
            self.cv.text(&mut self.fonts, Weight::Semi, 15.0 * u, &t1, tx, r.y + 11.0 * u, Align::Left, fade(TEXT, alpha));
            self.cv.text(&mut self.fonts, Weight::Regular, 13.0 * u, &t2, tx, r.y + 33.0 * u, Align::Left, fade(rgb(0xc0, 0xc0, 0xcc), alpha));
            if !hhmm.is_empty() { self.cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, &hhmm, r.x + r.w - 16.0 * u, r.y + 12.0 * u, Align::Right, fade(DIM, alpha)); }
            y += ch + 10.0 * u;
        }
    }

    fn draw_apps(&mut self, w: f32, h: f32, u: f32) {
        // Home simplificada: somente busca no topo e grade de aplicativos.
        // C3.122: a busca pertence ao painel do meio. Ela desliza junto com a grade (`self.ox`) ao trocar de painel e NAO
        // rola com a grade: fica fixa no topo enquanto os icones passam por baixo (recortados abaixo dela).
        self.hit_search = None;
        let sw = (w - 30.0 * u).min(560.0 * u);
        let sr = Rect::new(self.ox + (w - sw) / 2.0, 54.0 * u, sw, 43.0 * u);
        if self.ox.abs() < 1.0 { self.hit_search = Some(sr); }
        self.cv.shadow(sr, 22.0 * u, 8.0 * u, 3.0 * u, argb(90, 0, 0, 0));
        self.cv.rrect(sr, 22.0 * u, Paint::Solid(argb(225, 0x0f, 0x11, 0x16)), 1.0);
        if self.search_focus && crate::theme::ferstyle() {
            // C32: FerStyle: a busca em foco ganha o brilho azul do espécime
            self.cv.rrect_stroke(sr.inset(-2.0 * u), 24.0 * u, 3.0 * u, argb(70, 0x00, 0x7a, 0xff));
        }
        self.cv.rrect_stroke(sr, 22.0 * u, if crate::theme::ferstyle() && self.search_focus { 1.8 * u } else { 1.2 }, if self.search_focus { ACCENT } else { argb(42, 255, 255, 255) });
        let (mx, my) = (sr.x + 27.0 * u, sr.cy() - 2.0 * u);
        self.cv.ring(mx, my, 7.0 * u, 2.0 * u, DIM);
        self.cv.line(mx + 5.0 * u, my + 5.0 * u, mx + 11.0 * u, my + 11.0 * u, 2.2 * u, DIM);
        let tx = sr.x + 50.0 * u;
        if self.search.is_empty() { self.cv.text(&mut self.fonts, Weight::Regular, 16.0 * u, "Buscar apps…", tx, sr.y + 12.0 * u, Align::Left, DIM); }
        else { let q = self.search.clone(); self.cv.text(&mut self.fonts, Weight::Regular, 16.0 * u, &q, tx, sr.y + 12.0 * u, Align::Left, TEXT); }
        let list = self.filtered();
        let (_, _, size) = self.cell();
        let grid_top = self.apps_grid_top();
        let area = Rect::new(self.ox, grid_top, w, (h - grid_top - 8.0 * u).max(0.0));
        let saved = self.cv.get_clip();
        self.cv.clip_intersect(area);
        for (i, a) in list.iter().enumerate() {
            let r = self.icon_rect(i, self.scroll.x);
            if r.y + r.h < area.y - 10.0 || r.y > area.y + area.h { continue; }
            self.hit_icons.push((r, a.id));
            let pressed = self.pressed == Some(a.id);
            self.icon_sprite(a.id, r.cx(), r.cy(), size, if pressed { 0.92 } else { 1.0 }, 1.0, if pressed { 1.0 } else { 0.0 });
            self.cv.text(&mut self.fonts, Weight::Regular, 13.0 * u, a.name, r.cx(), r.y + size + 9.0 * u, Align::Center, rgb(0xee, 0xee, 0xf4));
        }
        if list.is_empty() { self.cv.text(&mut self.fonts, Weight::Regular, 16.0 * u, "Nenhum app encontrado", self.ox + w * 0.5, area.y + 50.0 * u, Align::Center, DIM); }
        self.cv.set_clip_raw(saved);
    }

    /// Fase do piscar (0,5 s aceso, 0,5 s apagado).
    fn blink_on(&self) -> bool { (self.time * 2.0) as u32 % 2 == 0 }

    /// Passo da animacao de carga: 16 quadros por ciclo de 1,6 s (10 quadros/s).
    fn charge_step(&self) -> u32 { (self.time * 10.0) as u32 % 16 }

    fn draw_status(&mut self, w: f32, u: f32) {
        let col = argb(235, 255, 255, 255);
        self.cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, "Fer", 14.0 * u, 9.0 * u, Align::Left, argb(170, 255, 255, 255));
        let mut right = w - 14.0 * u;
        if self.screen == Screen::Home {
            let t = self.civil.hhmm();
            let tw = self.cv.text(&mut self.fonts, Weight::Semi, 14.0 * u, &t, w - 14.0 * u, 8.0 * u, Align::Right, col);
            right -= tw.max(0.0) + 14.0 * u;
        }
        if let Some(b) = self.battery { right = self.draw_battery(b, right, u); }
        self.draw_wifi_status(right, u);
    }

    /// Ícone de Wi-Fi na barra de status, à esquerda da porcentagem da bateria: leque de 3 arcos + ponto aceso conforme
    /// o sinal quando conectado; apagado (contorno) procurando/conectando; riscado com o rádio desligado. Sem chip, nada.
    fn draw_wifi_status(&mut self, right: f32, u: f32) {
        use netcore::proto::wifi as pw;
        let wf = &self.settings.wifi;
        let Some(st) = wf.state.filter(|&s| s != pw::S_NO_CHIP) else { return };
        let (cx, cy) = (right - 13.0 * u, 22.5 * u);
        let on_c = argb(235, 255, 255, 255);
        let dim = argb(80, 255, 255, 255);
        // quantos elementos acesos (ponto + 3 arcos) para 0..4 barras
        let lit = match st {
            pw::S_LINK | pw::S_ONLINE => (pw::bars(wf.rssi) as usize).max(1),
            _ => 0,
        };
        let off = st == pw::S_OFF || st == pw::S_FAILED;
        for (i, r) in [5.0f32, 9.0, 13.0].iter().enumerate() {
            let c = if i + 2 <= lit { on_c } else { dim };
            self.cv.arc(cx, cy, r * u, -core::f32::consts::FRAC_PI_2 - 0.78, -core::f32::consts::FRAC_PI_2 + 0.78, 2.0 * u, c);
        }
        self.cv.circle(cx, cy - 0.5 * u, 1.9 * u, Paint::Solid(if lit >= 1 { on_c } else { dim }), 1.0);
        if off { self.cv.line(cx - 9.0 * u, cy - 12.0 * u, cx + 8.0 * u, cy + 1.0 * u, 1.8 * u, argb(220, 255, 255, 255)); }
    }

    /// Icone de bateria em 4 segmentos (verde, laranja, laranja-avermelhado, vermelho), raio quando carregando e piscando quando vermelha.
    /// Devolve onde termina (à esquerda) o que desenhou, para o ícone de Wi-Fi vir logo antes.
    fn draw_battery(&mut self, b: BatteryInfo, right: f32, u: f32) -> f32 {
        let on = self.blink_on();
        self.blink_drawn = on;
        self.charge_drawn = self.charge_step();
        let (bw, bh, y) = (26.0 * u, 13.0 * u, 9.0 * u);
        let x = right - bw - 3.0 * u;
        let segs = b.segments();
        let color = match segs { 4 => rgb(0x34, 0xc7, 0x59), 3 => rgb(0xff, 0x9f, 0x0a), 2 => rgb(0xff, 0x6a, 0x1a), _ => rgb(0xff, 0x3b, 0x30) };
        let shown = !b.blinking() || on;
        let txt = format!("{}%", b.pct);
        let tcol = if shown { argb(230, 255, 255, 255) } else { argb(70, 255, 255, 255) };
        let tw = self.cv.text(&mut self.fonts, Weight::Regular, 12.0 * u, &txt, x - 6.0 * u, y - 1.5 * u, Align::Right, tcol);
        let left = x - 6.0 * u - tw.max(0.0) - 6.0 * u;
        let body = Rect::new(x, y, bw, bh);
        let edge = if shown { argb(235, 255, 255, 255) } else { argb(90, 255, 255, 255) };
        self.cv.rrect_stroke(body, 3.0 * u, 1.3 * u, edge);
        self.cv.rrect(Rect::new(x + bw + 1.0 * u, y + 4.0 * u, 2.2 * u, bh - 8.0 * u), 1.0 * u, Paint::Solid(edge), 1.0);
        if shown {
            let pad = 2.2 * u;
            let gap = 1.4 * u;
            let sw = (bw - 2.0 * pad - 3.0 * gap) / 4.0;
            let alpha = b.charge_alpha(self.charge_drawn as f32 / 16.0);
            // o segmento que esta enchendo ja usa a cor do nivel que vai alcancar
            let next = match segs + 1 { 4 => rgb(0x34, 0xc7, 0x59), 3 => rgb(0xff, 0x9f, 0x0a), _ => rgb(0xff, 0x6a, 0x1a) };
            for i in 0..4usize {
                if alpha[i] <= 0.0 { continue; }
                let sx = x + pad + i as f32 * (sw + gap);
                let c = if i < segs as usize { color } else { next };
                self.cv.rrect(Rect::new(sx, y + pad, sw, bh - 2.0 * pad), 1.0 * u, Paint::Solid(c), alpha[i]);
            }
        }
        if b.charging {
            // raio: contorno escuro (5 deslocamentos) + corpo branco; 2 pecas convexas
            let k = 0.72 * u;
            let (ox, oy) = (x + bw / 2.0 - 5.0 * k, y + bh / 2.0 - 7.0 * k);
            const PARTS: [&[(f32, f32)]; 2] = [&[(7.0, 0.0), (1.0, 8.0), (5.0, 8.0), (6.0, 5.0)], &[(6.0, 5.0), (3.0, 14.0), (10.0, 5.0)]];
            let part = |dx: f32, dy: f32| -> Vec<Vec<(f32, f32)>> {
                PARTS.iter().map(|p| {
                    let mut v: Vec<(f32, f32)> = p.iter().map(|&(px, py)| (ox + px * k + dx, oy + py * k + dy)).collect();
                    let area: f32 = (0..v.len()).map(|i| { let (a, c) = (v[i], v[(i + 1) % v.len()]); a.0 * c.1 - c.0 * a.1 }).sum();
                    if area < 0.0 { v.reverse(); }
                    v
                }).collect()
            };
            for (dx, dy) in [(-1.0f32, 0.0f32), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] { self.cv.polys(&part(dx * u * 0.8, dy * u * 0.8), argb(210, 0, 0, 0), 1.0); }
            self.cv.polys(&part(0.0, 0.0), argb(255, 255, 255, 255), 1.0);
        }
        left
    }

    fn draw_toast(&mut self, w: f32, h: f32, u: f32) {
        let Some((msg, ttl)) = self.toast.clone() else { return };
        let a = (ttl / 0.3).clamp(0.0, 1.0);
        let tw = self.fonts.width(Weight::Regular, 15.0 * u, &msg) + 40.0 * u;
        let r = Rect::new((w - tw) / 2.0, h - 96.0 * u - (1.0 - a) * 12.0 * u, tw, 44.0 * u);
        self.cv.shadow(r, 22.0 * u, 10.0 * u, 4.0 * u, argb((120.0 * a) as u8, 0, 0, 0));
        self.cv.rrect(r, 22.0 * u, Paint::Solid(fade(rgb(0x26, 0x26, 0x2c), a)), 1.0);
        self.cv.rrect_stroke(r, 22.0 * u, 1.0, argb((50.0 * a) as u8, 255, 255, 255));
        self.cv.text(&mut self.fonts, Weight::Regular, 15.0 * u, &msg, r.cx(), r.y + 13.0 * u, Align::Center, fade(TEXT, a));
    }

    fn draw_cursor(&mut self, u: f32) {
        let u = u * 1.3; // o cursor e maior que a escala da interface (precisa ser achado rapido)
        let (x, y) = self.ptr;
        // A seta e concava: `polys` so aceita convexos, entao ela vai em 4 pecas convexas.
        const PARTS: [&[(f32, f32)]; 4] = [
            &[(0.0, 0.0), (0.0, 17.0), (4.2, 13.2)],
            &[(0.0, 0.0), (4.2, 13.2), (6.9, 12.3)],
            &[(0.0, 0.0), (6.9, 12.3), (12.4, 12.3)],
            &[(4.2, 13.2), (7.2, 20.0), (9.8, 18.9), (6.9, 12.3)],
        ];
        let part = |pts: &[(f32, f32)], ox: f32, oy: f32| -> Vec<(f32, f32)> {
            let mut v: Vec<(f32, f32)> = pts.iter().map(|&(px, py)| (x + (px + ox) * u, y + (py + oy) * u)).collect();
            // `polys` quer sentido horario na tela: inverte se a area com sinal for negativa
            let area: f32 = (0..v.len()).map(|i| { let (a, b) = (v[i], v[(i + 1) % v.len()]); a.0 * b.1 - b.0 * a.1 }).sum();
            if area < 0.0 { v.reverse(); }
            v
        };
        for (ox, oy) in [(-1.2f32, 0.0f32), (1.2, 0.0), (0.0, -1.2), (0.0, 1.2), (1.0, 1.0)] {
            let outline: Vec<Vec<(f32, f32)>> = PARTS.iter().map(|p| part(p, ox, oy)).collect();
            self.cv.polys(&outline, argb(190, 0, 0, 0), 1.0);
        }
        let body: Vec<Vec<(f32, f32)>> = PARTS.iter().map(|p| part(p, 0.0, 0.0)).collect();
        self.cv.polys(&body, WHITE, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> Shell {
        let mut s = Shell::new(320, 480);
        s.set_unix_time(1_793_795_415);
        s
    }
    fn settle(s: &mut Shell) { for _ in 0..400 { s.update(1.0 / 60.0); } }

    #[test]
    fn c3120_with_wallpaper_matches_new_then_set_wallpaper_without_a_second_render() {
        for i in [0usize, wallpaper::COUNT - 1, wallpaper::COUNT + 7] {
            let mut a = Shell::new(320, 480);
            a.set_wallpaper(i);
            let mut b = Shell::with_wallpaper(320, 480, i);
            assert_eq!(a.wallpaper(), b.wallpaper(), "indice {i}");
            assert!(a.wall.px == b.wall.px, "mesmos pixels para o indice {i}");
            assert_eq!(b.take_wallpaper_change(), None, "nada pendente para salvar: o indice veio do arquivo");
        }
    }

    #[test]
    fn c224_foto_do_papel_de_parede_sai_para_gravar_e_volta_sem_pedir_de_novo() {
        let mut a = Shell::new(320, 480);
        assert!(a.wallpaper_image().is_none(), "predefinido: nada de foto para gravar");
        let mut foto = Canvas::new(40, 30);
        for (i, p) in foto.px.iter_mut().enumerate() { *p = 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) & 0xFFFFFF; }
        a.set_wallpaper_image(foto.clone());
        assert_eq!(a.take_wallpaper_change(), Some(wallpaper::COUNT));
        let salva = a.wallpaper_image().expect("a foto vai para o disco").clone();
        assert!(salva.px == foto.px);
        // no boot seguinte: o indice "foto" no arquivo + a imagem gravada
        let mut b = Shell::with_wallpaper(320, 480, wallpaper::COUNT);
        b.restore_wallpaper_image(salva);
        assert_eq!(b.wallpaper(), wallpaper::COUNT);
        assert!(b.wall.px == a.wall.px, "mesma tela que antes de reiniciar");
        assert_eq!(b.take_wallpaper_change(), None, "veio do arquivo: nao grava de novo");
        b.set_wallpaper(2);
        assert!(b.wallpaper_image().is_none());
    }

    #[test]
    fn starts_locked_and_a_short_drag_snaps_back() {
        let mut s = shell();
        assert_eq!(s.screen(), Screen::Lock);
        s.pointer_down(160.0, 400.0);
        s.pointer_move(160.0, 380.0);
        s.pointer_up(160.0, 380.0);
        settle(&mut s);
        assert_eq!((s.screen(), s.lock_progress()), (Screen::Lock, 0.0));
    }

    #[test]
    fn swipe_up_unlocks_and_swipe_down_from_the_top_opens_the_quick_settings() {
        let mut s = shell();
        s.pointer_down(160.0, 450.0);
        s.pointer_move(160.0, 300.0);
        s.pointer_move(160.0, 100.0);
        s.pointer_up(160.0, 100.0);
        settle(&mut s);
        assert_eq!(s.screen(), Screen::Home);
        s.pointer_down(100.0, 5.0);
        s.pointer_move(100.0, 200.0);
        s.pointer_up(100.0, 300.0);
        settle(&mut s);
        assert_eq!(s.screen(), Screen::Home, "puxar de cima abre o painel; nao bloqueia mais");
        assert!(s.qs_is_open());
    }

    #[test]
    fn keyboard_unlocks_and_escape_locks() {
        let mut s = shell();
        s.key(Key::Char('x'));
        settle(&mut s);
        assert_eq!(s.screen(), Screen::Lock, "tecla qualquer nao desbloqueia");
        s.key(Key::Enter);
        settle(&mut s);
        assert_eq!(s.screen(), Screen::Home);
        s.key(Key::Escape);
        assert_eq!(s.screen(), Screen::Lock);
    }

    fn home() -> Shell {
        let mut s = shell();
        s.key(Key::Enter);
        settle(&mut s);
        s.render();
        s
    }

    #[test]
    fn typing_filters_apps_ignoring_accents_and_escape_clears() {
        let mut s = home();
        let all = s.filtered().len();
        assert_eq!(all, APPS.len());
        for c in "relogio".chars() { s.key(Key::Char(c)); }
        assert_eq!(s.filtered().len(), 1);
        assert_eq!(s.filtered()[0].id, AppId::Clock);
        s.key(Key::Backspace);
        assert_eq!(s.search_text(), "relogi");
        s.key(Key::Escape);
        assert_eq!((s.search_text(), s.filtered().len(), s.screen()), ("", all, Screen::Home));
        s.key(Key::Char('z'));
        s.key(Key::Char('z'));
        s.key(Key::Char('z'));
        assert_eq!(s.filtered().len(), 0);
        s.render();
    }

    #[test]
    fn search_text_is_bounded() {
        let mut s = home();
        for _ in 0..500 { s.key(Key::Char('a')); }
        assert_eq!(s.search_text().len(), 40);
    }

    #[test]
    fn tapping_an_icon_opens_its_window_but_dragging_does_not() {
        let mut s = home();
        s.render();
        let (r, id) = s.hit_icons[0];
        s.pointer_down(r.cx(), r.cy());
        assert!(s.pressed.is_some(), "o icone aparece pressionado enquanto o dedo esta sobre ele");
        s.pointer_up(r.cx(), r.cy());
        assert_eq!((s.windows_open(), s.foreground()), (1, Some(id)));
        // arrastar nao e toque
        let mut s = home();
        s.render();
        let (r, _) = s.hit_icons[0];
        s.pointer_down(r.cx(), r.cy());
        s.pointer_move(r.cx(), r.cy() - 60.0);
        assert!(s.pressed.is_none(), "ao virar arrasto o icone solta o estado de pressionado");
        s.pointer_up(r.cx(), r.cy() - 60.0);
        assert_eq!(s.windows_open(), 0);
    }

    #[test]
    fn relative_mouse_motion_is_clamped_to_the_screen() {
        let mut s = shell();
        s.pointer_move_rel(-10_000.0, -10_000.0);
        assert_eq!(s.pointer(), (0.0, 0.0));
        s.pointer_move_rel(10_000.0, 10_000.0);
        assert_eq!(s.pointer(), (319.0, 479.0));
        // botao esquerdo gera down/up
        s.button_state(1);
        assert!(s.down);
        s.button_state(0);
        assert!(!s.down);
    }

    #[test]
    fn rendering_never_panics_across_screens_and_sizes() {
        for (w, h) in [(64, 64), (200, 120), (320, 480), (800, 600), (1024, 768)] {
            let mut s = Shell::new(w, h);
            s.set_unix_time(1_793_795_415);
            s.render();
            s.key(Key::Enter);
            for _ in 0..120 { s.update(1.0 / 60.0); s.render(); }
            s.key(Key::Char('c'));
            s.pointer_move_rel(5.0, 5.0);
            s.pointer_down(10.0, 10.0);
            s.pointer_up(10.0, 10.0);
            s.render();
        }
    }

    fn at_home() -> Shell {
        let mut s = Shell::new(480, 800);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); }
        assert_eq!(s.screen(), Screen::Home);
        s
    }
    fn wait(s: &mut Shell, secs: f32) { for _ in 0..(secs * 10.0) as usize { s.update(0.1); } }

    #[test]
    fn firmware_keys_for_volume_and_power_drive_the_physical_buttons() {
        let mut s = Shell::new(480, 800);
        let v0 = s.volume();
        s.raw_key(0x12E, true); s.raw_key(0x12E, false);
        assert!(s.volume() < v0, "E0 2E = volume-");
        s.raw_key(0x130, true); s.raw_key(0x130, false); s.raw_key(0x130, true);
        assert!(s.volume() > v0 - 0.0001);
        assert!(!s.power_menu_open());
        s.raw_key(0x15E, true); assert!(s.screen_off(), "E0 5E = energia (um toque apaga)");
    }

    #[test]
    fn c3132_one_press_arriving_twice_locks_once_and_its_echo_does_not_wake() {
        let mut s = Shell::new(480, 800);
        // tecla E0 5E do 8042 e, ~25 ms depois, o mesmo botao pelo motor ACPI
        s.raw_key(0x15E, true);
        s.update(0.025);
        s.hw_button(0);
        assert!(s.screen_off() && s.screen() == Screen::Lock, "uma pressao: bloqueia e apaga (a segunda via e a mesma pressao)");
        // a tecla soltando, um toque/movimento no vidro logo depois: eco, nao acorda
        s.update(0.05);
        s.raw_key(0x15E, false);
        s.key(Key::Enter);
        s.pointer_move(10.0, 10.0); s.pointer_move(200.0, 300.0);
        assert!(s.screen_off(), "o eco da pressao nao acende a tela");
        // depois do eco, o botao acorda normalmente
        wait(&mut s, 1.0);
        s.hw_button(0);
        assert!(!s.screen_off(), "nova pressao acorda");
    }

    #[test]
    fn super_key_goes_home_from_any_app() {
        let mut s = home();
        for c in "relogio".chars() { s.key(Key::Char(c)); }
        s.key(Key::Enter);
        assert_eq!(s.foreground(), Some(AppId::Clock));
        s.raw_key(0x15B, true);
        s.raw_key(0x15B, false);
        assert_eq!(s.foreground(), None, "Super minimiza o app");
        assert!(s.search.is_empty(), "e limpa a busca");
        assert_eq!(s.screen(), Screen::Home);
    }

    #[test]
    fn physical_buttons_wake_the_screen_toggle_the_power_menu_and_change_the_volume() {
        let mut s = Shell::new(480, 800);
        let v0 = s.volume();
        s.hw_button(1); assert!(s.volume() > v0 || v0 >= 0.99);
        s.hw_button(2); s.hw_button(2); assert!(s.volume() < v0 + 0.0001 || v0 <= 0.01);
        assert!(!s.power_menu_open());
        s.hw_button(0);
        assert!(s.screen_off() && s.screen() == Screen::Lock && !s.power_menu_open(), "um toque bloqueia e apaga a tela");
        wait(&mut s, 2.0);
        s.hw_button(0); assert!(!s.screen_off() && !s.power_menu_open(), "outro toque (depois de um tempo) so acorda");
        wait(&mut s, 2.0);
        s.hw_button(0); assert!(s.screen_off());
        s.update(0.3);
        s.hw_button(0); assert!(!s.screen_off() && !s.power_menu_open(), "o segundo toque acorda");
        s.update(0.3);
        s.hw_button(0); assert!(!s.screen_off() && s.power_menu_open(), "tres toques seguidos abrem o menu de energia");
        s.hw_button(0); assert!(!s.power_menu_open(), "e o proximo toque fecha");
    }

    #[test]
    fn with_the_screen_off_one_tap_does_nothing_and_two_quick_taps_wake_to_the_lock_screen() {
        let mut s = Shell::new(480, 800);
        s.hw_button(0);
        assert!(s.screen_off() && s.screen() == Screen::Lock);
        wait(&mut s, 1.0);
        s.pointer_down(200.0, 300.0); s.pointer_up(200.0, 300.0);
        assert!(s.screen_off(), "um toque nao acorda");
        wait(&mut s, 1.0); // passou o tempo: o proximo toque conta como primeiro de novo
        s.pointer_down(200.0, 300.0); s.pointer_up(200.0, 300.0);
        assert!(s.screen_off(), "toques espacados nao acordam");
        s.update(0.2);
        s.pointer_down(210.0, 305.0); s.pointer_up(210.0, 305.0);
        assert!(!s.screen_off() && s.screen() == Screen::Lock, "dois toques seguidos acordam e mostram o bloqueio");
        assert_eq!(s.screen(), Screen::Lock, "o toque que acordou nao desbloqueia");
    }

    #[test]
    fn volume_keys_show_the_hud_at_the_top_and_it_hides_by_itself() {
        let mut s = Shell::new(480, 800);
        assert!(!s.volume_hud_visible());
        s.hw_button(2);
        assert!(s.volume_hud_visible());
        wait(&mut s, 0.5);
        let region = |s: &mut Shell| { let c = s.render(); let w = c.w; let mut v = Vec::new(); for y in 50..80 { for x in (w / 2 - 100)..(w / 2 + 100) { v.push(c.px[y * w + x]); } } v };
        let with = region(&mut s);
        wait(&mut s, 3.0);
        assert!(!s.volume_hud_visible(), "some sozinha depois de ~1,6 s");
        let without = region(&mut s);
        assert_ne!(with, without, "a pilula do volume aparece desenhada no alto, abaixo da barra de status");
    }

    #[test]
    fn c26_bloqueado_e_apagado_dorme_fundo_e_o_botao_acorda_com_o_resumo() {
        use energia::{BatteryDetail, SleepEvent};
        use fer_abi::energia as en;
        let bat = |pct: u8, rem: u32| BatteryDetail { pct, state: 0, ac: Some(false), count: 1, remaining_mwh: rem, full_mwh: 25_300, design_mwh: 27_500, ..Default::default() };
        let mut s = at_home();
        s.set_unix_time(1_800_000_000);
        s.set_battery_detail(Some(bat(70, 17_700)));
        s.lock_now();
        s.hw_button(0); // botão liga/desliga: apaga
        assert!(s.screen_off());
        wait(&mut s, 20.0);
        assert!(!s.deep_sleeping(), "30 s bloqueado e apagado antes de dormir");
        // música tocando segura o sono
        s.set_background_busy(true);
        wait(&mut s, 60.0);
        assert!(!s.deep_sleeping());
        s.set_background_busy(false);
        s.installer_drain_for_test(); // o laço principal consome os pedidos do atualizador (aqui ninguém consome)
        wait(&mut s, 31.0);
        assert!(s.deep_sleeping());
        assert!(en::deep_sleep(s.power_hint()), "o kernel fica sabendo");
        assert_eq!(s.take_sleep_event(), Some(SleepEvent::Enter { wifi: true, panel: true }));
        // a noite: 9 h, 2 Wh
        s.set_unix_time(1_800_000_000 + 9 * 3600);
        s.set_battery_detail(Some(bat(62, 15_700)));
        s.hw_button(0); // acorda
        s.update(0.1);
        assert!(!s.screen_off() && !s.deep_sleeping());
        assert!(!en::deep_sleep(s.power_hint()));
        assert_eq!(s.take_sleep_event(), Some(SleepEvent::Exit));
        let n = s.notices().iter().find(|n| n.title == "Bateria").expect("aviso do sono");
        assert!(n.body.starts_with("Dormiu 8 h") || n.body.starts_with("Dormiu 9 h"), "{}", n.body);
        assert!(n.body.contains("70% → 62%"));
        assert!(s.take_sleep_log().is_some_and(|l| l.contains("Dormiu")));
        // dormindo com 3% ou menos: desliga do jeito certo
        s.hw_button(0);
        s.installer_drain_for_test();
        wait(&mut s, 31.0);
        assert!(s.deep_sleeping());
        s.set_battery_detail(Some(bat(3, 700)));
        s.update(0.1);
        assert_eq!(s.take_power_action(), Some(PowerAction::Shutdown));
        // sono desligado nas Configurações: nunca dorme
        let mut t = at_home();
        t.set_power_cfg(PowerCfg { deep: false, ..PowerCfg::default() });
        t.lock_now();
        t.hw_button(0);
        wait(&mut t, 200.0);
        assert!(!t.deep_sleeping());
    }

    #[test]
    fn c24_app_aberto_estica_o_prazo_para_5_min_mas_nao_segura_a_tela_para_sempre() {
        let mut s = at_home();
        s.set_lock_cfg(LockCfg { blank: 0, auto_lock: true, delay: 0, notif: true });
        s.win_open(AppId::Clock, Rect::new(10.0, 10.0, 40.0, 40.0));
        wait(&mut s, 75.0);
        assert!(!s.screen_off(), "app em primeiro plano: 1 min não basta");
        assert_eq!(s.screen(), Screen::Home);
        wait(&mut s, APP_IDLE_S - 70.0);
        assert!(s.screen_off() && s.screen() == Screen::Lock, "C24: com o app aberto a tela apaga e bloqueia em 5 min (o toque mudo tem saída)");
    }

    #[test]
    fn c24_nunca_apagar_com_painel_de_toque_vira_10_min_e_sem_painel_continua_nunca() {
        let nunca = BLANK_OPTS.len() - 1;
        let mut s = at_home();
        s.set_lock_cfg(LockCfg { blank: nunca, auto_lock: true, delay: 0, notif: true });
        wait(&mut s, TOUCH_GUARD_S + 5.0);
        assert!(!s.screen_off(), "sem painel de toque (teclado/mouse): Nunca é nunca");
        let mut s = at_home();
        s.set_touch_guard(true);
        s.set_lock_cfg(LockCfg { blank: nunca, auto_lock: true, delay: 0, notif: true });
        wait(&mut s, TOUCH_GUARD_S - 5.0);
        assert!(!s.screen_off());
        wait(&mut s, 10.0);
        assert!(s.screen_off() && s.screen() == Screen::Lock, "com painel: apaga e bloqueia em 10 min");
    }

    #[test]
    fn foreground_browser_keeps_display_awake_even_on_a_static_page() {
        let mut s = at_home();
        s.set_lock_cfg(LockCfg { blank: 0, auto_lock: true, delay: 0, notif: true });
        s.win_open(AppId::Web, Rect::new(10.0, 10.0, 40.0, 40.0));
        wait(&mut s, 75.0);
        assert!(!s.screen_off(), "navegador em primeiro plano mantém o display ligado mesmo sem mídia");
        wait(&mut s, APP_IDLE_S);
        assert!(s.screen_off(), "C24: mas não para sempre");
    }

    #[test]
    fn background_music_keeps_display_awake_even_when_the_player_is_not_foreground() {
        let mut s = at_home();
        s.set_lock_cfg(LockCfg { blank: 0, auto_lock: true, delay: 0, notif: true });
        s.music.tracks.push(MusicTrack { artist: "Teste".into(), album: "Teste".into(), title: "Faixa longa".into(), secs: 600.0, peaks: Vec::new(), path: "/downloads/teste.ogg".into() });
        s.music.cur = Some(0);
        s.music.playing = true;
        wait(&mut s, 75.0);
        assert!(!s.screen_off(), "música em reprodução mantém o display ligado em segundo plano");
        s.music.playing = false;
        wait(&mut s, APP_IDLE_S);
        assert!(s.screen_off(), "ao parar a música o temporizador volta a funcionar");
    }

    #[test]
    fn video_playback_keeps_display_awake_until_paused_or_finished() {
        let mut s = at_home();
        s.set_lock_cfg(LockCfg { blank: 0, auto_lock: true, delay: 0, notif: true });
        s.video.info = Some(VideoInfo { width: 1920, height: 1080, secs: 600.0, has_audio: false, codec: "H.264" });
        s.video.playing = true;
        wait(&mut s, 75.0);
        assert!(!s.screen_off(), "vídeo em reprodução mantém o display ligado");
        s.video.playing = false;
        wait(&mut s, 61.0);
        assert!(s.screen_off(), "ao pausar o vídeo o temporizador volta a funcionar");
    }

    #[test]
    fn idle_turns_the_screen_off_and_locks_with_it_by_default_and_a_touch_only_wakes() {
        let mut s = at_home();
        assert_eq!(s.lock_cfg(), LockCfg::default());
        wait(&mut s, 110.0);
        assert_eq!((s.screen(), s.screen_off()), (Screen::Home, false), "ainda dentro de 2 min");
        wait(&mut s, 12.0);
        assert!(s.screen_off(), "apagou com 2 min");
        assert_eq!(s.screen(), Screen::Lock, "bloqueio automático 'ao desligar a tela'");
        // o toque acorda e NAO desbloqueia nem aciona nada
        s.pointer_move(240.0, 700.0);
        s.pointer_down(240.0, 700.0);
        assert!(!s.screen_off());
        for i in 1..=10 { s.update(0.016); s.pointer_move(240.0, 700.0 - 50.0 * i as f32); }
        s.pointer_up(240.0, 200.0);
        wait(&mut s, 1.0);
        assert_eq!(s.screen(), Screen::Lock, "o toque que acordou nao desbloqueia");
        // o proximo gesto funciona
        s.pointer_down(240.0, 700.0);
        for i in 1..=10 { s.update(0.016); s.pointer_move(240.0, 700.0 - 50.0 * i as f32); }
        s.pointer_up(240.0, 200.0);
        wait(&mut s, 1.0);
        assert_eq!(s.screen(), Screen::Home);
    }

    #[test]
    fn lock_delay_and_auto_lock_off_wake_straight_back_without_the_lock_screen() {
        let mut s = at_home();
        // apaga em 1 min; bloqueia 30 s depois de apagar
        s.set_lock_cfg(LockCfg { blank: 0, auto_lock: true, delay: 1, notif: true });
        assert_eq!(s.take_lock_change().map(|c| c.delay), Some(1));
        wait(&mut s, 62.0);
        assert!(s.screen_off() && s.screen() == Screen::Home, "apagou mas ainda não bloqueou");
        s.key(Key::Enter);
        assert!(!s.screen_off() && s.screen() == Screen::Home, "acordou antes do atraso: volta sem bloqueio");
        wait(&mut s, 62.0);
        wait(&mut s, 31.0);
        assert!(s.screen_off() && s.screen() == Screen::Lock, "30 s apagada: bloqueou");
        // bloqueio automático desligado: só apaga
        let mut t = at_home();
        t.set_lock_cfg(LockCfg { blank: 0, auto_lock: false, delay: 0, notif: true });
        wait(&mut t, 4000.0);
        assert!(t.screen_off() && t.screen() == Screen::Home, "sem bloqueio automático nunca bloqueia");
    }

    #[test]
    fn keys_wake_the_screen_and_never_means_never_and_a_finger_is_not_idle() {
        let mut s = at_home();
        wait(&mut s, 130.0);
        assert!(s.screen_off());
        s.key(Key::Enter);
        assert!(!s.screen_off());
        assert_eq!(s.screen(), Screen::Lock, "a tecla que acordou so acorda");
        s.set_lock_cfg(LockCfg { blank: 9, ..LockCfg::default() });
        s.key(Key::Enter);
        wait(&mut s, 2.0);
        wait(&mut s, 2000.0);
        assert!(!s.screen_off(), "Nunca: nao apaga");
        s.set_lock_cfg(LockCfg { blank: 0, ..LockCfg::default() });
        s.pointer_down(100.0, 400.0);
        wait(&mut s, 120.0);
        assert!(!s.screen_off(), "com o dedo na tela nao ha ociosidade");
        s.pointer_up(100.0, 400.0);
        assert_eq!(s.take_lock_change().map(|c| c.blank), Some(0));
    }

    #[test]
    fn status_bar_wifi_icon_follows_the_radio_state_and_signal() {
        use netcore::proto::wifi as pw;
        let mut s = at_home();
        s.set_battery(Some(BatteryInfo { pct: 80, charging: false }));
        let bar = |s: &mut Shell| { let w = s.w; let px = s.render().px.clone(); px[..w * 30].to_vec() };
        let none = bar(&mut s);
        s.wifi_state(pw::State { state: pw::S_OFF, ..Default::default() });
        let off = bar(&mut s);
        s.wifi_state(pw::State { state: pw::S_SCANNING, ..Default::default() });
        let scanning = bar(&mut s);
        s.wifi_state(pw::State { state: pw::S_ONLINE, rssi: -80, channel: 6, ip: [10, 0, 0, 2], ssid: "Casa".into() });
        let weak = bar(&mut s);
        s.wifi_state(pw::State { state: pw::S_ONLINE, rssi: -40, channel: 6, ip: [10, 0, 0, 2], ssid: "Casa".into() });
        let strong = bar(&mut s);
        assert_ne!(none, off, "rádio desligado aparece (riscado)");
        assert_ne!(off, scanning);
        assert_ne!(scanning, weak, "conectado acende o ícone");
        assert_ne!(weak, strong, "o sinal muda quantos arcos acendem");
        s.wifi_state(pw::State { state: pw::S_NO_CHIP, ..Default::default() });
        assert_eq!(bar(&mut s), none, "sem chip, sem ícone");
    }

    #[test]
    fn lock_cfg_round_trips_and_reads_the_old_sleep_file() {
        let c = LockCfg { blank: 6, auto_lock: false, delay: 3, notif: false };
        assert_eq!(LockCfg::parse(&c.to_text()), Some(c));
        assert_eq!(LockCfg::parse("4\n").map(|c| c.blank), Some(9), "antigo 'Nunca'");
        assert_eq!(LockCfg::parse("1").map(|c| c.blank), Some(0), "antigo '1 min'");
        assert_eq!(LockCfg::parse("blank=99 delay=99").map(|c| (c.blank, c.delay)), Some((9, 7)), "fora da faixa: limita");
        assert_eq!(LockCfg::parse("lixo"), None);
        assert_eq!(LockCfg::parse("7"), None);
    }

    #[test]
    fn lock_screen_shows_notices_only_when_allowed() {
        let mut s = at_home();
        s.push_notice("Download concluído", "faixa.ogg");
        s.push_notice("Wi-Fi conectado", "Casa · IP 192.168.0.9");
        assert_eq!(s.notices()[0].title, "Wi-Fi conectado", "a mais nova primeiro");
        for i in 0..10 { s.push_notice("x", &format!("{i}")); }
        assert_eq!(s.notices().len(), MAX_NOTICES);
        s.lock_now();
        s.lock.snap(0.0);
        for _ in 0..10 { s.update(1.0 / 60.0); }
        let area = |s: &mut Shell| { let w = s.w; let px = s.render().px.clone(); px[w * 330..w * 600].to_vec() };
        let with = area(&mut s);
        s.set_lock_cfg(LockCfg { notif: false, ..s.lock_cfg() });
        let without = area(&mut s);
        assert_ne!(with, without, "os cartões de notificação aparecem só com a opção ligada");
    }

    #[test]
    fn battery_segments_follow_the_icon_levels_and_only_red_off_the_charger_blinks() {
        let b = |pct, charging| BatteryInfo { pct, charging };
        assert_eq!([100, 76, 75, 51, 50, 26, 25, 1, 0].map(|p| b(p, false).segments()), [4, 4, 3, 3, 2, 2, 1, 1, 0]);
        assert!(b(25, false).blinking() && b(0, false).blinking());
        assert!(!b(26, false).blinking() && !b(10, true).blinking());
    }

    #[test]
    fn charge_animation_fills_next_segment_then_sweeps_when_full() {
        let b = |pct, charging| BatteryInfo { pct, charging };
        assert_eq!(b(60, true).charge_alpha(0.5), [1.0, 1.0, 1.0, 0.5], "3 acesos fixos e o 4 enchendo");
        assert_eq!(b(60, true).charge_alpha(0.0)[3], 0.0);
        assert_eq!(b(60, false).charge_alpha(0.5), [1.0, 1.0, 1.0, 0.0], "fora da tomada nao anima");
        let (f0, f1) = (b(100, true).charge_alpha(0.1), b(100, true).charge_alpha(0.8));
        assert!(f0 != f1 && f0.iter().chain(f1.iter()).all(|&v| (0.5..=1.0).contains(&v)), "onda de brilho nos 4 cheios");
    }

    #[test]
    fn charging_keeps_the_shell_redrawing_and_changes_pixels_over_time() {
        let mut s = home();
        s.set_battery(Some(BatteryInfo { pct: 60, charging: true }));
        assert!(s.is_ambient());
        let a = top_right(&mut s);
        s.update(0.1);
        assert!(top_right(&mut s) != a, "o icone muda com o tempo");
        s.set_battery(Some(BatteryInfo { pct: 60, charging: false }));
        assert!(!s.is_ambient());
    }

    fn top_right(s: &mut Shell) -> Vec<u32> {
        let w = s.render().w;
        let c = s.render();
        (0..40).flat_map(|y| (w / 2..w).map(move |x| (x, y))).map(|(x, y)| c.px[y * w + x]).collect()
    }

    #[test]
    fn home_apps_grid_starts_under_search_and_keeps_catalog_order() {
        let s = home();
        let first = s.icon_rect(0, 0.0);
        assert!(first.y >= 112.0 * s.u, "a primeira linha fica abaixo da barra de busca");
        assert_eq!(s.filtered()[0].id, AppId::Phone, "a ordem original do catálogo é preservada");
        assert_eq!(s.filtered().last().unwrap().id, AppId::Grid8, "novos apps devem ser anexados ao fim de APPS (C30: GRID8)");
        let (cw, _, _) = s.cell();
        assert!(cw >= 1.0, "a grade calcula a largura de cada coluna");
    }

    /// C30: app `.fer` em tela cheia: ocupa a tela toda (toque mapeado nela), Super o devolve à janela e avisa o laço.
    #[test]
    fn c30_app_em_tela_cheia_e_super_volta_para_a_janela() {
        let mut s = home();
        let (w, h) = (s.w, s.h);
        s.update_external_app_surface(77, "GRID8".into(), 64, 48, &alloc::vec![0x00ff_0000; 64 * 48]);
        assert!(!s.set_external_app_fullscreen(5, true), "pid sem janela não entra em tela cheia");
        assert!(s.set_external_app_fullscreen(77, true));
        assert_eq!(s.external_app_fullscreen(), Some(77));
        assert_eq!(s.external_app_target_size(77), Some((w.min(2048) as u16, h.min(2048) as u16, true)));
        s.update_external_app_surface(77, "GRID8".into(), w, h, &alloc::vec![0x0000_ff00; w * h]);
        let c = s.render();
        assert_eq!(c.px[(h / 2) * w + w / 2] & 0x00ff_ffff, 0x0000_ff00, "o quadro do app cobre a tela");
        assert_eq!(c.px[2 * w + 2] & 0x00ff_ffff, 0x0000_ff00, "sem barra de status por cima");
        let p = s.external_app_pointer(w as f32 - 1.0, h as f32 - 1.0).map(|(pid, x, y, _)| (pid, x as usize, y as usize));
        assert_eq!(p, Some((77, w - 1, h - 1)), "o toque vale na tela inteira");
        s.home_key();
        assert_eq!(s.external_app_fullscreen(), None, "Super tira da tela cheia");
        assert_eq!(s.take_external_mode_changes(), alloc::vec![77u32], "o laço avisa o app do tamanho novo");
        let (tw, th, fs) = s.external_app_target_size(77).unwrap();
        assert!(!fs && (tw as usize) < w && (th as usize) < h, "na janela o tamanho é menor que a tela");
    }

    #[test]
    fn home_apps_grid_stays_visible_without_drawer_timeout() {
        let mut s = home();
        s.search_focus = true;
        for _ in 0..300 { s.update(0.1); }
        assert_eq!(s.apps_drawer_target, 0.0, "a Home não recolhe a grade em gaveta");
        assert_eq!(s.apps_drawer, 0.0, "os ícones permanecem na tela principal");
        assert!(s.search_focus, "a busca não perde o foco por temporizador da gaveta");
    }

    #[test]
    fn battery_icon_draws_blinks_when_red_and_shows_a_bolt_when_charging() {
        let mut s = home();
        let none = top_right(&mut s);
        s.set_battery(Some(BatteryInfo { pct: 80, charging: false }));
        let full = top_right(&mut s);
        assert!(full != none, "o icone aparece");
        s.set_battery(Some(BatteryInfo { pct: 80, charging: true }));
        assert!(top_right(&mut s) != full, "o raio aparece ao carregar");
        s.set_battery(Some(BatteryInfo { pct: 80, charging: false }));
        let a = top_right(&mut s); s.update(0.6);
        assert!(top_right(&mut s) == a && !s.is_ambient(), "verde fora da tomada nao pisca nem anima");
        s.set_battery(Some(BatteryInfo { pct: 10, charging: false }));
        assert!(s.is_ambient());
        let (mut lit, mut dark) = (None, None);
        for _ in 0..40 {
            s.update(0.05);
            let on = s.blink_on();
            let f = top_right(&mut s);
            if on { lit = Some(f) } else { dark = Some(f) }
        }
        assert!(lit.is_some() && dark.is_some() && lit != dark, "o vermelho pisca");
        s.set_battery(Some(BatteryInfo { pct: 10, charging: true }));
        assert!(!s.is_blinking_battery(), "carregando nao pisca");
        s.set_battery(None);
        assert!(top_right(&mut s) == none, "sem bateria o icone some");
    }
}
