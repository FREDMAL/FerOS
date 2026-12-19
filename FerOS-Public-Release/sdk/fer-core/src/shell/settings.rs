//! App **Configurações**, no estilo do shell original (lista lateral com ícones coloridos, busca no canto,
//! cartões à direita).
//!
//! Honestidade antes de enfeite: só o que o Fer realmente faz é interativo.
//! * **Tela**: brilho (por software) e rotação (90°) funcionam de verdade; a resolução é a do framebuffer.
//! * **Privacidade**: mostra as capacidades REAIS que o Root Manager concedeu a este processo.
//! * **Rede, Bluetooth, Som, Notificações**: não existem drivers/apps — as chaves ficam desligadas e travadas
//!   e dizem isso; nada de "Conectado – WiFi Casa" inventado.
use super::*;
use core::f32::consts::PI;
use crate::display::{DisplayCfg, DisplayEnv};

pub const CAP_FS: u32 = 1;
pub const CAP_IPC: u32 = 2;
pub const CAP_FB: u32 = 4;
pub const CAP_INPUT: u32 = 8;
pub const CAP_SPAWN: u32 = 16;
pub const CAP_POWER: u32 = 32;
pub const CAP_IO: u32 = 64;

/// Dados do sistema que o laço principal (Ring 3) informa ao shell.
#[derive(Clone, Debug, Default)]
pub struct SysInfo {
    pub version: String,
    /// Máscara de capabilities do processo da GUI (`sys::caps`).
    pub caps: u32,
    /// Resumo do toque (uma linha) e linhas de diagnostico do driver de toque (vem do laco principal).
    pub touch: String,
    pub touch_log: Vec<String>,
    /// Resumo e linhas do diagnostico de video (leitura dos registradores da GPU Intel).
    pub gpu: String,
    pub gpu_log: Vec<String>,
    /// Resumo e linhas do diagnostico do Wi-Fi (Marvell 88W8897, somente leitura).
    pub wifi: String,
    pub wifi_log: Vec<String>,
    /// Resumo e linhas do diagnostico de audio (Intel HD Audio, somente leitura).
    pub audio: String,
    pub audio_log: Vec<String>,
    /// C22.4: onde as configurações e os arquivos ficam (disco ou memória), da `BootInfo::storage_text`.
    pub storage: String,
}

pub(super) struct SettingsState {
    pub page: usize,
    pub info: SysInfo,
    /// Miniaturas dos papeis de parede (carregadas ao abrir a pagina).
    pub thumbs: Vec<Canvas>,
    /// Rolagem vertical da coluna de cartões (por gesto de toque).
    pub content_scroll: f32,
    pub content_scroll_start: f32,
    pub content_drag_y: f32,
    pub content_dragging: bool,
    pub content_drag_moved: bool,
    /// Wi-Fi: o que o `net-svc` informou, pedidos para ele e a janela de senha aberta.
    pub wifi: super::wifi::WifiInfo,
    pub wifi_out: Vec<super::wifi::WifiRequest>,
    pub prompt: Option<super::wifi::Prompt>,
    /// Menu suspenso aberto (0 = atraso para apagar, 1 = atraso do bloqueio).
    pub drop: Option<u8>,
}

impl SettingsState {
    pub fn new() -> SettingsState { SettingsState { page: 0, info: SysInfo::default(), thumbs: Vec::new(), content_scroll: 0.0, content_scroll_start: 0.0, content_drag_y: 0.0, content_dragging: false, content_drag_moved: false, wifi: Default::default(), wifi_out: Vec::new(), prompt: None, drop: None } }
}

/// Estado vivo que a página precisa (vem do resto do shell).
pub(super) struct Live { pub brightness: f32, pub cfg: DisplayCfg, pub env: DisplayEnv, pub wall: usize, pub lock: LockCfg, pub notices: usize, pub volume: f32,
    /// C27.5: som envolvente e volume acima de 100 %.
    pub envolvente: bool, pub boost: bool, pub vol_frac: f32,
    /// C3.173: modos do driver Intel (vazio = sem driver), o ativo e a linha de informacao do painel.
    pub modes: Vec<super::DisplayMode>, pub mode_active: Option<usize>, pub disp_info: String,
    /// C25: bateria, nomes, escolhas de energia e o modo que vale agora.
    pub bat: Option<super::energia::BatteryDetail>, pub bat_names: (String, String, String), pub power: super::energia::PowerCfg, pub profile_now: u8, pub bat_testing: bool,
    /// C26: o último sono profundo (quanto durou e gastou).
    pub last_sleep: Option<super::energia::SleepResult> }

const BG: Color = rgb(0x1a, 0x1d, 0x24);
const SIDE: Color = rgb(0x15, 0x18, 0x1e);
const CARD: Color = rgb(0x25, 0x2a, 0x33);
const SEL: Color = rgb(0x2c, 0x32, 0x3d);

/// C16: menu reorganizado por assunto. Tela e Papel de parede lado a lado (aparência), Som e Notificações (avisos),
/// Privacidade e segurança, e o que é hardware sem página própria (Bluetooth, toque, disco) junto em Dispositivos.
/// "Armazenamento" (dois cartões mortos) e "Atualização" (só a versão) viraram Dispositivos e Sobre o Fer.
/// C25: "Bateria" logo depois de "Tela" (as duas que mais mexem no consumo).
/// C32: "Estilo" logo depois de "Papel de parede" (aparência): o estilo Fer (padrão) ou o FerStyle.
pub(super) const PAGES: [&str; 10] = [
    "Rede e Internet", "Tela", "Bateria", "Papel de parede", "Estilo", "Som", "Notificações", "Privacidade e segurança", "Dispositivos", "Sobre o Fer",
];
pub(super) const NET_PAGE: usize = 0;
pub(super) const SCREEN_PAGE: usize = 1;
/// C25: saúde, ciclos, consumo, modo de energia e o testador.
pub(super) const BATTERY_PAGE: usize = 2;
/// Pagina de papeis de parede.
pub(super) const WALL_PAGE: usize = 3;
/// C32: os estilos do sistema, com uma prévia de cada.
pub(super) const STYLE_PAGE: usize = 4;
pub(super) const SOUND_PAGE: usize = 5;
pub(super) const NOTIF_PAGE: usize = 6;
/// Página Privacidade e segurança (tela de bloqueio + capacidades).
pub(super) const PRIVACY_PAGE: usize = 7;
pub(super) const DEVICES_PAGE: usize = 8;
pub(super) const ABOUT_PAGE: usize = 9;
/// Ícone de cada página (mesma ordem de `PAGES`): 0 Wi-Fi, 1 Bluetooth, 2 monitor, 3 alto-falante, 4 sino, 6 escudo,
/// 7 bateria, 8 imagem, 9 informação, 10 paleta. Antes a tabela estava deslocada (Som com o sino, Privacidade com a seta de atualização).
const PAGE_ICONS: [usize; PAGES.len()] = [0, 2, 7, 8, 10, 3, 4, 6, 1, 9];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Cartão; `toggle`: Some(ligado) desenha a chave (sempre travada quando `locked`).
    Card { toggle: Option<bool>, locked: bool, toast: &'static str },
    Brightness,
    /// Grade com 'Automática' + os predefinidos.
    Resolution,
    Quality,
    /// Grade de papeis de parede: do `first` ao `first+n-1` (predefinidos ou fotos).
    Wall { first: usize, n: usize },
    /// Título de seção com descrição (sem cartão).
    Heading,
    /// Linha com valor e seta que abre um menu suspenso (0 = atraso para apagar a tela, 1 = atraso do bloqueio).
    Choice(u8),
    /// Uma rede da varredura do Wi-Fi (indice em `wifi.nets`).
    WifiNet(usize),
    /// C3.173: grade com os `n` modos de video que o driver Intel oferece.
    Modes(usize),
    /// C25: a bateria em destaque (medidor, porcentagem, estado, tempo).
    BatteryHero,
    /// C25: os três modos de energia.
    Profile,
    /// C32: as prévias dos estilos, lado a lado (tocar numa troca o estilo do sistema todo).
    Styles,
}

#[derive(Clone)]
struct Item { kind: Kind, title: String, sub: String }

fn card(title: &str, sub: &str, toggle: Option<bool>, locked: bool, toast: &'static str) -> Item {
    Item { kind: Kind::Card { toggle, locked, toast }, title: title.into(), sub: sub.into() }
}

/// C32: toque no cartão da fonte do FerStyle.
pub(super) const STYLE_FONT_INFO: &str = "A FerStyle Sans é a Ubuntu ajustada (mais estreita e justa); a Segoe UI não pode ser distribuída";
/// Toast do cartão da etapa 2 do Wi-Fi: tocar nele PEDE o experimento (ver `Shell::take_wifi_step2`).
pub(super) const WIFI2: &str = "Etapa 2 do Wi-Fi pedida: acorda o chip e grava /downloads/wifi-etapa2-diagnostico.txt";
pub(super) const WIFI_CE_PREFLIGHT: &str = "Criar marcador e executar teste seguro de memoria DMA/CE";
pub(super) const WIFI_ROM_RESET: &str = "Executar reset controlado da ROM Qualcomm (C3.42)";
pub(super) const WIFI_ROM_DIAG: &str = "Auditar pré-requisitos de warm reset Qualcomm (C3.44)";
pub(super) const WIFI_C345_DIAG: &str = "Auditar PCIe e transporte BMI Qualcomm (C3.45)";
pub(super) const WIFI_C346_PROFILE: &str = "Gerar perfil correto CE/BMI Qualcomm (C3.46)";
pub(super) const WIFI_C347_DMA_PLAN: &str = "Planejar arena DMA completa QCA6174 (C3.47)";
pub(super) const WIFI_C348_DMA_ALLOC: &str = "Alocar e testar arena DMA em RAM QCA6174 (C3.48)";
pub(super) const WIFI_C349_DMA_PREPARE: &str = "Preparar descritores CE7/BMI (C3.49)";
pub(super) const WIFI_C350_CACHE_TEST: &str = "Testar coerência de cache DMA (C3.50)";
pub(super) const WIFI_C351_SYNC_TEST: &str = "Testar sincronização DMA CE7 (C3.51)";
pub(super) const WIFI_C352_BMI_PREFLIGHT: &str = "Auditar primeira transação BMI QCA6174 (C3.52)";
pub(super) const WIFI_C353_DMAR_AUDIT: &str = "Auditar IOMMU/DMAR do Surface Go (C3.53)";
pub(super) const WIFI_C356_DMAR_SCOPES: &str = "Auditar escopos DMAR do QCA6174 (C3.56)";
pub(super) const WIFI_C357_PCI_TOPOLOGY: &str = "Mapear pontes PCI do QCA6174 (C3.57)";
pub(super) const WIFI_C359_DMAR_PATH: &str = "Cruzar caminho PCI com DMAR (C3.59)";
pub(super) const WIFI_C360_DMAR_UNITS: &str = "Auditar unidades DRHD e include_all (C3.60)";
pub(super) const WIFI_C361_IOMMU_PREFLIGHT: &str = "Ler registradores VT-d (C3.62 · somente leitura)";
pub(super) const WIFI_C363_IOMMU_TABLES: &str = "Preparar tabelas Root/Context VT-d (C3.63)";
pub(super) const WIFI_C364_IOMMU_AUDIT: &str = "Auditar RMRR e scopes VT-d (C3.64)";
pub(super) const WIFI_C366_RMRR_DETAIL: &str = "Validar LIMIT inclusivo e scopes RMRR (C3.66)";
pub(super) const WIFI_C367_SCOPE_CORRELATION: &str = "Correlacionar device-scopes RMRR com PCI (C3.67)";
pub(super) const WIFI_C368_DMA_POLICY: &str = "Auditar política RMRR e elegibilidade DMA (C3.68)";
pub(super) const WIFI_C369_CONTEXT_PLAN: &str = "Inventariar PCI e planejar contextos IOMMU (C3.69)";
pub(super) const WIFI_C370_PCI_POLICY_AUDIT: &str = "Classificar recusas PCI e auditar pontes (C3.70)";
pub(super) const WIFI_C371_GLOBAL_PCI_AUDIT: &str = "Inventário PCI global + mapa de memória (C3.71)";
pub(super) const WIFI_C385_VTD_DMA_AUDIT: &str = "Auditar estado VT-d e agentes DMA (C3.85)";
pub(super) const WIFI_C386_PCI_ISOLATION_AUDIT: &str = "Auditar isolamento global PCI/DMAR (C3.86)";
pub(super) const WIFI_C387_DMAR_SCOPE_CLASSIFICATION: &str = "Classificar scopes DMAR PCI e especiais (C3.87)";
pub(super) const WIFI_C388_DMA_ISOLATION_ELIGIBILITY: &str = "Auditar elegibilidade de isolamento DMA (C3.88)";
pub(super) const WIFI_C389_ROOT_CONTEXT_PLAN: &str = "Decodificar capacidades VT-d do snapshot DRHD (C3.94)";
pub(super) const WIFI_C354_FULL_SAFE_SUITE: &str = "Executar diagnóstico completo seguro do Wi-Fi QCA6174 (C3.54)";
pub(super) const SOM_ENVOLVENTE: &str = "Som envolvente";
pub(super) const SOM_BOOST: &str = "Volume acima de 100%";
pub(super) const TEST_SOUND: &str = "Testar som";
/// C3.173: cartões do driver de exibição Intel.
/// C17: toast do cartão que abre o Instalador na aba Atualizar.
pub(super) const OPEN_UPDATER: &str = "Abrindo o Instalador → Atualizar";
pub(super) const DISPLAY_REPORT: &str = "Abrindo o Arquivos: o relatório está em Downloads/display-driver.txt";
pub(super) const DISPLAY_INFO: &str = "Relatório completo do driver de vídeo em /downloads/display-driver.txt";
pub(super) const MODESET_REQ: &str = "Reinicializar a saída eDP pelo driver do Fer";
const MODE_COLS: usize = 3;
const NO_NET: &str = "Atualizações automáticas ainda não existem";
pub(super) const WIFI_TOGGLE: &str = "Ligar/desligar o Wi-Fi";
pub(super) const WIFI_SCAN: &str = "Procurar redes Wi-Fi";
pub(super) const WIFI_DISCONNECT: &str = "Esquecer esta rede Wi-Fi";
pub(super) const LOCK_AUTO: &str = "Bloqueio de tela automático";
pub(super) const LOCK_NOTIF: &str = "Notificações na tela de bloqueio";
pub(super) const WALL_PICK: &str = "Escolher uma foto para o papel de parede";
/// C25: cartões da página Bateria.
pub(super) const BAT_AUTO: &str = "Economia automática abaixo de 20%";
pub(super) const BAT_PANEL: &str = "Desligar o painel com a tela apagada";
pub(super) const BAT_TESTER: &str = "Abrindo o Monitor: testador da bateria";
pub(super) const BAT_INFO: &str = "Diagnóstico completo em /downloads/bateria.txt";
/// C26: sono profundo com a tela bloqueada.
pub(super) const BAT_DEEP: &str = "Sono profundo";
pub(super) const BAT_DEEP_WIFI: &str = "Desligar o Wi-Fi no sono";
pub(super) const BAT_DEEP_PANEL: &str = "Desligar o painel no sono";
pub(super) const BAT_LAST_SLEEP: &str = "Último sono";

fn items(page: usize, st: &SettingsState, lv: &Live) -> Vec<Item> {
    let caps = st.info.caps;
    let cap = |bit: u32, name: &str, what: &str| {
        let on = caps & bit != 0;
        card(name, &format!("{} — {}", what, if on { "concedida pelo Root Manager" } else { "negada" }), Some(on), true,
             "Capacidades só mudam pelo Root Manager")
    };
    match page {
        STYLE_PAGE => alloc::vec![
            Item { kind: Kind::Heading, title: "Estilo do sistema".into(), sub: "Troca de uma vez a paleta de cores, a fonte, os botões, os cantos e os ícones. Toque num estilo para usar.".into() },
            Item { kind: Kind::Styles, title: String::new(), sub: String::new() },
            card("Fonte do FerStyle", "FerStyle Sans: derivada da Ubuntu (licença UFL), com proporções próximas da Segoe UI", None, false, STYLE_FONT_INFO),
        ],
        NET_PAGE => {
            let wf = &st.wifi;
            let mut v = alloc::vec![card("Wi-Fi", &wf.label(), Some(wf.on()), wf.state == Some(netcore::proto::wifi::S_NO_CHIP), WIFI_TOGGLE)];
            if matches!(wf.state, Some(netcore::proto::wifi::S_LINK | netcore::proto::wifi::S_ONLINE)) {
                let ip = if wf.ip == [0; 4] { "sem IP ainda".into() } else { format!("IP {}.{}.{}.{}", wf.ip[0], wf.ip[1], wf.ip[2], wf.ip[3]) };
                v.push(card(&wf.ssid, &format!("{} · canal {} · {} dBm · toque para esquecer esta rede", ip, wf.channel, wf.rssi), None, false, WIFI_DISCONNECT));
            } else if !wf.saved_ssid.is_empty() {
                // C22.6: a rede guardada (volta sozinha quando o Wi-Fi liga); só sai por aqui
                let sub = if wf.on() { "Rede guardada · reconectando sozinho · toque para esquecer" } else { "Rede guardada · volta quando o Wi-Fi ligar · toque para esquecer" };
                v.push(card(&wf.saved_ssid, sub, None, false, WIFI_DISCONNECT));
            }
            if wf.on() && wf.state != Some(netcore::proto::wifi::S_STARTING) {
                let sub = if wf.state == Some(netcore::proto::wifi::S_SCANNING) { "Procurando…".into() } else { format!("{} redes encontradas · toque para procurar de novo", wf.nets.len()) };
                v.push(card("Procurar redes", &sub, None, false, WIFI_SCAN));
                for (i, n) in wf.nets.iter().enumerate() {
                    let sub = format!("{} · canal {} · {} dBm", super::wifi::sec_label(n.sec), n.channel, n.rssi);
                    v.push(Item { kind: Kind::WifiNet(i), title: n.ssid.clone(), sub });
                }
            }
            // C3.105: a página Rede e internet tem só o Wi-Fi (a chave e, com ele ligado, a rede atual e as redes
            // achadas). Os cartões de diagnóstico do chip (C3.39–C3.94), Rede Móvel, Modo Avião e Gerenciamento de
            // Dados saíram da tela; as ações deles continuam no código para os scripts de contrato das etapas antigas.
            v
        }
        SCREEN_PAGE if !lv.modes.is_empty() => {
            // C3.173: com o driver Intel, a resolução é a da varredura do hardware (painel na temporização nativa e o
            // escalador do pipe ampliando a origem), e as informações vêm do EDID/DPCD lidos pelo AUX.
            let cur = lv.mode_active.and_then(|i| lv.modes.get(i)).map_or("—".into(), |m| format!("{} × {}", m.w, m.h));
            alloc::vec![
                Item { kind: Kind::Brightness, title: "Brilho".into(), sub: "Ajuste do brilho da imagem".into() },
                Item { kind: Kind::Modes(lv.modes.len()), title: "Resolução".into(), sub: format!("Driver Intel HD 615 · {} modos · atual {} · confirme tocando na tela em 10 s", lv.modes.len(), cur) },
                Item { kind: Kind::Quality, title: "Qualidade gráfica".into(), sub: "Escolha o equilíbrio entre qualidade visual e desempenho".into() },
                card("Informações do display", &clip(&lv.disp_info, 120), None, true, DISPLAY_INFO),
                card("Relatório do driver de vídeo", "Downloads/display-driver.txt — toque para abrir no Arquivos", None, false, DISPLAY_REPORT),
                card("Reinicializar a saída eDP", "Modeset completo: desliga o painel, treina o enlace e religa (volta ao firmware se falhar)", None, false, MODESET_REQ),
            ]
        }
        SCREEN_PAGE => alloc::vec![
            Item { kind: Kind::Brightness, title: "Brilho".into(), sub: "Ajuste do brilho da imagem".into() },
            // C3.167: resolução e proporção do PAINEL (framebuffer do GRUB/UEFI, `DisplayEnv::panel`). A resolução interna
            // do shell (escalonada até o painel) pode ser menor quando a heap ou a escolha limitam.
            Item { kind: Kind::Resolution, title: "Resolução".into(), sub: format!("Automática (nativa) · {} × {} ({})", lv.env.panel.0, lv.env.panel.1, panel_ratio(lv.env.panel)) },
            Item { kind: Kind::Quality, title: "Qualidade gráfica".into(), sub: "Escolha o equilíbrio entre qualidade visual e desempenho".into() },
            card("Informações do display", &format!("Resolução do display: {} × {} ({}) · Taxa de atualização: não informada pelo firmware", lv.env.panel.0, lv.env.panel.1, panel_ratio(lv.env.panel)), None, true, "A resolução física e a taxa de atualização dependem do driver de vídeo"),
        ],
        BATTERY_PAGE => battery_items(lv),
        SOUND_PAGE => alloc::vec![
            card("Saída de áudio", "Intel HD Audio: alto-falante e fone (driver de som do Fer); o diagnóstico fica em /downloads/som.txt", None, true, "Diagnóstico completo em /downloads/som.txt"),
            card("Volume", &format!("{}% — também no painel de ajustes rápidos e nos botões de volume", (lv.volume * 100.0 + 0.5) as u32), None, true, "O volume também fica no painel de ajustes rápidos"),
            card(SOM_ENVOLVENTE, "Levanta a fala e os trechos baixos, reforça os graves e abre o som (o realce de cinema do Fer)", Some(lv.envolvente), false, SOM_ENVOLVENTE),
            card(SOM_BOOST, "Deixa a barra de volume ir até 200%. Pode causar problemas na audição: use por pouco tempo", Some(lv.boost), false, SOM_BOOST),
            card("Testar som", "Toque para ouvir o sinal de teste (os sons do sistema são os do Fer)", None, true, TEST_SOUND),
            card("Controlador de áudio (somente leitura)", &if st.info.audio.is_empty() { "Sem informação do diagnóstico de áudio".into() } else { clip(&st.info.audio, 110) }, None, true, "Diagnóstico completo em /downloads/audio-diagnostico.txt"),
        ],
        NOTIF_PAGE => alloc::vec![
            card("Notificações", &if lv.notices == 0 { "Nenhuma ainda — Wi-Fi e downloads avisam aqui e na tela de bloqueio".into() } else { format!("{} recentes (Wi-Fi e downloads)", lv.notices) }, None, true, "As notificações aparecem na tela de bloqueio"),
            card("Na tela de bloqueio", if lv.lock.notif { "Mostrando a música tocando e as notificações recentes" } else { "Ocultas — ligue em Privacidade e segurança" }, Some(lv.lock.notif), false, LOCK_NOTIF),
            card("Não perturbe", "Ainda não existe", Some(false), true, "Não perturbe ainda não existe"),
        ],
        PRIVACY_PAGE => alloc::vec![
            Item { kind: Kind::Heading, title: "Tela de bloqueio".into(), sub: "O bloqueio automático da tela evita que outras pessoas acessem o dispositivo enquanto você estiver ausente".into() },
            Item { kind: Kind::Choice(0), title: "Atraso para apagar a tela".into(), sub: "Período de inatividade até a tela ser apagada".into() },
            card(LOCK_AUTO, "Bloqueia a tela após ela ser apagada", Some(lv.lock.auto_lock), false, LOCK_AUTO),
            Item { kind: Kind::Choice(1), title: "Atraso ao bloqueio de tela automático".into(), sub: "Tempo desde a tela ser apagada até o bloqueio da tela".into() },
            card(LOCK_NOTIF, "Mostra a música tocando e as notificações recentes", Some(lv.lock.notif), false, LOCK_NOTIF),
            Item { kind: Kind::Heading, title: "Permissões deste app".into(), sub: "Capacidades que o Root Manager concedeu à interface (só mudam por ele)".into() },
            cap(CAP_FB, "Tela", "framebuffer"),
            cap(CAP_INPUT, "Teclado e mouse", "entrada"),
            cap(CAP_POWER, "Energia", "desligar/reiniciar"),
            cap(CAP_IPC, "Comunicação (IPC)", "mensagens entre processos"),
            cap(CAP_FS, "Arquivos", "sistema de arquivos"),
            cap(CAP_SPAWN, "Criar processos", "spawn"),
            cap(CAP_IO, "Portas de E/S", "hardware direto"),
        ],
        WALL_PAGE => alloc::vec![
            Item { kind: Kind::Wall { first: 0, n: wallpaper::PRESETS }, title: "Predefinidos".into(), sub: format!("Atual: {}", wallpaper::name(lv.wall)) },
            card("Escolher uma foto", "Abre o Arquivos: abra uma imagem (.jpg, .png) e toque em \"Usar como papel de parede\"", None, false, WALL_PICK),
        ],
        DEVICES_PAGE => alloc::vec![
            Item { kind: Kind::Heading, title: "Sem fio".into(), sub: "Acessórios conectados por rádio".into() },
            card("Bluetooth", "Sem driver de Bluetooth — desligado", Some(false), true, "O Fer ainda não tem driver de Bluetooth"),
            card("Dispositivos pareados", "Nenhum", None, true, "Nenhum dispositivo"),
            Item { kind: Kind::Heading, title: "Neste aparelho".into(), sub: "Hardware interno e o diagnóstico que os drivers do Fer gravam em Downloads".into() },
            card("Disco", if st.info.storage.is_empty() { "Gerenciado pelo Root Manager (driver em Ring 3, sistema de arquivos NextFS)" } else { &st.info.storage }, None, true, "Papel de parede, tela, brilho e volume ficam em /downloads"),
            card("Tela de toque", if st.info.touch.is_empty() { "Sem informação do driver de toque" } else { &st.info.touch }, None, true, "Diagnóstico completo em /downloads/touch-diagnostico.txt"),
        ].into_iter().chain(st.info.touch_log.iter().take(10).map(|l| {
            let (t, sub) = l.split_once(": ").unwrap_or(("toque", l));
            card(&format!("toque · {}", t), &clip(sub, 96), None, true, "Diagnóstico completo em /downloads/touch-diagnostico.txt")
        })).collect(),
        ABOUT_PAGE => alloc::vec![
            card("Fer", &format!("Versão {}", if st.info.version.is_empty() { "?" } else { &st.info.version }), None, true, "Esta é a versão instalada"),
            card("Tela", &format!("{} × {} ({})", lv.env.panel.0, lv.env.panel.1, panel_ratio(lv.env.panel)), None, true, "Detalhes em Configurações → Tela"),
            Item { kind: Kind::Heading, title: "Atualizações".into(), sub: "Versão nova pela rede, gravada no slot que não está em uso; se não subir, volta sozinha".into() },
            card("Atualização do sistema", "Toque para procurar no Instalador → Atualizar", None, false, OPEN_UPDATER),
        ],
        _ => Vec::new(),
    }
}

/// C25: a página Bateria. Só o que o firmware informa de verdade; o que ele não informa aparece como "não informa".
fn battery_items(lv: &Live) -> Vec<Item> {
    use super::energia::{health_word, hm, watts, wh, PROFILE_NAMES, SAVER_AT_PCT};
    let mut v = alloc::vec![Item { kind: Kind::BatteryHero, title: "Bateria".into(), sub: String::new() }];
    match lv.bat {
        None => v.push(card("Sem leitura da bateria", "O driver ACPI ainda não respondeu (ou o aparelho está sem bateria). O que ele viu fica em /downloads/bateria.txt", None, true, BAT_INFO)),
        Some(b) => {
            v.push(Item { kind: Kind::Heading, title: "Saúde da bateria".into(), sub: "Quanto a bateria ainda guarda, comparada com o que guardava nova".into() });
            let saude = match b.health_pct() {
                Some(h) => format!("{}% — {} · carga cheia {} de {} do projeto", h, health_word(h), wh(b.full_mwh), wh(b.design_mwh)),
                None => format!("O firmware não informa a capacidade de projeto · carga cheia {}", wh(b.full_mwh)),
            };
            v.push(card("Saúde", &saude, None, true, BAT_INFO));
            v.push(card("Ciclos de carga", &match b.cycles { Some(c) => format!("{} ciclos completos", c), None => "O firmware desta bateria não informa".into() }, None, true, BAT_INFO));
            let consumo = match (b.power_mw, b.state) {
                (Some(p), 0) => format!("Saindo {} agora · tensão {},{:02} V", watts(p), b.volt_mv / 1000, b.volt_mv % 1000 / 10),
                (Some(p), 1) => format!("Entrando {} agora · tensão {},{:02} V", watts(p), b.volt_mv / 1000, b.volt_mv % 1000 / 10),
                _ => format!("O firmware não informa a potência agora · tensão {},{:02} V", b.volt_mv / 1000, b.volt_mv % 1000 / 10),
            };
            v.push(card("Consumo", &consumo, None, true, BAT_INFO));
            let (m, f, q) = &lv.bat_names;
            if !(m.is_empty() && f.is_empty() && q.is_empty()) {
                let parts: Vec<&str> = [m.as_str(), f.as_str(), q.as_str()].into_iter().filter(|x| !x.is_empty()).collect();
                v.push(card("Bateria instalada", &format!("{}{}", parts.join(" · "), if b.design_mv > 0 { format!(" · {},{} V nominal", b.design_mv / 1000, b.design_mv % 1000 / 100) } else { String::new() }), None, true, BAT_INFO));
            }
            let _ = hm;
        }
    }
    v.push(Item { kind: Kind::Heading, title: "Economia de energia".into(), sub: "O modo muda como o processador escolhe a frequência; a tela apagada sempre economiza o máximo".into() });
    let auto_on = lv.profile_now == 2 && lv.power.profile != 2;
    v.push(Item { kind: Kind::Profile, title: "Modo de energia".into(), sub: if auto_on { format!("Agora: Economia (automática, abaixo de {}%)", SAVER_AT_PCT) } else { format!("Agora: {}", PROFILE_NAMES[lv.profile_now.min(2) as usize]) } });
    v.push(card(BAT_AUTO, &format!("Na bateria, liga o modo Economia quando a carga cai até {}%", SAVER_AT_PCT), Some(lv.power.auto_saver), false, BAT_AUTO));
    v.push(card(BAT_PANEL, "Experimental: além da luz de fundo, desliga o painel e o enlace eDP (o processador repousa mais fundo). Ao acordar o enlace é treinado de novo", Some(lv.power.panel_sleep), false, BAT_PANEL));
    // C26: o que acontece com a tela bloqueada
    v.push(Item { kind: Kind::Heading, title: "Com a tela bloqueada".into(), sub: "Bloqueado e apagado, o aparelho dorme: quase nada fica ligado, e o botão liga/desliga acorda".into() });
    v.push(card(BAT_DEEP, &format!("Depois de {} s bloqueado e apagado (ou {} min só apagado): processador no mínimo, serviços parados e o que estiver ligado abaixo desligado. Música, vídeo e downloads impedem o sono", super::energia::DEEP_AFTER_LOCKED_S as u32, super::energia::DEEP_AFTER_UNLOCKED_S as u32 / 60), Some(lv.power.deep), false, BAT_DEEP));
    if lv.power.deep {
        v.push(card(BAT_DEEP_WIFI, "O rádio desliga no sono e volta a conectar sozinho ao acordar (alguns segundos)", Some(lv.power.deep_wifi), false, BAT_DEEP_WIFI));
        v.push(card(BAT_DEEP_PANEL, "Além da luz de fundo, desliga o painel e a varredura da imagem (a maior economia); ao acordar o enlace é treinado de novo", Some(lv.power.deep_panel), false, BAT_DEEP_PANEL));
    }
    if let Some(r) = lv.last_sleep {
        let mut sub = r.line();
        if let Some(h) = lv.bat.and_then(|b| r.full_hours(b.full_mwh)) { sub.push_str(&format!(" · uma carga cheia duraria ~{} h dormindo", h)); }
        v.push(card(BAT_LAST_SLEEP, &sub, None, true, BAT_LAST_SLEEP));
    }
    v.push(Item { kind: Kind::Heading, title: "Medir".into(), sub: "O consumo real, com o aparelho do jeito que você usa".into() });
    v.push(card("Testador da bateria", if lv.bat_testing { "Medindo agora · toque para ver no Monitor" } else { "No Monitor: mede o consumo real e projeta quanto dura uma carga cheia" }, None, false, BAT_TESTER));
    v
}

/// Cartoes de diagnostico do chip (etapas C3.x). Fora da tela desde a C3.105 (a página Rede e internet só tem o Wi-Fi).
#[allow(dead_code)]
fn page0_diagnostics(st: &SettingsState) -> Vec<Item> {
    alloc::vec![
            card("Chip Wi-Fi (somente leitura)", &if st.info.wifi.is_empty() { "Sem informação do diagnóstico do Wi-Fi".into() } else { clip(&st.info.wifi, 110) }, None, true, "Diagnóstico completo em /downloads/wifi-diagnostico.txt"),
            card("Wi-Fi · etapa 2 (experimental)", "Toque aqui: acorda o chip Qualcomm, lê o ID e observa 15 s (tela parada); grava o resultado", None, true, WIFI2),
            card("Wi-Fi · preparar teste CE/DMA", "Criar automaticamente o arquivo de autorização e executar a verificação segura da memória (sem ativar DMA no chip)", None, true, WIFI_CE_PREFLIGHT),
            card("Wi-Fi · reset controlado da ROM (experimental)", "Executa cold reset e, somente se a ROM responder, CPU warm reset. Pode reiniciar o rádio; não ativa DMA nem carrega firmware.", None, true, WIFI_ROM_RESET),
            card("Wi-Fi · auditoria ROM/CE (C3.44)", "Lê PCI, estado do SoC, FW_INDICATOR e registradores CE0–CE7; não executa reset nem ativa DMA.", None, true, WIFI_ROM_DIAG),
            card("Wi-Fi · auditoria PCIe/BMI (C3.45)", "Confere capacidades PCIe, link, MSI e registradores CE para preparar a comunicação BMI; somente leitura.", None, true, WIFI_C345_DIAG),
            card("Wi-Fi · perfil CE/BMI (C3.46)", "Gera o perfil completo de oito canais conforme ath10k, incluindo a exceção CE5 e a memória necessária; sem escrever no hardware.", None, true, WIFI_C346_PROFILE),
            card("Wi-Fi · planejamento da arena DMA (C3.47)", "Calcula offsets, tamanhos TX/RX, alinhamento e margem de memória; não aloca DMA nem acessa o Qualcomm.", None, true, WIFI_C347_DMA_PLAN),
            card("Wi-Fi · alocar/testar arena DMA (C3.48)", "Reserva memória física contígua e mapeia no processo; testa leitura/escrita CPU. Não ativa bus-master, não publica filas e não acessa o rádio.", None, true, WIFI_C348_DMA_ALLOC),
            card("Wi-Fi · preparar descritores CE7/BMI (C3.49)", "Prepara descritores em RAM e testa barreiras de memória; não publica filas nem ativa DMA.", None, true, WIFI_C349_DMA_PREPARE),
            card("Wi-Fi · testar coerência de cache DMA (C3.50)", "Verifica CLFLUSH/linha de cache e sincroniza buffers em RAM; não publica filas nem ativa bus-master.", None, true, WIFI_C350_CACHE_TEST),
            card("Wi-Fi · sincronização DMA CE7 (C3.51)", "Testa sync_for_device/sync_for_cpu nos descritores e buffers CE7 completos; CPU-only, sem publicar filas ou ativar bus-master.", None, true, WIFI_C351_SYNC_TEST),
            card("Wi-Fi · auditoria da primeira transação BMI (C3.52)", "Valida o comando GET_TARGET_INFO, pré-condições CE0/CE1, isolamento DMA e timeout; somente CPU, não transmite nem ativa bus-master.", None, true, WIFI_C352_BMI_PREFLIGHT),
            card("Wi-Fi · diagnóstico completo seguro (C3.54)", "Executa em sequência as auditorias ROM/PCIe, perfil CE, arena, descritores, cache, BMI e DMAR; sem transmitir, ativar bus-master ou DMA.", None, true, WIFI_C354_FULL_SAFE_SUITE),
            card("Wi-Fi · escopos DMAR do QCA6174 (C3.56)", "Identifica escopos PCI das unidades DRHD/RMRR e procura o BDF 0000:01:00.0; somente leitura, não ativa IOMMU ou DMA.", None, true, WIFI_C356_DMAR_SCOPES),
            card("Wi-Fi · topologia de pontes PCI (C3.57)", "Mapeia pontes, barramentos secundários e caminho até 0000:01:00.0 para cruzar com os escopos DMAR; somente leitura.", None, true, WIFI_C357_PCI_TOPOLOGY),
            card("Wi-Fi · cruzar caminho PCI com DMAR (C3.59)", "Compara o caminho completo da ponte até o QCA6174 com escopos DRHD/RMRR e regra include_all; somente leitura.", None, true, WIFI_C359_DMAR_PATH),
            card("Wi-Fi · auditar unidades DRHD e include_all (C3.60)", "Lista cada unidade DRHD em ordem, seus escopos, segmento, registrador e a unidade include_all candidata; somente leitura, não ativa IOMMU/DMA.", None, true, WIFI_C360_DMAR_UNITS),
            card("Wi-Fi · ler registradores VT-d (C3.62)", "Leitura somente leitura mediada pelo kernel de VER/CAP/ECAP/GCMD/GSTS/RTADDR/CCMD/FSTS; não ativa tradução nem DMA.", None, true, WIFI_C361_IOMMU_PREFLIGHT),
            card("Wi-Fi · preparar tabelas IOMMU (C3.63)", "Constrói Root Table, Context Entry e tabelas de segundo nível em RAM, mapeando apenas uma página de prova; não publica RTADDR nem ativa DMA.", None, true, WIFI_C363_IOMMU_TABLES),
            card("Wi-Fi · auditar RMRR e scopes (C3.64)", "Correlaciona o caminho PCI completo do QCA6174 com DRHD/RMRR e verifica sobreposição com a alocação C3.63; somente leitura.", None, true, WIFI_C364_IOMMU_AUDIT),
            card("Wi-Fi · validar alinhamento RMRR (C3.66)", "Mostra BASE, LIMIT, alinhamento, HOST_ADDRESS_WIDTH e bytes brutos de cada device-scope; somente leitura, não libera DMA.", None, true, WIFI_C366_RMRR_DETAIL),
            card("Wi-Fi · correlacionar scopes RMRR com PCI (C3.67)", "Resolve cada caminho device/function dos scopes ACPI contra PCI config e identifica endpoints/bridges; somente leitura, não publica tabelas nem ativa DMA.", None, true, WIFI_C367_SCOPE_CORRELATION),
            card("Wi-Fi · política RMRR e elegibilidade DMA (C3.68)", "Confere RMRR, scopes PCI, sobreposição com tabelas C3.63 e contextos de dispositivos reservados; somente leitura, não ativa IOMMU/DMA.", None, true, WIFI_C368_DMA_POLICY),
            card("Wi-Fi · inventário PCI e plano de contextos IOMMU (C3.69)", "Enumera funções PCI, correlaciona endpoints RMRR e registra o plano de contextos para DRHD include_all; somente leitura, não publica tabelas nem ativa DMA.", None, true, WIFI_C369_CONTEXT_PLAN),
            card("Wi-Fi · classificar recusas PCI e auditar pontes (C3.70)", "Distingue EACCES da whitelist de falhas reais, relê QCA6174 e pontes PCI; somente leitura, não altera PCI/VT-d nem ativa DMA.", None, true, WIFI_C370_PCI_POLICY_AUDIT),
            card("Wi-Fi · inventário PCI global + mapa de memória (C3.71)", "Lista todas as funções PCI e classifica recusas de leitura; o kernel audita as entradas de memória Multiboot2 no boot. Somente leitura; DMA continua bloqueado.", None, true, WIFI_C371_GLOBAL_PCI_AUDIT),
            card("Wi-Fi · estado VT-d + agentes DMA (C3.85)", "Cruza registradores VT-d somente leitura com o inventário PCI e o estado bus-master; não publica tabelas nem ativa DMA.", None, true, WIFI_C385_VTD_DMA_AUDIT),
            card("Wi-Fi · isolamento global PCI/DMAR (C3.86)", "Correlaciona as 25 funções PCI, pontes, agentes bus-master e scopes DMAR; não amplia whitelist nem altera hardware.", None, true, WIFI_C386_PCI_ISOLATION_AUDIT),
            card("Wi-Fi · classificação de scopes DMAR (C3.87)", "Separa scopes PCI endpoint/bridge de IOAPIC, HPET e namespace ACPI; mantém a auditoria somente leitura.", None, true, WIFI_C387_DMAR_SCOPE_CLASSIFICATION),
            card("Wi-Fi · elegibilidade de isolamento DMA (C3.88)", "Confere associação ANDD única, faixas RMRR, candidato DRHD e endpoints DMA ativos; somente leitura, não ativa VT-d nem DMA.", None, true, WIFI_C388_DMA_ISOLATION_ELIGIBILITY),
            card("Wi-Fi · decodificar capacidades VT-d (C3.94)", "Decodifica CAP/ECAP/CCMD das duas unidades DRHD a partir do snapshot C3.93; somente leitura, sem ativar VT-d ou DMA.", None, true, WIFI_C389_ROOT_CONTEXT_PLAN),
            card("Wi-Fi · auditar IOMMU/DMAR (C3.53)", "Lê tabelas ACPI DMAR e identifica unidades de remapeamento, domínios e regiões reservadas; somente leitura, não ativa IOMMU nem DMA.", None, true, WIFI_C353_DMAR_AUDIT),
            card("Rede Móvel", "Indisponível neste hardware", Some(false), true, NO_NET),
            card("Modo Avião", "Não existe: use a chave Wi-Fi acima para desligar o rádio", Some(false), true, "Modo Avião ainda não existe; desligue o Wi-Fi pela chave"),
            card("Gerenciamento de Dados", "Ainda não mede o uso de dados", None, true, "Medição de uso de dados ainda não existe"),
        ].into_iter().chain(st.info.wifi_log.iter().filter(|l| l.starts_with("[2]") || l.starts_with("[3]") || l.starts_with("[4]")).map(|l| card("Wi-Fi · etapa", &clip(l, 110), None, true, "Diagnóstico completo em /downloads/wifi-diagnostico.txt"))).collect()
}

fn panel_ratio(panel: (usize, usize)) -> &'static str {
    if panel.0 == 0 || panel.1 == 0 { return "desconhecida"; }
    let ratio = panel.0 as f32 / panel.1 as f32;
    if (ratio - 1.5).abs() < 0.04 { "3:2" }
    else if (ratio - 16.0 / 9.0).abs() < 0.04 { "16:9" }
    else if (ratio - 1.6).abs() < 0.04 { "16:10" }
    else if (ratio - 4.0 / 3.0).abs() < 0.04 { "4:3" }
    else { "proporção do painel" }
}

fn clip(s: &str, n: usize) -> String { if s.chars().count() > n { s.chars().take(n - 1).chain(core::iter::once('…')).collect() } else { s.into() } }

fn item_h(k: Kind, u: f32) -> f32 {
    match k { Kind::Card { .. } | Kind::WifiNet(_) | Kind::Choice(_) => 64.0 * u, Kind::Heading => 74.0 * u, Kind::Brightness | Kind::Quality | Kind::Resolution | Kind::Profile => 96.0 * u, Kind::BatteryHero => 112.0 * u, Kind::Styles => 300.0 * u, Kind::Wall { n, .. } => (62.0 + (n.div_ceil(WALL_COLS)) as f32 * 52.0) * u, Kind::Modes(n) => (58.0 + (n.div_ceil(MODE_COLS)) as f32 * 52.0) * u }
}

/// Geometria compartilhada pelo desenho e pelo toque.
pub(super) struct Layout {
    pub side_w: f32,
    // Uma linha por página: com 10 linhas e 9 páginas, tocar a 10ª (invisível) levava a
    // `page = 9` e o próximo desenho estourava `PAGES[9]` (pânico do shell).
    pub rows: [Rect; PAGES.len()],
    pub search: Rect,
    pub items: Vec<Rect>,
}

fn layout(body: Rect, u: f32, its: &[Item], scroll: f32) -> Layout {
    let w = body.w;
    let side_w = (w * 0.30).clamp(190.0 * u, 320.0 * u).min(w * 0.5);
    let mut rows = [Rect::new(0.0, 0.0, 0.0, 0.0); PAGES.len()];
    // C25: nove páginas; numa janela baixa as linhas encolhem para caber (até 40u)
    let step = ((body.h - 20.0 * u) / PAGES.len() as f32).clamp(40.0 * u, 54.0 * u);
    for (i, r) in rows.iter_mut().enumerate() {
        *r = Rect::new(8.0 * u, body.y + 12.0 * u + i as f32 * step, side_w - 16.0 * u, step - 4.0 * u);
    }
    let cw = w - side_w;
    let sw = (cw * 0.42).clamp(110.0 * u, 260.0 * u);
    let search = Rect::new(w - sw - 16.0 * u, body.y + 14.0 * u, sw, 38.0 * u);
    let (x, iw) = (side_w + 16.0 * u, cw - 32.0 * u);
    let mut y = body.y + 78.0 * u;
    let mut rs = Vec::new();
    for it in its {
        let h = item_h(it.kind, u);
        rs.push(Rect::new(x, y - scroll, iw, h));
        y += h + 8.0 * u;
    }
    Layout { side_w, rows, search, items: rs }
}

fn slider_track(r: Rect, u: f32) -> Rect { Rect::new(r.x + 20.0 * u, r.y + 66.0 * u, r.w - 40.0 * u, 8.0 * u) }

/// `n` botoes em grade `cols` colunas dentro do cartao `r` (a partir de 50u do topo).
fn grid_buttons(r: Rect, u: f32, n: usize, cols: usize, row_h: f32) -> Vec<Rect> {
    let gap = 8.0 * u;
    let bw = (r.w - 40.0 * u - (cols as f32 - 1.0) * gap) / cols as f32;
    (0..n).map(|i| Rect::new(r.x + 20.0 * u + (i % cols) as f32 * (bw + gap), r.y + 50.0 * u + (i / cols) as f32 * (row_h + gap), bw, row_h)).collect()
}
const WALL_COLS: usize = 10;
fn wall_buttons(r: Rect, u: f32, n: usize) -> Vec<Rect> { grid_buttons(r, u, n, WALL_COLS, 44.0 * u) }
fn qual_buttons(r: Rect, u: f32) -> Vec<Rect> { grid_buttons(r, u, 3, 3, 36.0 * u) }
fn profile_buttons(r: Rect, u: f32) -> Vec<Rect> { grid_buttons(r, u, 3, 3, 36.0 * u) }
/// Ordem dos botões do modo: Desempenho, Equilibrado, Economia (os números da dica: 1, 0, 2).
const PROFILE_ORDER: [u8; 3] = [1, 0, 2];
fn mode_buttons(r: Rect, u: f32, n: usize) -> Vec<Rect> { grid_buttons(r, u, n, MODE_COLS, 44.0 * u) }
/// C32: as duas prévias de estilo dentro do cartão (lado a lado; numa janela estreita, uma embaixo da outra).
fn style_tiles(r: Rect, u: f32) -> [Rect; 2] {
    let gap = 14.0 * u;
    if r.w >= 520.0 * u {
        let w = (r.w - gap) * 0.5;
        [Rect::new(r.x, r.y, w, r.h), Rect::new(r.x + w + gap, r.y, w, r.h)]
    } else {
        let h = (r.h - gap) * 0.5;
        [Rect::new(r.x, r.y, r.w, h), Rect::new(r.x, r.y + h + gap, r.w, h)]
    }
}


// ───────────── ícones da barra lateral ─────────────
fn side_icon(cv: &mut Canvas, icon_idx: usize, cx: f32, cy: f32, u: f32) {
    let i = PAGE_ICONS[icon_idx.min(PAGES.len() - 1)];
    let cols = [0x2f8cff, 0x3b6fe0, 0x1fb5a8, 0x8a5cf0, 0xf08a24, 0x7c8794, 0x2eb872, 0x34b24a, 0xd9467a, 0x6d7a8c, 0xe0457a];
    let c = cols[i];
    let sq = 32.0 * u;
    let base = rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    if crate::theme::ferstyle() {
        // C32: ladrilho com gradiente vivo, brilho e borda clara, como os ícones dos apps no FerStyle
        let r = Rect::new(cx - sq * 0.5, cy - sq * 0.5, sq, sq);
        let base = crate::theme::map(base);
        let raw = cv.raw;
        cv.raw = true;
        let rad = crate::theme::radius(8.0 * u, sq, sq);
        cv.rrect(r, rad, Paint::VGrad(lerp_color(base, WHITE, 0.28), base), 1.0);
        cv.rrect(Rect::new(r.x + 1.5 * u, r.y + 1.0 * u, r.w - 3.0 * u, r.h * 0.45), rad * 0.8, Paint::VGrad(argb(70, 255, 255, 255), argb(0, 255, 255, 255)), 1.0);
        cv.rrect_stroke(r.inset(0.5 * u), rad, 1.0 * u, fade(lerp_color(base, WHITE, 0.55), 0.8));
        cv.raw = raw;
    } else {
    cv.rrect(Rect::new(cx - sq * 0.5, cy - sq * 0.5, sq, sq), 8.0 * u, Paint::Solid(base), 1.0);
    }
    let k = u;
    match i {
        0 => {
            for r in [5.0, 9.5, 14.0] { cv.arc(cx, cy + 6.0 * k, r * k, -PI / 2.0 - 0.8, -PI / 2.0 + 0.8, 1.8 * k, WHITE); }
            cv.circle(cx, cy + 6.0 * k, 1.8 * k, Paint::Solid(WHITE), 1.0);
        }
        1 => cv.polyline(&[(cx - 5.0 * k, cy - 5.0 * k), (cx + 5.0 * k, cy + 5.0 * k), (cx, cy + 10.0 * k), (cx, cy - 10.0 * k), (cx + 5.0 * k, cy - 5.0 * k), (cx - 5.0 * k, cy + 5.0 * k)], 1.8 * k, WHITE),
        2 => {
            cv.rrect_stroke(Rect::new(cx - 10.0 * k, cy - 8.0 * k, 20.0 * k, 13.0 * k), 2.0 * k, 1.8 * k, WHITE);
            cv.line(cx, cy + 5.0 * k, cx, cy + 9.0 * k, 1.8 * k, WHITE);
            cv.line(cx - 5.0 * k, cy + 9.5 * k, cx + 5.0 * k, cy + 9.5 * k, 1.8 * k, WHITE);
        }
        3 => {
            cv.rrect(Rect::new(cx - 10.0 * k, cy - 3.5 * k, 5.0 * k, 7.0 * k), 1.0 * k, Paint::Solid(WHITE), 1.0);
            cv.tri((cx - 6.0 * k, cy - 3.5 * k), (cx + 1.0 * k, cy - 9.0 * k), (cx + 1.0 * k, cy + 9.0 * k), WHITE);
            cv.tri((cx - 6.0 * k, cy + 3.5 * k), (cx + 1.0 * k, cy - 9.0 * k), (cx + 1.0 * k, cy + 9.0 * k), WHITE);
            cv.arc(cx + 1.0 * k, cy, 6.0 * k, -0.9, 0.9, 1.8 * k, WHITE);
        }
        4 => {
            cv.circle(cx, cy - 2.0 * k, 7.5 * k, Paint::Solid(WHITE), 1.0);
            cv.rrect(Rect::new(cx - 9.0 * k, cy - 2.0 * k, 18.0 * k, 8.0 * k), 2.0 * k, Paint::Solid(WHITE), 1.0);
            cv.circle(cx, cy + 9.0 * k, 2.4 * k, Paint::Solid(WHITE), 1.0);
        }
        5 => {
            for j in 0..3 { cv.rrect(Rect::new(cx - 10.0 * k, cy - 9.0 * k + j as f32 * 7.0 * k, 20.0 * k, 5.0 * k), 2.0 * k, Paint::Solid(WHITE), if j == 2 { 0.55 } else { 1.0 }); }
        }
        6 => {
            cv.polyline(&[(cx, cy - 10.0 * k), (cx + 9.0 * k, cy - 6.0 * k), (cx + 8.0 * k, cy + 3.0 * k), (cx, cy + 10.0 * k), (cx - 8.0 * k, cy + 3.0 * k), (cx - 9.0 * k, cy - 6.0 * k), (cx, cy - 10.0 * k)], 1.8 * k, WHITE);
            cv.polyline(&[(cx - 4.0 * k, cy), (cx - 1.0 * k, cy + 3.0 * k), (cx + 4.5 * k, cy - 3.0 * k)], 1.8 * k, WHITE);
        }
        7 => {
            // bateria deitada com o polo à direita e um raio
            cv.rrect_stroke(Rect::new(cx - 11.0 * k, cy - 6.0 * k, 19.0 * k, 12.0 * k), 2.5 * k, 1.8 * k, WHITE);
            cv.rrect(Rect::new(cx + 8.5 * k, cy - 2.5 * k, 2.5 * k, 5.0 * k), 1.0 * k, Paint::Solid(WHITE), 1.0);
            cv.tri((cx - 1.0 * k, cy - 5.0 * k), (cx - 5.0 * k, cy + 1.0 * k), (cx - 0.5 * k, cy + 0.5 * k), WHITE);
            cv.tri((cx - 0.5 * k, cy - 0.5 * k), (cx + 3.0 * k, cy - 1.0 * k), (cx - 2.0 * k, cy + 5.0 * k), WHITE);
        }
        8 => {
            cv.rrect_stroke(Rect::new(cx - 10.0 * k, cy - 8.0 * k, 20.0 * k, 16.0 * k), 2.5 * k, 1.8 * k, WHITE);
            cv.polyline(&[(cx - 8.0 * k, cy + 6.0 * k), (cx - 2.0 * k, cy - 1.0 * k), (cx + 2.0 * k, cy + 3.0 * k), (cx + 5.0 * k, cy), (cx + 8.0 * k, cy + 6.0 * k)], 1.8 * k, WHITE);
            cv.circle(cx + 4.0 * k, cy - 4.0 * k, 1.8 * k, Paint::Solid(WHITE), 1.0);
        }
        10 => {
            // paleta de pintor com quatro tintas
            cv.circle(cx, cy, 10.0 * k, Paint::Solid(WHITE), 1.0);
            cv.circle(cx + 4.0 * k, cy + 4.5 * k, 2.6 * k, Paint::Solid(rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)), 1.0);
            for (j, t) in [0x2f8cff_u32, 0xffcc00, 0x34c759, 0x9c27b0].iter().enumerate() {
                let a = -2.4 + j as f32 * 0.85;
                cv.circle(cx + a.cos() * 5.6 * k, cy + a.sin() * 5.6 * k, 2.0 * k, Paint::Solid(rgb((t >> 16) as u8, (t >> 8) as u8, *t as u8)), 1.0);
            }
        }
        9 => {
            // "i" de informação
            cv.ring(cx, cy, 9.5 * k, 1.8 * k, WHITE);
            cv.circle(cx, cy - 4.5 * k, 1.6 * k, Paint::Solid(WHITE), 1.0);
            cv.line(cx, cy - 1.0 * k, cx, cy + 5.5 * k, 2.0 * k, WHITE);
        }
        _ => {
            cv.arc(cx, cy, 8.0 * k, -2.6, 1.9, 1.9 * k, WHITE);
            cv.tri((cx + 4.0 * k, cy - 11.0 * k), (cx + 11.0 * k, cy - 4.0 * k), (cx + 3.0 * k, cy - 3.0 * k), WHITE);
        }
    }
}

fn toggle(cv: &mut Canvas, cx: f32, cy: f32, on: bool, locked: bool, u: f32) {
    if crate::theme::ferstyle() { return super::ferstyle_toggle(cv, cx, cy, on, locked, u); }
    let (tw, th) = (44.0 * u, 22.0 * u);
    let r = Rect::new(cx - tw * 0.5, cy - th * 0.5, tw, th);
    let a = if locked { 0.45 } else { 1.0 };
    if on {
        cv.rrect(r, th * 0.5, Paint::Solid(ACCENT), a);
        cv.circle(r.x + tw - th * 0.5, cy, th * 0.32, Paint::Solid(WHITE), a);
    } else {
        cv.rrect_stroke(r, th * 0.5, 1.6 * u, argb((255.0 * a) as u8, 0xa0, 0xa0, 0xac));
        cv.circle(r.x + th * 0.5, cy, th * 0.28, Paint::Solid(rgb(0xa0, 0xa0, 0xac)), a);
    }
}

/// Desenha o app inteiro dentro de `body`.
pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &SettingsState, lv: &Live) {
    let its = items(st.page, st, lv);
    let lay = layout(body, u, &its, st.content_scroll);
    cv.rrect(body, 0.0, Paint::Solid(BG), 1.0);
    cv.rrect(Rect::new(0.0, body.y, lay.side_w, body.h), 0.0, Paint::Solid(SIDE), 1.0);
    for (i, name) in PAGES.iter().enumerate() {
        let r = lay.rows[i];
        let sel = i == st.page;
        if sel {
            cv.rrect(r, 8.0 * u, Paint::Solid(SEL), 1.0);
            cv.rrect(Rect::new(r.x + 1.0 * u, r.cy() - 11.0 * u, 3.0 * u, 22.0 * u), 1.5 * u, Paint::Solid(ACCENT), 1.0);
        }
        side_icon(cv, i, r.x + 28.0 * u, r.cy(), u);
        let wt = if sel { Weight::Semi } else { Weight::Regular };
        let label = fonts.fit(wt, 15.0 * u, name, r.w - 60.0 * u);
        cv.text(fonts, wt, 15.0 * u, &label, r.x + 54.0 * u, r.cy() - 10.0 * u, Align::Left, if sel { TEXT } else { rgb(0xc4, 0xc4, 0xce) });
    }
    // busca (visual) e título
    let s = lay.search;
    cv.rrect(s, 8.0 * u, Paint::Solid(CARD), 1.0);
    cv.circle(s.x + 20.0 * u, s.cy() - 1.0 * u, 6.0 * u, Paint::Solid(CARD), 1.0);
    cv.ring(s.x + 20.0 * u, s.cy() - 1.0 * u, 6.0 * u, 1.6 * u, DIM);
    cv.line(s.x + 24.5 * u, s.cy() + 3.5 * u, s.x + 29.0 * u, s.cy() + 8.0 * u, 1.6 * u, DIM);
    cv.text(fonts, Weight::Regular, 14.0 * u, "Pesquisar", s.x + 40.0 * u, s.cy() - 9.0 * u, Align::Left, DIM);
    cv.text(fonts, Weight::Semi, 26.0 * u, PAGES[st.page], lay.side_w + 20.0 * u, body.y + 14.0 * u, Align::Left, TEXT);

    let content_view = Rect::new(lay.side_w, body.y + 62.0 * u, body.w - lay.side_w, body.h - 68.0 * u);
    let saved_clip = cv.get_clip();
    cv.clip_intersect(content_view);
    for (it, r) in its.iter().zip(&lay.items) {
        if r.y + r.h < content_view.y || r.y > content_view.y + content_view.h { continue; }
        if it.kind == Kind::Styles {
            for (k, t) in style_tiles(*r, u).iter().enumerate() { draw_style_tile(cv, fonts, u, *t, k as u8); }
            continue;
        }
        if it.kind == Kind::Heading {
            cv.text(fonts, Weight::Semi, 18.0 * u, &it.title, r.x + 4.0 * u, r.y + 6.0 * u, Align::Left, TEXT);
            for (k, l) in fonts.wrap(Weight::Regular, 14.0 * u, &it.sub, r.w - 8.0 * u).iter().take(2).enumerate() {
                cv.text(fonts, Weight::Regular, 14.0 * u, l, r.x + 4.0 * u, r.y + 32.0 * u + k as f32 * 19.0 * u, Align::Left, rgb(0xa8, 0xae, 0xbc));
            }
            continue;
        }
        cv.rrect(*r, 10.0 * u, Paint::Solid(CARD), 1.0);
        let ty = if matches!(it.kind, Kind::Card { .. } | Kind::WifiNet(_) | Kind::Choice(_)) { r.y + 12.0 * u } else { r.y + 10.0 * u };
        // atraso do bloqueio sem bloqueio automático: apagado (como no GNOME)
        let off = it.kind == Kind::Choice(1) && !lv.lock.auto_lock;
        cv.text(fonts, Weight::Semi, 16.0 * u, &it.title, r.x + 20.0 * u, ty, Align::Left, if off { DIM } else { TEXT });
        cv.text(fonts, Weight::Regular, 13.0 * u, &it.sub, r.x + 20.0 * u, ty + 24.0 * u, Align::Left, DIM);
        match it.kind {
            Kind::Card { toggle: Some(on), locked, .. } => toggle(cv, r.x + r.w - 48.0 * u, r.cy(), on, locked, u),
            Kind::Card { .. } => {}
            Kind::WifiNet(i) => if let Some(n) = st.wifi.nets.get(i) {
                // barras de sinal + cadeado
                let bars = netcore::proto::wifi::bars(n.rssi);
                let (bx, by) = (r.x + r.w - 70.0 * u, r.cy() + 9.0 * u);
                for b in 0..4u8 {
                    let h = (5.0 + 4.0 * b as f32) * u;
                    let c = if b < bars { TEXT } else { rgb(0x4a, 0x50, 0x5c) };
                    cv.rrect(Rect::new(bx + b as f32 * 7.0 * u, by - h, 4.5 * u, h), 1.0 * u, Paint::Solid(c), 1.0);
                }
                if n.sec != netcore::proto::wifi::SEC_OPEN {
                    let (lx, ly) = (r.x + r.w - 30.0 * u, r.cy() - 2.0 * u);
                    let c = if n.sec == netcore::proto::wifi::SEC_WPA2 { TEXT } else { rgb(0xff, 0x9a, 0x8a) };
                    cv.rrect(Rect::new(lx - 6.0 * u, ly, 12.0 * u, 10.0 * u), 2.0 * u, Paint::Solid(c), 1.0);
                    cv.arc(lx, ly, 4.0 * u, PI, 2.0 * PI, 1.8 * u, c);
                }
                if st.wifi.ssid == n.ssid && matches!(st.wifi.state, Some(netcore::proto::wifi::S_LINK | netcore::proto::wifi::S_ONLINE)) {
                    cv.rrect(Rect::new(r.x + 4.0 * u, r.y + 12.0 * u, 4.0 * u, r.h - 24.0 * u), 2.0 * u, Paint::Solid(ACCENT), 1.0);
                }
            },
            Kind::Brightness => {
                let t = slider_track(*r, u);
                let f = ((lv.brightness - 0.1) / 0.9).clamp(0.0, 1.0);
                cv.text(fonts, Weight::Semi, 16.0 * u, &format!("{}%", (lv.brightness * 100.0 + 0.5) as u32), r.x + r.w - 20.0 * u, ty, Align::Right, TEXT);
                if crate::theme::ferstyle() { super::style_slider(cv, t, f, u); } else {
                cv.rrect(t, 4.0 * u, Paint::Solid(rgb(0x3a, 0x40, 0x4c)), 1.0);
                cv.rrect(Rect::new(t.x, t.y, (t.w * f).max(1.0), t.h), 4.0 * u, Paint::Solid(ACCENT), 1.0);
                cv.circle(t.x + t.w * f, t.cy(), 10.0 * u, Paint::Solid(WHITE), 1.0);
                }
            }
            Kind::Resolution => {
                let b = Rect::new(r.x + r.w - 142.0 * u, r.y + 48.0 * u, 122.0 * u, 34.0 * u);
                // C3.195: sem repintar o cartão (cobria o título "Resolução" e a linha de baixo, já desenhados)
                cv.rrect(b, 8.0 * u, Paint::Solid(ACCENT), 1.0);
                cv.text(fonts, Weight::Semi, 13.0 * u, "Automática", b.cx(), b.cy() - 8.0 * u, Align::Center, WHITE);
                cv.text(fonts, Weight::Regular, 11.0 * u, "proporção do painel", b.cx(), b.cy() + 7.0 * u, Align::Center, WHITE);
            }
            Kind::Quality => {
                for (i, b) in qual_buttons(*r, u).iter().enumerate() {
                    let on = lv.cfg.smooth == [Some(false), None, Some(true)][i];
                    cv.rrect(*b, 8.0 * u, Paint::Solid(if on { ACCENT } else { rgb(0x34, 0x3a, 0x46) }), 1.0);
                    cv.text(fonts, Weight::Semi, 13.0 * u, ["Baixo", "Médio", "Alto"][i], b.cx(), b.cy() - 8.0 * u, Align::Center, if on { WHITE } else { rgb(0xc4, 0xc4, 0xce) });
                }
            }
            Kind::Modes(n) => {
                for (i, b) in mode_buttons(*r, u, n).iter().enumerate() {
                    let Some(m) = lv.modes.get(i) else { continue };
                    let on = lv.mode_active == Some(i);
                    let bg = if on { ACCENT } else if m.native { rgb(0x3a, 0x44, 0x56) } else { rgb(0x34, 0x3a, 0x46) };
                    cv.rrect(*b, 8.0 * u, Paint::Solid(bg), 1.0);
                    let fg = if on { WHITE } else { rgb(0xdc, 0xdc, 0xe4) };
                    cv.text(fonts, Weight::Semi, 13.0 * u, &format!("{} × {}", m.w, m.h), b.cx(), b.cy() - 15.0 * u, Align::Center, fg);
                    let tag = if m.native { format!("nativa · {}", m.tag) } else if m.modeset { format!("{} · modeset", m.tag) } else { m.tag.clone() };
                    let tag = fonts.fit(Weight::Regular, 11.0 * u, &tag, b.w - 8.0 * u);
                    cv.text(fonts, Weight::Regular, 11.0 * u, &tag, b.cx(), b.cy() + 2.0 * u, Align::Center, if on { WHITE } else { DIM });
                }
            }
            Kind::Wall { first, n } => {
                for (k, b) in wall_buttons(*r, u, n).iter().enumerate() {
                    let idx = first + k;
                    let on = lv.wall == idx;
                    if on { cv.rrect(b.inset(-3.0 * u), 8.0 * u, Paint::Solid(ACCENT), 1.0); }
                    if let Some(t) = st.thumbs.get(idx) { cv.blit_scaled(t, *b, 6.0 * u, 1.0); }
                    else { cv.rrect(*b, 6.0 * u, Paint::Solid(rgb(0x34, 0x3a, 0x46)), 1.0); }
                }
            }
            Kind::Heading => {}
            Kind::Profile => {
                for (i, b) in profile_buttons(*r, u).iter().enumerate() {
                    let p = PROFILE_ORDER[i];
                    let on = lv.power.profile == p;
                    cv.rrect(*b, 8.0 * u, Paint::Solid(if on { ACCENT } else { rgb(0x34, 0x3a, 0x46) }), 1.0);
                    cv.text(fonts, Weight::Semi, 13.0 * u, super::energia::PROFILE_NAMES[p as usize], b.cx(), b.cy() - 8.0 * u, Align::Center, if on { WHITE } else { rgb(0xc4, 0xc4, 0xce) });
                }
            }
            Kind::BatteryHero => draw_battery_hero(cv, fonts, u, *r, lv),
            Kind::Styles => {}
            Kind::Choice(w) => {
                let label = if w == 0 { BLANK_OPTS[lv.lock.blank].0 } else { LOCK_DELAY_OPTS[lv.lock.delay].0 };
                let off = w == 1 && !lv.lock.auto_lock;
                let (ax, ay) = (r.x + r.w - 26.0 * u, r.cy());
                cv.polyline(&[(ax - 5.0 * u, ay - 2.5 * u), (ax, ay + 2.5 * u), (ax + 5.0 * u, ay - 2.5 * u)], 2.0 * u, if off { DIM } else { TEXT });
                cv.text(fonts, Weight::Regular, 15.0 * u, label, ax - 16.0 * u, ay - 10.0 * u, Align::Right, if off { DIM } else { TEXT });
                if st.drop == Some(w) { cv.rrect_stroke(*r, 10.0 * u, 1.5 * u, ACCENT); }
            }
        }
    }
    cv.set_clip_raw(saved_clip);
    // Barra de rolagem visível e proporcional ao conteúdo; o polegar acompanha o dedo.
    let content_h = its.iter().zip(&lay.items).last().map(|(it, r)| r.y + item_h(it.kind, u) - (body.y + 78.0 * u) + st.content_scroll).unwrap_or(0.0);
    let max_scroll = (content_h - content_view.h).max(0.0);
    if max_scroll > 1.0 {
        let track = Rect::new(body.x + body.w - 7.0 * u, content_view.y + 4.0 * u, 3.0 * u, content_view.h - 8.0 * u);
        let th = (track.h * content_view.h / content_h).clamp(28.0 * u, track.h);
        let ty = track.y + (track.h - th) * (st.content_scroll / max_scroll).clamp(0.0, 1.0);
        cv.rrect(track, 2.0 * u, Paint::Solid(rgb(0x35, 0x3b, 0x47)), 0.8);
        cv.rrect(Rect::new(track.x, ty, track.w, th), 2.0 * u, Paint::Solid(if st.content_dragging { ACCENT } else { rgb(0xa0, 0xa8, 0xb6) }), 1.0);
        // Pequena indicação visual de gesto vertical.
        cv.text(fonts, Weight::Regular, 10.0 * u, "deslize para rolar", track.x - 105.0 * u, content_view.y + content_view.h - 15.0 * u, Align::Left, DIM);
    }
    if let Some(w) = st.drop { draw_drop(cv, fonts, u, w, &lay, &its, lv, body); }
    if let Some(p) = &st.prompt { super::wifi::draw_prompt(cv, fonts, u, body, p); }
}

/// C32: a prévia de um estilo, desenhada NO estilo dela (cores, cantos, fonte, ícones e controles), seja qual for o
/// estilo de agora; a escolhida tem a borda de destaque e o selo "Em uso".
fn draw_style_tile(cv: &mut Canvas, fonts: &mut Fonts, u: f32, r: Rect, k: u8) {
    use crate::theme::{self, fs};
    let now = theme::get();
    let on = now == k;
    let accent = theme::accent();
    theme::set(k);
    let fsy = k == theme::FERSTYLE;
    let (bg, card, text, dim) = if fsy { (fs::BLACK, fs::PANEL, fs::WHITE, rgb(0x98, 0x98, 0x9d)) } else { (rgb(0x15, 0x18, 0x1e), CARD, TEXT, DIM) };
    let rad = 14.0 * u;
    // o contorno da escolhida fica no estilo de agora (é o que diz "é este")
    if on { cv.rrect(r.inset(-3.0 * u), rad + 3.0 * u, Paint::Solid(accent), 1.0); }
    let raw0 = cv.raw;
    let clip0 = cv.get_clip();
    cv.clip_intersect(r);
    cv.raw = true;
    let rr = theme::radius(rad, r.w, r.h);
    cv.rrect(r, rr, Paint::Solid(bg), 1.0);
    cv.rrect_stroke(r, rr, 1.0 * u, if fsy { fs::BORDER } else { rgb(0x34, 0x3a, 0x46) });
    let x0 = r.x + 18.0 * u;
    let mut y = r.y + 14.0 * u;
    if fsy {
        // a faixa de arco-íris do espécime
        let line = Rect::new(r.x + rr, r.y + 1.0 * u, r.w - 2.0 * rr, 3.0 * u);
        super::rainbow_line(cv, line);
    }
    cv.text(fonts, Weight::Bold, 20.0 * u, theme::name(k), x0, y, Align::Left, text);
    if on {
        let b = Rect::new(r.x + r.w - 92.0 * u, y + 1.0 * u, 76.0 * u, 24.0 * u);
        cv.rrect(b, theme::radius(12.0 * u, b.w, b.h), Paint::Solid(if fsy { fs::BLUE } else { ACCENT }), 1.0);
        cv.text(fonts, Weight::Semi, 12.0 * u, "Em uso", b.cx(), b.y + 4.0 * u, Align::Center, WHITE);
    }
    y += 32.0 * u;
    let desc = if fsy { "Preto e cinza puros, cores vivas, cantos redondos, FerStyle Sans" } else { "O visual de sempre: azul, cinza-azulado, FerUi" };
    let desc = fonts.fit(Weight::Regular, 13.0 * u, desc, r.w - 36.0 * u);
    cv.text(fonts, Weight::Regular, 13.0 * u, &desc, x0, y, Align::Left, dim);
    y += 30.0 * u;
    // paleta
    let pal: &[Color] = if fsy { &[fs::BLACK, fs::DARK_GRAY, fs::MID_GRAY, fs::SILVER, fs::WHITE, fs::BLUE, fs::RED, fs::PINK, fs::PURPLE, fs::YELLOW] }
        else { &[rgb(0x15, 0x18, 0x1e), rgb(0x25, 0x2a, 0x33), rgb(0x3a, 0x40, 0x4c), DIM, TEXT, ACCENT, rgb(0xff, 0x5a, 0x5a), rgb(0x34, 0xc7, 0x59), rgb(0xf0, 0x8a, 0x24), rgb(0x8a, 0x5c, 0xf0)] };
    let sw = ((r.w - 36.0 * u) / pal.len() as f32).min(26.0 * u);
    for (i, c) in pal.iter().enumerate() {
        let cx = x0 + sw * (i as f32 + 0.5);
        cv.circle(cx, y + sw * 0.5, sw * 0.38, Paint::Solid(*c), 1.0);
        cv.ring(cx, y + sw * 0.5, sw * 0.38, 1.0 * u, argb(60, 255, 255, 255));
    }
    y += sw + 12.0 * u;
    // a fonte
    cv.text(fonts, Weight::Bold, 40.0 * u, "Aa", x0, y - 4.0 * u, Align::Left, text);
    let fx = x0 + 70.0 * u;
    let fname = if fsy { "FerStyle Sans" } else { "FerUi" };
    cv.text(fonts, Weight::Semi, 15.0 * u, fname, fx, y + 2.0 * u, Align::Left, text);
    cv.text(fonts, Weight::Regular, 12.0 * u, "Regular · Médio · Negrito", fx, y + 24.0 * u, Align::Left, dim);
    y += 58.0 * u;
    // controles: chave ligada, chave desligada, controle deslizante e os botões da janela
    let panel = Rect::new(x0, y, r.w - 36.0 * u, 52.0 * u);
    cv.rrect(panel, theme::radius(10.0 * u, panel.w, panel.h), Paint::Solid(card), 1.0);
    let cy = panel.cy();
    if fsy { super::ferstyle_toggle(cv, panel.x + 34.0 * u, cy, true, false, u); super::ferstyle_toggle(cv, panel.x + 88.0 * u, cy, false, false, u); }
    else {
        let t = |cv: &mut Canvas, x: f32, on: bool| {
            let tr = Rect::new(x - 22.0 * u, cy - 11.0 * u, 44.0 * u, 22.0 * u);
            if on { cv.rrect(tr, 11.0 * u, Paint::Solid(ACCENT), 1.0); cv.circle(tr.x + 33.0 * u, cy, 7.0 * u, Paint::Solid(WHITE), 1.0); }
            else { cv.rrect_stroke(tr, 11.0 * u, 1.6 * u, rgb(0xa0, 0xa0, 0xac)); cv.circle(tr.x + 11.0 * u, cy, 6.2 * u, Paint::Solid(rgb(0xa0, 0xa0, 0xac)), 1.0); }
        };
        t(cv, panel.x + 34.0 * u, true);
        t(cv, panel.x + 88.0 * u, false);
    }
    let (sx0, sx1) = (panel.x + 124.0 * u, panel.x + panel.w - 92.0 * u);
    if sx1 > sx0 + 30.0 * u {
        super::style_slider(cv, Rect::new(sx0, cy - 3.0 * u, sx1 - sx0, 6.0 * u), 0.62, u);
    }
    super::window_buttons_preview(cv, panel.x + panel.w - 76.0 * u, cy, u);
    y += 64.0 * u;
    // ícones
    let ic = crate::icons::IconCtx { hour: 10.0, min: 8.0, sec: 0.0, day: 19, wday: "Sáb" };
    let isz = 40.0 * u;
    let ids = [crate::icons::AppId::Terminal, crate::icons::AppId::Files, crate::icons::AppId::Web, crate::icons::AppId::Settings, crate::icons::AppId::Music, crate::icons::AppId::Tasks, crate::icons::AppId::Camera];
    let n = (((r.w - 36.0 * u) / (isz + 10.0 * u)) as usize).min(ids.len());
    cv.raw = false;
    for (i, id) in ids.iter().take(n).enumerate() {
        let ir = Rect::new(x0 + i as f32 * (isz + 10.0 * u), y, isz, isz);
        if ir.y + ir.h > r.y + r.h - 6.0 * u { break; }
        crate::icons::draw_icon(cv, fonts, *id, ir, 1.0, 0.0, &ic);
    }
    cv.raw = raw0;
    cv.set_clip_raw(clip0);
    theme::set(now);
}

/// C25: o destaque da página Bateria: um medidor grande, a porcentagem, o estado e o tempo.
fn draw_battery_hero(cv: &mut Canvas, fonts: &mut Fonts, u: f32, r: Rect, lv: &Live) {
    use super::energia::hm;
    // o cartão já foi pintado e o título "Bateria" escrito em cima: o medidor fica à direita do título
    let (gx, gy, gw, gh) = (r.x + 20.0 * u, r.y + 44.0 * u, (r.w * 0.34).clamp(90.0 * u, 200.0 * u), 46.0 * u);
    cv.rrect_stroke(Rect::new(gx, gy, gw, gh), 8.0 * u, 2.2 * u, TEXT);
    cv.rrect(Rect::new(gx + gw + 2.0 * u, gy + gh * 0.3, 6.0 * u, gh * 0.4), 2.0 * u, Paint::Solid(TEXT), 1.0);
    let Some(b) = lv.bat else {
        cv.text(fonts, Weight::Regular, 14.0 * u, "sem leitura", gx + gw * 0.5, gy + gh * 0.5 - 9.0 * u, Align::Center, DIM);
        return;
    };
    let f = b.pct as f32 / 100.0;
    let col = if b.state != 0 { rgb(0x34, 0xc7, 0x59) } else if b.pct <= 10 { rgb(0xff, 0x5a, 0x5a) } else if b.pct <= 20 { rgb(0xff, 0xb3, 0x40) } else { ACCENT };
    let inner = Rect::new(gx + 5.0 * u, gy + 5.0 * u, (gw - 10.0 * u) * f, gh - 10.0 * u);
    if inner.w > 1.0 { cv.rrect(inner, 5.0 * u, Paint::Solid(col), 1.0); }
    let tx = gx + gw + 24.0 * u;
    cv.text(fonts, Weight::Semi, 30.0 * u, &format!("{}%", b.pct), tx, gy - 2.0 * u, Align::Left, TEXT);
    let tempo = match (b.state, b.minutes) {
        (0, Some(m)) => format!("{} · resta {}", b.state_label(), hm(m)),
        (1, Some(m)) => format!("{} · cheia em {}", b.state_label(), hm(m)),
        _ => b.state_label().into(),
    };
    let tempo = fonts.fit(Weight::Regular, 14.0 * u, &tempo, (r.x + r.w - tx - 16.0 * u).max(40.0 * u));
    cv.text(fonts, Weight::Regular, 14.0 * u, &tempo, tx, gy + 34.0 * u, Align::Left, if b.critical { rgb(0xff, 0x6b, 0x6b) } else { DIM });
}

/// Opções do menu suspenso `w` e qual está escolhida.
fn drop_opts(w: u8, lv: &Live) -> (Vec<&'static str>, usize) {
    if w == 0 { (BLANK_OPTS.iter().map(|o| o.0).collect(), lv.lock.blank) } else { (LOCK_DELAY_OPTS.iter().map(|o| o.0).collect(), lv.lock.delay) }
}
/// Retângulos do menu suspenso: alinhado à direita da linha, abaixo dela (ou acima, se não couber).
fn drop_rects(u: f32, w: u8, lay: &Layout, its: &[Item], lv: &Live, body: Rect) -> Option<(Rect, Vec<Rect>)> {
    let i = its.iter().position(|it| it.kind == Kind::Choice(w))?;
    let row = lay.items[i];
    let n = drop_opts(w, lv).0.len();
    let (rh, mw) = (40.0 * u, 260.0 * u);
    let mh = n as f32 * rh + 12.0 * u;
    let x = row.x + row.w - mw - 8.0 * u;
    let mut y = row.y + row.h + 4.0 * u;
    if y + mh > body.y + body.h - 8.0 * u { y = (row.y - mh - 4.0 * u).max(body.y + 8.0 * u); }
    let menu = Rect::new(x, y, mw, mh);
    Some((menu, (0..n).map(|k| Rect::new(x + 6.0 * u, y + 6.0 * u + k as f32 * rh, mw - 12.0 * u, rh)).collect()))
}
#[allow(clippy::too_many_arguments)]
fn draw_drop(cv: &mut Canvas, fonts: &mut Fonts, u: f32, w: u8, lay: &Layout, its: &[Item], lv: &Live, body: Rect) {
    let Some((menu, rows)) = drop_rects(u, w, lay, its, lv, body) else { return };
    let (opts, sel) = drop_opts(w, lv);
    cv.shadow(menu, 12.0 * u, 18.0 * u, 6.0 * u, argb(150, 0, 0, 0));
    cv.rrect(menu, 12.0 * u, Paint::Solid(rgb(0x2e, 0x33, 0x3d)), 1.0);
    cv.rrect_stroke(menu, 12.0 * u, 1.0 * u, argb(40, 255, 255, 255));
    for (k, r) in rows.iter().enumerate() {
        if k == sel { cv.rrect(*r, 8.0 * u, Paint::Solid(rgb(0x3a, 0x41, 0x4e)), 1.0); }
        cv.text(fonts, if k == sel { Weight::Semi } else { Weight::Regular }, 15.0 * u, opts[k], r.x + 14.0 * u, r.cy() - 10.0 * u, Align::Left, TEXT);
        if k == sel {
            let (cx, cy) = (r.x + r.w - 22.0 * u, r.cy());
            cv.polyline(&[(cx - 6.0 * u, cy), (cx - 2.0 * u, cy + 4.5 * u), (cx + 6.0 * u, cy - 5.0 * u)], 2.2 * u, ACCENT);
        }
    }
}

enum Hit { Page(usize), Search, Card(&'static str), WifiNet(usize), Slider, Res, Qual(usize), Wall(usize), Choice(u8), Mode(usize), Profile(u8), Style(u8), Nothing }

impl Shell {
    pub fn set_system_info(&mut self, info: SysInfo) { self.settings.info = info; self.dirty = true; }
    /// C3.186: o resumo e as linhas do diagnóstico do Wi-Fi chegam depois, do processo `wifi-diag`.
    pub fn set_wifi_diag_info(&mut self, summary: String, log: Vec<String>) { self.settings.info.wifi = summary; self.settings.info.wifi_log = log; self.dirty = true; }
    pub fn settings_page(&self) -> usize { self.settings.page }
    /// C32: o centro da prévia do estilo `k` na página Estilo (`None` fora dela ou se não aparece).
    pub fn style_tile_center(&self, k: usize) -> Option<(f32, f32)> {
        if self.settings.page != STYLE_PAGE { return None; }
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let its = items(self.settings.page, &self.settings, &self.settings_live());
        let lay = layout(body, self.u, &its, self.settings.content_scroll);
        let i = its.iter().position(|it| it.kind == Kind::Styles)?;
        style_tiles(lay.items[i], self.u).get(k).map(|r| (r.cx(), r.cy()))
    }

    /// Carrega as miniaturas na primeira vez que a pagina de papeis de parede aparece.
    pub(super) fn settings_prepare(&mut self) {
        if self.settings.page == WALL_PAGE && self.settings.thumbs.is_empty() {
            self.settings.thumbs = (0..wallpaper::COUNT).map(wallpaper::thumb).collect();
        }
    }

    pub(super) fn settings_live(&self) -> Live { Live { brightness: self.qs.brightness, cfg: self.disp_cfg, env: self.disp_env, wall: self.wall_idx, lock: self.lock_cfg, notices: self.notices.len(), volume: self.volume, envolvente: self.som_ui.envolvente, boost: self.som_ui.boost, vol_frac: self.vol_frac(),
        modes: self.disp_modes.clone(), mode_active: self.disp_mode_active, disp_info: self.disp_info.clone(),
        bat: self.battery_detail, bat_names: self.battery_names.clone(), power: self.power_cfg, profile_now: self.power_profile(), bat_testing: self.bat_test.running, last_sleep: self.deep.last } }

    fn settings_hit(&self, x: f32, y: f32) -> Hit {
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let lv = self.settings_live();
        let its = items(self.settings.page, &self.settings, &lv);
        let lay = layout(body, u, &its, self.settings.content_scroll);
        if let Some(i) = lay.rows.iter().position(|r| r.contains(x, y)) { return Hit::Page(i); }
        if lay.search.contains(x, y) { return Hit::Search; }
        let view = Rect::new(lay.side_w, body.y + 62.0 * u, body.w - lay.side_w, body.h - 68.0 * u);
        if !view.contains(x, y) { return Hit::Nothing; }
        for (it, r) in its.iter().zip(&lay.items) {
            match it.kind {
                Kind::Brightness => if slider_track(*r, u).inset(-16.0 * u).contains(x, y) { return Hit::Slider; },
                Kind::Resolution => if r.contains(x, y) { return Hit::Res; },
                Kind::Quality => if let Some(i) = qual_buttons(*r, u).iter().position(|b| b.contains(x, y)) { return Hit::Qual(i); },
                Kind::Heading => {}
                Kind::Choice(w) => if r.contains(x, y) { return Hit::Choice(w); },
                Kind::Wall { first, n } => if let Some(i) = wall_buttons(*r, u, n).iter().position(|b| b.inset(-2.0 * u).contains(x, y)) { return Hit::Wall(first + i); },
                Kind::Card { toast, .. } => if r.contains(x, y) { return Hit::Card(toast); },
                Kind::WifiNet(i) => if r.contains(x, y) { return Hit::WifiNet(i); },
                Kind::Modes(n) => if let Some(i) = mode_buttons(*r, u, n).iter().position(|b| b.contains(x, y)) { return Hit::Mode(i); },
                Kind::Profile => if let Some(i) = profile_buttons(*r, u).iter().position(|b| b.contains(x, y)) { return Hit::Profile(PROFILE_ORDER[i]); },
                Kind::BatteryHero => {}
                Kind::Styles => if let Some(k) = style_tiles(*r, u).iter().position(|t| t.contains(x, y)) { return Hit::Style(k as u8); },
            }
        }
        Hit::Nothing
    }

    fn settings_set_slider(&mut self, x: f32) {
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let lv = self.settings_live();
        let its = items(self.settings.page, &self.settings, &lv);
        let lay = layout(body, u, &its, self.settings.content_scroll);
        if let Some((_, r)) = its.iter().zip(&lay.items).find(|(it, _)| it.kind == Kind::Brightness) {
            let t = slider_track(*r, u);
            let f = ((x - t.x) / t.w).clamp(0.0, 1.0);
            self.set_brightness(if f >= 1.0 { 1.0 } else { 0.1 + 0.9 * f });
        }
    }

    /// Toque no corpo do app. Devolve `true` se começou a arrastar o controle de brilho.
    pub(super) fn settings_down(&mut self, x: f32, y: f32) -> bool {
        if self.settings.prompt.is_some() { return false; }
        if matches!(self.settings_hit(x, y), Hit::Slider) { self.settings_set_slider(x); return true; }
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let lv = self.settings_live();
        let its = items(self.settings.page, &self.settings, &lv);
        let lay = layout(body, self.u, &its, self.settings.content_scroll);
        let view = Rect::new(lay.side_w, body.y + 62.0 * self.u, body.w - lay.side_w, body.h - 68.0 * self.u);
        let total = 16.0 * self.u + its.iter().map(|it| item_h(it.kind, self.u) + 8.0 * self.u).sum::<f32>();
        if view.contains(x, y) && total > view.h {
            self.settings.content_dragging = true;
            self.settings.content_drag_moved = false;
            self.settings.content_drag_y = y;
            self.settings.content_scroll_start = self.settings.content_scroll;
            return true;
        }
        false
    }
    pub(super) fn settings_drag(&mut self, x: f32, y: f32) {
        if self.settings.content_dragging {
            if (y - self.settings.content_drag_y).abs() > 8.0 * self.u { self.settings.content_drag_moved = true; }
            if !self.settings.content_drag_moved { return; }
            let body = win::body_rect(self.w as f32, self.h as f32, self.u);
            let lv = self.settings_live();
            let its = items(self.settings.page, &self.settings, &lv);
            let view_h = body.h - 68.0 * self.u;
            let total = 16.0 * self.u + its.iter().map(|it| item_h(it.kind, self.u) + 8.0 * self.u).sum::<f32>();
            let max_scroll = (total - view_h).max(0.0);
            self.settings.content_scroll = (self.settings.content_scroll_start - (y - self.settings.content_drag_y)).clamp(0.0, max_scroll);
            self.dirty = true;
        } else { self.settings_set_slider(x); }
    }
    pub(super) fn settings_scroll_end(&mut self, x: f32, y: f32) {
        let was_tap = self.settings.content_dragging && !self.settings.content_drag_moved;
        self.settings.content_dragging = false;
        self.settings.content_drag_moved = false;
        if was_tap { self.settings_tap(x, y); }
    }

    /// Só para testes: toca no cartão com esse título na página atual.
    #[cfg(test)]
    pub(super) fn settings_tap_card(&mut self, title: &str) {
        let (u, body) = (self.u, win::body_rect(self.w as f32, self.h as f32, self.u));
        let lv = self.settings_live();
        let its = items(self.settings.page, &self.settings, &lv);
        let lay = layout(body, u, &its, self.settings.content_scroll);
        let i = its.iter().position(|it| it.title == title).expect("cartão");
        let r = lay.items[i];
        self.settings_tap(r.cx(), r.cy());
    }
    #[cfg(test)]
    pub(super) fn settings_tap_test_card(&mut self) { self.settings_tap_card("Testar som"); }

    /// Menu suspenso aberto: escolhe a opção tocada ou fecha (o toque não passa para o que está embaixo).
    fn settings_drop_tap(&mut self, w: u8, x: f32, y: f32) {
        let u = self.u;
        let body = win::body_rect(self.w as f32, self.h as f32, u);
        let lv = self.settings_live();
        let its = items(self.settings.page, &self.settings, &lv);
        let lay = layout(body, u, &its, self.settings.content_scroll);
        self.settings.drop = None;
        if let Some((_, rows)) = drop_rects(u, w, &lay, &its, &lv, body) {
            if let Some(k) = rows.iter().position(|r| r.contains(x, y)) {
                self.sound(Sound::Click);
                let mut c = self.lock_cfg;
                if w == 0 { c.blank = k; } else { c.delay = k; }
                self.set_lock_cfg(c);
                self.say(if w == 0 { if BLANK_OPTS[k].1 > 0.0 { format!("A tela apaga após {} sem uso", BLANK_OPTS[k].0) } else { "A tela não apaga sozinha".into() } }
                    else if k == 0 { "Bloqueia assim que a tela apagar".into() } else { format!("Bloqueia {} depois de a tela apagar", LOCK_DELAY_OPTS[k].0) });
            }
        }
        self.dirty = true;
    }

    pub(super) fn settings_tap(&mut self, x: f32, y: f32) {
        if self.settings.prompt.is_some() { self.prompt_tap(x, y); return; }
        if let Some(w) = self.settings.drop { self.settings_drop_tap(w, x, y); return; }
        let hit = self.settings_hit(x, y);
        self.settings_apply(hit);
    }

    /// Executa a ação de um toque já identificado (página, cartão, opção…).
    fn settings_apply(&mut self, hit: Hit) {
        // toque que o app não sonorizou por conta própria: clique do sistema
        if !matches!(hit, Hit::Nothing | Hit::Slider | Hit::Card(_) | Hit::WifiNet(_)) { self.sound(Sound::Click); }
        if !matches!(hit, Hit::Card(t) if t == MODESET_REQ) { self.modeset_armed = false; }
        match hit {
            Hit::Page(i) => { self.settings.page = i; self.settings.content_scroll = 0.0; self.settings_prepare(); }
            Hit::Choice(w) => { if w == 1 && !self.lock_cfg.auto_lock { self.say("Ligue o bloqueio automático para escolher o atraso".into()); } else { self.settings.drop = Some(w); } }
            Hit::Card(t) if t == LOCK_AUTO => {
                self.sound(Sound::Click);
                let c = LockCfg { auto_lock: !self.lock_cfg.auto_lock, ..self.lock_cfg };
                self.set_lock_cfg(c);
                self.say(if c.auto_lock { "A tela bloqueia depois de apagar".into() } else { "A tela apaga sem bloquear".into() });
            }
            Hit::Card(t) if t == LOCK_NOTIF => {
                self.sound(Sound::Click);
                let c = LockCfg { notif: !self.lock_cfg.notif, ..self.lock_cfg };
                self.set_lock_cfg(c);
                self.say(if c.notif { "Notificações aparecem na tela de bloqueio".into() } else { "A tela de bloqueio não mostra notificações".into() });
            }
            Hit::Card(t) if t == WALL_PICK => {
                self.sound(Sound::Click);
                let from = Rect::new(self.w as f32 * 0.5, self.h as f32 * 0.5, 10.0, 10.0);
                self.win_open(AppId::Files, from);
                self.say("Abra uma imagem e toque em \"Usar como papel de parede\"".into());
            }
            Hit::Wall(i) => { self.set_wallpaper(i); self.say(format!("Papel de parede: {}", wallpaper::name(i))); }
            Hit::Style(k) => {
                if self.style() == k { self.say(format!("O estilo {} já está em uso", crate::theme::name(k))); }
                else { self.set_style(k); self.say(format!("Estilo: {}", crate::theme::name(k))); }
            }
            Hit::Profile(p) => {
                let c = super::energia::PowerCfg { profile: p, ..self.power_cfg };
                self.set_power_cfg(c);
                self.say(match p { 1 => "Modo Desempenho: o processador sobe de frequência mais cedo (gasta mais bateria)".into(), 2 => "Modo Economia: o processador prefere frequências baixas".into(), _ => "Modo Equilibrado".into() });
            }
            Hit::Card(t) if t == SOM_ENVOLVENTE => self.toggle_envolvente(),
            Hit::Card(t) if t == SOM_BOOST => self.ask_volume_boost(),
            Hit::Card(t) if t == BAT_AUTO => {
                self.sound(Sound::Click);
                let c = super::energia::PowerCfg { auto_saver: !self.power_cfg.auto_saver, ..self.power_cfg };
                self.set_power_cfg(c);
                self.say(if c.auto_saver { format!("O modo Economia liga sozinho abaixo de {}% na bateria", super::energia::SAVER_AT_PCT) } else { "Economia automática desligada".into() });
            }
            Hit::Card(t) if t == BAT_PANEL => {
                self.sound(Sound::Click);
                let c = super::energia::PowerCfg { panel_sleep: !self.power_cfg.panel_sleep, ..self.power_cfg };
                self.set_power_cfg(c);
                self.say(if c.panel_sleep { "Com a tela apagada, o painel também desliga (experimental)".into() } else { "Com a tela apagada, só a luz de fundo apaga".into() });
            }
            Hit::Card(t) if t == BAT_DEEP || t == BAT_DEEP_WIFI || t == BAT_DEEP_PANEL => {
                self.sound(Sound::Click);
                let p = self.power_cfg;
                let c = if t == BAT_DEEP { super::energia::PowerCfg { deep: !p.deep, ..p } } else if t == BAT_DEEP_WIFI { super::energia::PowerCfg { deep_wifi: !p.deep_wifi, ..p } } else { super::energia::PowerCfg { deep_panel: !p.deep_panel, ..p } };
                self.set_power_cfg(c);
                self.say(match t {
                    BAT_DEEP if c.deep => "Sono profundo ligado: bloqueado e apagado, o aparelho gasta o mínimo".into(),
                    BAT_DEEP => "Sono profundo desligado: com a tela apagada, só a luz de fundo e o ritmo dos serviços economizam".into(),
                    BAT_DEEP_WIFI if c.deep_wifi => "No sono, o Wi-Fi desliga e volta sozinho ao acordar".into(),
                    BAT_DEEP_WIFI => "No sono, o Wi-Fi continua ligado (gasta mais)".into(),
                    _ if c.deep_panel => "No sono, o painel desliga de verdade".into(),
                    _ => "No sono, só a luz de fundo apaga".into(),
                });
            }
            Hit::Card(t) if t == BAT_TESTER => {
                self.sound(Sound::Click);
                let from = Rect::new(self.w as f32 * 0.5, self.h as f32 * 0.5, 10.0, 10.0);
                self.win_open(AppId::Tasks, from);
                self.say("Monitor: toque em \"Iniciar teste\" no testador da bateria".into());
            }
            Hit::Search => self.say("A busca das configurações ainda não existe".into()),
            Hit::WifiNet(i) => self.wifi_pick(i),
            Hit::Card(t) if t == OPEN_UPDATER => {
                self.sound(Sound::Click);
                self.installer_open_update();
            }
            Hit::Card(t) if t == DISPLAY_REPORT => {
                self.sound(Sound::Click);
                let from = Rect::new(self.w as f32 * 0.5, self.h as f32 * 0.5, 10.0, 10.0);
                self.win_open(AppId::Files, from);
                self.say(DISPLAY_REPORT.into());
            }
            Hit::Card(t) if t == MODESET_REQ => {
                self.sound(Sound::Click);
                // operacao de risco: pede um segundo toque seguido
                if self.modeset_armed {
                    self.modeset_armed = false;
                    self.modeset_req = true;
                    self.say("Reinicializando a saída eDP: a tela apaga por cerca de 1 s…".into());
                } else {
                    self.modeset_armed = true;
                    self.say("Toque de novo para confirmar: o painel desliga, o enlace eDP é treinado de novo e a tela volta (ou volta ao firmware)".into());
                }
            }
            Hit::Mode(i) => {
                if let Some(m) = self.disp_modes.get(i).cloned() {
                    if self.disp_mode_active == Some(i) { self.say(format!("A tela já está em {} × {}", m.w, m.h)); }
                    else { self.mode_req = Some(i); self.say(format!("Trocando para {} × {}…", m.w, m.h)); }
                }
            }
            Hit::Card(t) if t == WIFI_TOGGLE => self.wifi_toggle(),
            Hit::Card(t) if t == WIFI_SCAN => { self.sound(Sound::Click); self.wifi_push(super::wifi::WifiRequest::Scan); self.settings.wifi.state = Some(netcore::proto::wifi::S_SCANNING); }
            Hit::Card(t) if t == WIFI_DISCONNECT => {
                self.sound(Sound::Click);
                self.wifi_push(super::wifi::WifiRequest::Disconnect);
                let name = if self.settings.wifi.saved_ssid.is_empty() { self.settings.wifi.ssid.clone() } else { core::mem::take(&mut self.settings.wifi.saved_ssid) };
                self.say(format!("Rede {} esquecida", name));
            }
            Hit::Card(t) => {
                if t == WIFI2 { self.wifi2 = true; }
                if t == WIFI_CE_PREFLIGHT { self.wifi_ce_preflight = true; self.say("Preparando o teste CE/DMA e criando o arquivo de autorização…".into()); }
                if t == WIFI_ROM_RESET { self.wifi_rom_reset = true; self.say("Executando reset experimental da ROM Qualcomm… mantenha o aparelho ligado.".into()); }
                if t == WIFI_ROM_DIAG { self.wifi_rom_diag = true; self.say("Observando a ROM Qualcomm sem reset, DMA ou firmware…".into()); }
                if t == WIFI_C345_DIAG { self.wifi_c345_diag = true; self.say("Auditando PCIe e transporte BMI Qualcomm sem alterar o hardware…".into()); }
                if t == WIFI_C346_PROFILE { self.wifi_c346_profile = true; self.say("Gerando perfil CE/BMI QCA6174 baseado no ath10k; sem ativar DMA…".into()); }
                if t == WIFI_C347_DMA_PLAN { self.wifi_c347_dma_plan = true; self.say("Calculando arena DMA completa QCA6174 em modo CPU-only…".into()); }
                if t == WIFI_C348_DMA_ALLOC { self.wifi_c348_dma_alloc = true; self.say("Alocando arena contígua de memória para o QCA6174, sem ativar o rádio…".into()); }
                if t == WIFI_C349_DMA_PREPARE { self.wifi_c349_dma_prepare = true; self.say("Preparando descritores CE7/BMI em RAM, sem publicar filas…".into()); }
                if t == WIFI_C350_CACHE_TEST { self.wifi_c350_cache_test = true; self.say("Testando manutenção de cache DMA em RAM, sem ativar o Qualcomm…".into()); }
                if t == WIFI_C351_SYNC_TEST { self.wifi_c351_sync_test = true; self.say("Testando sincronização de propriedade DMA CE7, sem publicar filas…".into()); }
                if t == WIFI_C352_BMI_PREFLIGHT { self.wifi_c352_bmi_preflight = true; self.say("Auditando pré-condições BMI do QCA6174; sem transmissão ou DMA…".into()); }
                if t == WIFI_C353_DMAR_AUDIT { self.wifi_c353_dmar_audit = true; self.say("Lendo ACPI DMAR para verificar suporte de isolamento DMA; sem alterar hardware…".into()); }
                if t == WIFI_C356_DMAR_SCOPES { self.wifi_c356_dmar_scopes = true; self.say("Lendo escopos PCI da tabela DMAR; sem alterar o hardware…".into()); }
                if t == WIFI_C357_PCI_TOPOLOGY { self.wifi_c357_pci_topology = true; self.say("Mapeando pontes PCI e caminho do QCA6174; somente leitura…".into()); }
                if t == WIFI_C359_DMAR_PATH { self.wifi_c359_dmar_path = true; self.say("Cruzando caminho PCI do QCA6174 com escopos DMAR; somente leitura…".into()); }
                if t == WIFI_C360_DMAR_UNITS { self.wifi_c360_dmar_units = true; self.say("Auditando em ordem as unidades DRHD e a regra include_all; somente leitura…".into()); }
                if t == WIFI_C361_IOMMU_PREFLIGHT { self.wifi_c361_iommu_preflight = true; self.say("Lendo registradores VT-d em modo somente leitura; nenhuma escrita ou DMA será executado…".into()); }
                if t == WIFI_C363_IOMMU_TABLES { self.wifi_c363_iommu_tables = true; self.say("Preparando tabelas VT-d em RAM; sem publicar ou ativar DMA…".into()); }
                if t == WIFI_C364_IOMMU_AUDIT { self.wifi_c364_iommu_audit = true; self.say("Auditando RMRR e escopos DMAR do QCA6174; sem publicar tabelas ou ativar DMA…".into()); }
                if t == WIFI_C366_RMRR_DETAIL { self.wifi_c366_rmrr_detail = true; self.say("Validando LIMIT inclusivo e device-scopes RMRR; somente leitura, sem ativar DMA…".into()); }
                if t == WIFI_C367_SCOPE_CORRELATION { self.wifi_c367_scope_correlation = true; self.say("Correlacionando device-scopes RMRR com PCI; somente leitura, sem ativar DMA…".into()); }
                if t == WIFI_C368_DMA_POLICY { self.wifi_c368_dma_policy = true; self.say("Auditando política de memória reservada e elegibilidade DMA; somente leitura…".into()); }
                if t == WIFI_C369_CONTEXT_PLAN { self.wifi_c369_context_plan = true; self.say("Inventariando funções PCI e planejando contextos IOMMU; somente leitura…".into()); }
                if t == WIFI_C370_PCI_POLICY_AUDIT { self.wifi_c370_pci_policy_audit = true; self.say("Classificando recusas de leitura PCI e auditando pontes; somente leitura…".into()); }
                if t == WIFI_C371_GLOBAL_PCI_AUDIT { self.wifi_c371_global_pci_audit = true; self.say("Inventariando todas as funções PCI; somente leitura, DMA permanece bloqueado…".into()); }
                if t == WIFI_C385_VTD_DMA_AUDIT { self.wifi_c385_vtd_dma_audit = true; self.say("Auditando estado VT-d e agentes PCI com DMA; somente leitura, sem alterar hardware…".into()); }
                if t == WIFI_C386_PCI_ISOLATION_AUDIT { self.wifi_c386_pci_isolation_audit = true; self.say("Correlacionando topologia PCI, agentes bus-master e scopes DMAR; somente leitura…".into()); }
                if t == WIFI_C387_DMAR_SCOPE_CLASSIFICATION { self.wifi_c387_dmar_scope_classification = true; self.say("Classificando scopes DMAR PCI e especiais; somente leitura…".into()); }
                if t == WIFI_C388_DMA_ISOLATION_ELIGIBILITY { self.wifi_c388_dma_isolation_eligibility = true; self.say("Auditando elegibilidade de isolamento DMA; somente leitura…".into()); }
                if t == WIFI_C389_ROOT_CONTEXT_PLAN { self.wifi_c389_root_context_plan = true; self.say("Decodificando CAP/ECAP/CCMD do snapshot DRHD; somente leitura, sem ativar VT-d ou DMA…".into()); }
                if t == WIFI_C354_FULL_SAFE_SUITE { self.wifi_c354_full_safe_suite = true; self.say("Executando diagnóstico integrado do QCA6174; nenhuma transmissão ou DMA será iniciado…".into()); }
                if t == TEST_SOUND { self.sound(Sound::Test); } else { self.sound(Sound::Click); self.say(t.into()) }
            }
            Hit::Res => { self.request_display(DisplayCfg::default()); }
            Hit::Qual(i) => { let mut c = self.disp_cfg; c.smooth = [Some(false), None, Some(true)][i]; self.request_display(c); }
            Hit::Slider | Hit::Nothing => {}
        }
        self.dirty = true;
    }

    /// Setas trocam de página. Devolve `true` se consumiu a tecla.
    pub(super) fn settings_key(&mut self, k: Key) -> bool {
        if self.prompt_key(k) { return true; }
        let n = PAGES.len();
        match k {
            // C32: na página Estilo, Esquerda/Direita escolhem o estilo (Fer | FerStyle) pelo teclado
            Key::Left | Key::Right if self.settings.page == STYLE_PAGE => {
                let want = if k == Key::Right { crate::theme::FERSTYLE } else { crate::theme::FER };
                if self.style() != want { self.sound(Sound::Click); self.set_style(want); self.say(format!("Estilo: {}", crate::theme::name(want))); }
                true
            }
            Key::Down => { self.settings.page = (self.settings.page + 1) % n; self.settings_prepare(); true }
            Key::Up => { self.settings.page = (self.settings.page + n - 1) % n; self.settings_prepare(); true }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Shell {
        let mut s = Shell::new(320, 480);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "config".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Settings));
        s
    }
    fn geo(s: &Shell) -> (Layout, Vec<Item>) {
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let its = items(s.settings.page, &s.settings, &s.settings_live());
        (layout(body, s.u, &its, s.settings.content_scroll), its)
    }
    fn tap(s: &mut Shell, x: f32, y: f32) { s.pointer_down(x, y); s.pointer_up(x, y); s.render(); }

    #[test]
    fn c32_pagina_estilo_troca_pelo_toque_e_pelo_teclado() {
        let mut s = open();
        go_page(&mut s, STYLE_PAGE);
        assert_eq!(s.settings.page, STYLE_PAGE);
        assert_eq!(PAGES[STYLE_PAGE], "Estilo");
        assert_eq!(s.style(), crate::theme::FER, "o padrão é o Fer");
        let fer = s.render().px.clone();
        // tela estreita (320 px): as prévias ficam uma embaixo da outra; a de baixo é o FerStyle
        let (x, y) = s.style_tile_center(1).unwrap();
        tap(&mut s, x, y);
        assert_eq!(s.style(), crate::theme::FERSTYLE);
        assert_eq!(s.take_style_change(), Some(crate::theme::FERSTYLE));
        assert_ne!(s.render().px, fer, "o quadro muda no FerStyle");
        s.key(Key::Left);
        assert_eq!(s.style(), crate::theme::FER, "Esquerda volta ao Fer");
        s.key(Key::Right);
        assert_eq!(s.style(), crate::theme::FERSTYLE, "Direita escolhe o FerStyle");
        s.set_style(crate::theme::FER);
    }
    fn go_page(s: &mut Shell, i: usize) { let (l, _) = geo(s); tap(s, l.rows[i].cx(), l.rows[i].cy()); }

    #[test]
    fn sidebar_rows_switch_pages_and_arrows_wrap_around() {
        let mut s = open();
        assert_eq!(s.settings_page(), 0);
        for i in [2usize, 6, 7, 0, PRIVACY_PAGE] {
            go_page(&mut s, i);
            assert_eq!(s.settings_page(), i);
        }
        s.key(Key::Down);
        assert_eq!(s.settings_page(), DEVICES_PAGE);
        go_page(&mut s, ABOUT_PAGE);
        s.key(Key::Down);
        assert_eq!(s.settings_page(), 0, "da última volta para a primeira");
        s.key(Key::Up);
        assert_eq!(s.settings_page(), ABOUT_PAGE);
        assert_eq!(s.foreground(), Some(AppId::Settings), "setas não fecham o app");
        s.key(Key::Escape);
        assert_eq!(s.foreground(), None, "Esc ainda minimiza");
    }

    #[test]
    fn brightness_slider_taps_and_drags_with_a_floor_and_does_not_leak_to_the_window() {
        let mut s = open();
        go_page(&mut s, SCREEN_PAGE);
        let (l, its) = geo(&s);
        let i = its.iter().position(|it| it.kind == Kind::Brightness).unwrap();
        let t = slider_track(l.items[i], s.u);
        tap(&mut s, t.x + t.w * 0.5, t.cy());
        assert!((s.brightness() - 0.55).abs() < 0.02, "meio da trilha = 55% (piso 10%): {}", s.brightness());
        s.pointer_down(t.x + t.w * 0.5, t.cy());
        for k in 1..=10 { s.pointer_move(t.x + t.w * 0.5 - k as f32 * t.w * 0.2, t.cy() + 3.0); s.update(0.016); }
        assert_eq!(s.brightness(), 0.1, "arrastar para fora da esquerda trava no piso");
        for k in 1..=10 { s.pointer_move(t.x + k as f32 * t.w * 0.2, t.cy()); }
        s.pointer_up(t.x + t.w * 2.0, t.cy());
        assert_eq!(s.brightness(), 1.0);
        assert_eq!(s.foreground(), Some(AppId::Settings));
        assert_eq!(s.settings_page(), SCREEN_PAGE);
    }

    #[test]
    fn screen_submenu_does_not_expose_manual_rotation_controls() {
        let mut s = open();
        go_page(&mut s, SCREEN_PAGE);
        let (_, its) = geo(&s);
        // C19: a variante `Kind::Rotation` saiu do código: a tela não tem controle manual de rotação
        assert!(its.iter().all(|it| matches!(it.kind, Kind::Brightness | Kind::Resolution | Kind::Quality | Kind::Card { .. })));
        assert_eq!(s.rotation(), 0);
    }


    #[test]
    fn network_page_shows_only_what_the_service_reports() {
        use netcore::proto::wifi as pw;
        let mut s = open();
        let (l, its) = geo(&s);
        assert!(its[0].sub.contains("Consultando"), "{}", its[0].sub);
        assert!(matches!(its[0].kind, Kind::Card { toggle: Some(false), .. }));
        // sem chip: a chave fica travada e o toque so explica
        s.wifi_state(pw::State { state: pw::S_NO_CHIP, ..Default::default() });
        tap(&mut s, l.items[0].cx(), l.items[0].cy());
        assert!(s.toast.as_ref().is_some_and(|(m, _)| m.contains("QCA6174")));
        assert_eq!(s.take_wifi_request(), None);
        // desligado -> ligar
        s.wifi_state(pw::State { state: pw::S_OFF, ..Default::default() });
        tap(&mut s, l.items[0].cx(), l.items[0].cy());
        assert_eq!(s.take_wifi_request(), Some(super::super::wifi::WifiRequest::Enable));
        // ligado com duas redes: os cartoes aparecem e o diagnostico some
        s.wifi_state(pw::State { state: pw::S_READY, ..Default::default() });
        s.wifi_net(pw::Net { index: 0, total: 2, rssi: -45, sec: pw::SEC_WPA2, channel: 6, ssid: "Casa".into() });
        s.wifi_net(pw::Net { index: 1, total: 2, rssi: -80, sec: pw::SEC_OPEN, channel: 1, ssid: "Cafe".into() });
        let (l, its) = geo(&s);
        assert_eq!(its[1].title, "Procurar redes");
        assert_eq!(its[2].kind, Kind::WifiNet(0));
        assert!(!its.iter().any(|i| i.title.contains("auditoria")), "diagnosticos escondidos com o Wi-Fi ligado");
        tap(&mut s, l.items[3].cx(), l.items[3].cy());
        assert_eq!(s.take_wifi_request(), Some(super::super::wifi::WifiRequest::Connect { ssid: "Cafe".into(), pass: String::new() }));
        tap(&mut s, l.items[2].cx(), l.items[2].cy());
        assert!(s.settings.prompt.is_some(), "WPA2 pede a senha");
        s.render();
        for c in "senha-de-teste".chars() { s.key(Key::Char(c)); }
        s.key(Key::Enter);
        assert_eq!(s.take_wifi_request(), Some(super::super::wifi::WifiRequest::Connect { ssid: "Casa".into(), pass: "senha-de-teste".into() }));
        // conectado: cartao com IP e desconectar
        s.wifi_state(pw::State { state: pw::S_ONLINE, rssi: -45, channel: 6, ip: [192, 168, 1, 9], ssid: "Casa".into() });
        let (l, its) = geo(&s);
        assert!(its[1].sub.contains("192.168.1.9"), "{}", its[1].sub);
        tap(&mut s, l.items[1].cx(), l.items[1].cy());
        assert_eq!(s.take_wifi_request(), Some(super::super::wifi::WifiRequest::Disconnect));
        assert!(s.toast.as_ref().is_some_and(|(m, _)| m.contains("esquecida")));
        // C22.6: desligado com uma rede guardada: ela aparece e da para esquecer
        s.wifi_state(pw::State { state: pw::S_OFF, ..Default::default() });
        s.set_wifi_saved("Casa");
        let (l, its) = geo(&s);
        assert_eq!(its[1].title, "Casa");
        assert!(its[1].sub.contains("volta quando o Wi-Fi ligar"), "{}", its[1].sub);
        tap(&mut s, l.items[1].cx(), l.items[1].cy());
        assert_eq!(s.take_wifi_request(), Some(super::super::wifi::WifiRequest::Disconnect));
        assert!(s.wifi_info().saved_ssid.is_empty());
        // a busca continua dizendo a verdade
        tap(&mut s, l.search.cx(), l.search.cy());
        assert!(s.toast.as_ref().is_some_and(|(m, _)| m.contains("busca")));
    }

    #[test]
    fn privacy_page_reflects_the_real_capabilities() {
        let mut s = open();
        s.set_system_info(SysInfo { version: "9.9.9".into(), caps: CAP_IPC | CAP_FB | CAP_INPUT | CAP_POWER, ..Default::default() });
        go_page(&mut s, PRIVACY_PAGE);
        let (_, its) = geo(&s);
        let on = |t: &str| its.iter().find(|i| i.title == t).map(|i| matches!(i.kind, Kind::Card { toggle: Some(true), .. })).unwrap();
        assert!(on("Tela") && on("Teclado e mouse") && on("Energia") && on("Comunicação (IPC)"));
        assert!(!on("Arquivos") && !on("Criar processos") && !on("Portas de E/S"));
        assert!(its.iter().find(|i| i.title == "Arquivos").unwrap().sub.contains("negada"));
        // cada bit liga exatamente a sua linha (FS e IO não se confundem)
        for (bit, title) in [(CAP_FS, "Arquivos"), (CAP_SPAWN, "Criar processos"), (CAP_IO, "Portas de E/S"), (CAP_FB, "Tela")] {
            s.set_system_info(SysInfo { version: String::new(), caps: bit, ..Default::default() });
            go_page(&mut s, PRIVACY_PAGE);
            let (_, its) = geo(&s);
            // só as permissões (a seção de tela de bloqueio, acima, tem chaves próprias)
            let ons: Vec<&str> = its.iter().filter(|i| matches!(i.kind, Kind::Card { toggle: Some(true), locked: true, .. })).map(|i| i.title.as_str()).collect();
            assert_eq!(ons, [title]);
        }
        go_page(&mut s, ABOUT_PAGE);
        let (_, its) = geo(&s);
        assert!(its[0].sub.contains("Versão ?"), "sem versão informada");
        s.set_system_info(SysInfo { version: "9.9.9".into(), caps: 0, ..Default::default() });
        let (_, its) = geo(&s);
        assert!(its[0].sub.contains("9.9.9"));
    }

    #[test]
    fn screen_page_keeps_auto_resolution_and_three_graphics_levels() {
        let mut s = open();
        s.set_display(DisplayEnv { panel: (1800, 1200), heap_limit: 96 << 20 }, DisplayCfg::default());
        assert!(!PAGES.iter().any(|p| *p == "Resolução"), "menu separado de resolução removido");
        go_page(&mut s, SCREEN_PAGE);
        let (lay, its) = geo(&s);
        assert_eq!(its.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Brilho", "Resolução", "Qualidade gráfica", "Informações do display"]);
        assert!(its[1].sub.contains("Automática") && its[1].sub.contains("1800 × 1200") && its[1].sub.contains("3:2"));
        assert!(its[3].sub.contains("Taxa de atualização: não informada"));
        // A única opção de resolução é Automática; a proporção vem do painel informado pelo driver.
        let r = lay.items[1];
        tap(&mut s, r.cx(), r.cy());
        assert_eq!(s.take_display_request(), Some(DisplayCfg::default()));
        // Qualidade gráfica: Baixo, Médio e Alto.
        let q = lay.items[2];
        let buttons = qual_buttons(q, s.u);
        tap(&mut s, buttons[0].cx(), buttons[0].cy());
        assert_eq!(s.take_display_request().unwrap().smooth, Some(false));
        tap(&mut s, buttons[1].cx(), buttons[1].cy());
        assert_eq!(s.take_display_request().unwrap().smooth, None);
        tap(&mut s, buttons[2].cx(), buttons[2].cy());
        assert_eq!(s.take_display_request().unwrap().smooth, Some(true));
    }

    #[test]
    fn screen_page_lists_driver_modes_and_sends_requests() {
        use crate::shell::DisplayMode;
        let mut s = open();
        s.set_display(DisplayEnv { panel: (1800, 1200), heap_limit: 96 << 20 }, DisplayCfg::default());
        let m = |w, h, native| DisplayMode { w, h, tag: "59,98 Hz".into(), native, modeset: false };
        s.set_display_modes(alloc::vec![m(1800, 1200, true), m(1500, 1000, false), m(1280, 720, false), m(1024, 768, false)], Some(3),
            "SHP 14E0 · 1800 × 1200 @ 59,98 Hz · pixel clock 145,20 MHz · eDP 2 pistas × 2,7 Gb/s · 8 bpc".into());
        go_page(&mut s, SCREEN_PAGE);
        let (lay, its) = geo(&s);
        assert_eq!(its.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Brilho", "Resolução", "Qualidade gráfica", "Informações do display", "Relatório do driver de vídeo", "Reinicializar a saída eDP"]);
        assert!(its[1].sub.contains("4 modos") && its[1].sub.contains("1024 × 768"));
        assert!(its[3].sub.contains("59,98 Hz") && !its[3].sub.contains("não informada"));
        let b = mode_buttons(lay.items[1], s.u, 4);
        tap(&mut s, b[1].cx(), b[1].cy());
        assert_eq!(s.take_mode_request(), Some(1));
        tap(&mut s, b[3].cx(), b[3].cy());
        assert_eq!(s.take_mode_request(), None, "o modo ativo nao gera pedido");
        s.set_display_mode_active(Some(1));
        // o cartão do modeset fica abaixo da dobra: rola a coluna até ele
        s.settings.content_scroll = 240.0 * s.u;
        let (lay, _) = geo(&s);
        let r = lay.items[5];
        tap(&mut s, r.cx(), r.cy());
        assert!(!s.take_modeset_request(), "o primeiro toque so arma");
        tap(&mut s, r.cx(), r.cy());
        assert!(s.take_modeset_request());
        assert!(!s.take_modeset_request(), "um pedido por toque");
        s.render();
    }

    #[test]
    fn set_resolution_rebuilds_the_canvas_and_keeps_rotation() {
        let mut s = Shell::new(1024, 768);
        s.set_resolution(1280, 720);
        assert_eq!((s.w, s.h), (1280, 720));
        s.set_rotation(1);
        assert_eq!((s.w, s.h), (720, 1280));
        s.set_resolution(1200, 800);
        assert_eq!((s.w, s.h, s.rotation()), (800, 1200, 1));
        s.render();
    }

    #[test]
    fn every_page_fits_inside_the_window_and_draws() {
        let mut s = open();
        for p in 0..PAGES.len() {
            go_page(&mut s, p);
            let (l, _) = geo(&s);
            let first = l.items.first().unwrap();
            assert!(first.y + first.h <= s.h as f32, "página {p}: o primeiro cartão não cabe");
            assert!(l.rows[PAGES.len() - 1].y + l.rows[PAGES.len() - 1].h <= s.h as f32);
            s.update(0.016);
            s.render();
        }
    }

    #[test]
    fn wallpaper_page_lists_presets_and_photos_and_applies_the_choice() {
        let mut s = open();
        let mut w = Shell::new(1024, 768);
        std::mem::swap(&mut s, &mut w);
        let _ = w;
        // abre Configuracoes no tamanho grande
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "config".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        let u = s.u;
        let body = win::body_rect(s.w as f32, s.h as f32, u);
        let lay = layout(body, u, &items(0, &s.settings, &s.settings_live()), 0.0);
        let r = lay.rows[WALL_PAGE];
        s.pointer_down(r.cx(), r.cy());
        s.pointer_up(r.cx(), r.cy());
        assert_eq!(s.settings_page(), WALL_PAGE);
        assert_eq!(s.settings.thumbs.len(), wallpaper::COUNT);
        s.render();
        let lv = s.settings_live();
        let its = items(WALL_PAGE, &s.settings, &lv);
        let lay = layout(body, u, &its, s.settings.content_scroll);
        // dois predefinidos
        for want in [7, 2] {
            let (cell, kind) = its.iter().zip(&lay.items).find_map(|(it, r)| match it.kind {
                Kind::Wall { first, n } if (first..first + n).contains(&want) => Some((wall_buttons(*r, u, n)[want - first], it.kind)),
                _ => None,
            }).unwrap();
            let _ = kind;
            s.pointer_down(cell.cx(), cell.cy());
            s.pointer_up(cell.cx(), cell.cy());
            assert_eq!(s.wallpaper(), want);
            assert_eq!(s.take_wallpaper_change(), Some(want));
            assert_eq!(s.take_wallpaper_change(), None);
            s.render();
        }
        // o cartão "Escolher uma foto" abre o Arquivos
        s.settings_tap_card("Escolher uma foto");
        assert_eq!(s.foreground(), Some(AppId::Files));
    }
    fn open_big() -> Shell {
        let mut s = Shell::new(1024, 768);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "config".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Settings));
        s
    }
    fn row(s: &Shell, k: Kind) -> Rect { let (l, its) = geo(s); l.items[its.iter().position(|it| it.kind == k).expect("item")] }

    #[test]
    fn lock_screen_page_has_working_dropdowns_and_switches() {
        let mut s = open_big();
        assert_eq!(PAGES[PRIVACY_PAGE], "Privacidade e segurança");
        go_page(&mut s, PRIVACY_PAGE);
        let (_, its) = geo(&s);
        assert_eq!(its[0].title, "Tela de bloqueio");
        // atraso para apagar: abre o menu e escolhe "5 minutos"
        let r = row(&s, Kind::Choice(0));
        tap(&mut s, r.cx(), r.cy());
        assert_eq!(s.settings.drop, Some(0));
        let (l, its) = geo(&s);
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let (_, opts) = drop_rects(s.u, 0, &l, &its, &s.settings_live(), body).unwrap();
        assert_eq!(opts.len(), BLANK_OPTS.len());
        tap(&mut s, opts[4].cx(), opts[4].cy());
        assert_eq!((s.settings.drop, s.lock_cfg().blank), (None, 4));
        assert_eq!(s.take_lock_change().map(|c| c.blank), Some(4), "o laço principal grava");
        // tocar fora do menu só fecha
        tap(&mut s, r.cx(), r.cy());
        tap(&mut s, 30.0, 700.0);
        assert_eq!((s.settings.drop, s.lock_cfg().blank, s.settings_page()), (None, 4, PRIVACY_PAGE));
        // atraso do bloqueio: "1 minuto"
        let r1 = row(&s, Kind::Choice(1));
        tap(&mut s, r1.cx(), r1.cy());
        let (l, its) = geo(&s);
        let (_, opts) = drop_rects(s.u, 1, &l, &its, &s.settings_live(), body).unwrap();
        tap(&mut s, opts[2].cx(), opts[2].cy());
        assert_eq!(s.lock_cfg().delay, 2);
        // chaves
        s.settings_tap_card(LOCK_AUTO);
        assert!(!s.lock_cfg().auto_lock);
        tap(&mut s, r1.cx(), r1.cy());
        assert_eq!(s.settings.drop, None, "sem bloqueio automático o atraso fica apagado");
        s.settings_tap_card(LOCK_NOTIF);
        assert!(!s.lock_cfg().notif);
    }

    #[test]
    fn c25_pagina_bateria_mostra_saude_troca_o_modo_e_abre_o_testador() {
        use super::super::energia::{BatteryDetail, PowerCfg};
        let mut s = open();
        let b = BatteryDetail { pct: 64, state: 0, ac: Some(false), count: 1, minutes: Some(185), volt_mv: 7_912, power_mw: Some(5_240),
            remaining_mwh: 16_200, full_mwh: 25_300, design_mwh: 27_500, design_mv: 7_660, cycles: Some(142), critical: false };
        s.set_battery_detail(Some(b));
        s.set_battery_names("DYNH01\tSurface\tLION");
        go_page(&mut s, BATTERY_PAGE);
        let (_, its) = geo(&s);
        let sub = |t: &str| its.iter().find(|i| i.title == t).map(|i| i.sub.clone()).unwrap_or_else(|| panic!("{t}: {:?}", its.iter().map(|i| &i.title).collect::<Vec<_>>()));
        assert!(sub("Saúde").starts_with("92% — ótima"), "{}", sub("Saúde"));
        assert!(sub("Saúde").contains("25,3 Wh de 27,5 Wh"));
        assert_eq!(sub("Ciclos de carga"), "142 ciclos completos");
        assert!(sub("Consumo").starts_with("Saindo 5,2 W agora"));
        assert!(sub("Bateria instalada").contains("DYNH01 · Surface · LION"));
        s.render();
        // modo: Economia, depois Desempenho
        let (l, its) = geo(&s);
        let k = its.iter().position(|i| i.kind == Kind::Profile).unwrap();
        // rola até o cartão do modo (na janela pequena ele fica abaixo da área visível)
        s.settings.content_scroll = (l.items[k].y - l.items[0].y).max(0.0);
        let (l, _) = geo(&s);
        let bs = profile_buttons(l.items[k], s.u);
        tap(&mut s, bs[2].cx(), bs[2].cy());
        assert_eq!(s.power_cfg().profile, 2);
        assert_eq!(s.take_power_change().map(|c| c.profile), Some(2));
        tap(&mut s, bs[0].cx(), bs[0].cy());
        assert_eq!(s.power_cfg().profile, 1);
        assert_eq!(fer_abi::energia::profile(s.power_hint()), 1);
        assert_eq!(s.power_hint() & fer_abi::energia::H_ON_BATTERY, fer_abi::energia::H_ON_BATTERY);
        // economia automática: abaixo de 20% na bateria vale Economia mesmo escolhendo Desempenho
        s.set_battery_detail(Some(BatteryDetail { pct: 18, ..b }));
        assert_eq!(s.power_profile(), 2);
        s.set_power_cfg(PowerCfg { auto_saver: false, ..s.power_cfg() });
        assert_eq!(s.power_profile(), 1);
        // o cartão do testador abre o Monitor; o botão de lá liga e desliga o teste e deixa o relatório
        let (l, its) = geo(&s);
        let k = its.iter().position(|i| i.title == "Testador da bateria").unwrap();
        s.settings.content_scroll = (l.items[k].y - l.items[0].y).max(0.0);
        s.settings_tap_card("Testador da bateria");
        for _ in 0..60 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Tasks));
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let bt = super::super::perf::tester_button(body, s.u);
        tap(&mut s, bt.cx(), bt.cy());
        assert!(s.battery_test_running());
        for _ in 0..200 { s.update(0.05); }
        tap(&mut s, bt.cx(), bt.cy());
        assert!(!s.battery_test_running());
        let rep = s.take_battery_report().expect("relatório");
        assert!(rep.contains("testador da bateria") && rep.contains("saúde da bateria: 92%"), "{rep}");
    }

    #[test]
    fn c16_menu_is_grouped_and_every_page_has_its_own_icon() {
        assert_eq!(PAGES, ["Rede e Internet", "Tela", "Bateria", "Papel de parede", "Estilo", "Som", "Notificações", "Privacidade e segurança", "Dispositivos", "Sobre o Fer"]);
        assert_eq!(PAGES[BATTERY_PAGE], "Bateria");
        assert_eq!((PAGES[NET_PAGE], PAGES[SCREEN_PAGE], PAGES[WALL_PAGE], PAGES[SOUND_PAGE]), ("Rede e Internet", "Tela", "Papel de parede", "Som"));
        assert_eq!((PAGES[NOTIF_PAGE], PAGES[PRIVACY_PAGE], PAGES[DEVICES_PAGE], PAGES[ABOUT_PAGE]), ("Notificações", "Privacidade e segurança", "Dispositivos", "Sobre o Fer"));
        let mut icons = PAGE_ICONS.to_vec();
        icons.sort();
        icons.dedup();
        assert_eq!(icons.len(), PAGES.len(), "nenhum ícone repetido");
        let mut s = open();
        s.set_system_info(SysInfo { version: "0.25.0".into(), touch: "ELAN 04F3:2A1C pronto".into(), ..Default::default() });
        go_page(&mut s, DEVICES_PAGE);
        let (_, its) = geo(&s);
        let titles: Vec<&str> = its.iter().map(|i| i.title.as_str()).collect();
        for t in ["Bluetooth", "Disco", "Tela de toque"] { assert!(titles.contains(&t), "{t} em Dispositivos: {titles:?}"); }
        assert!(!titles.iter().any(|t| t.contains("ainda não foi portado")), "o cartão falso do Arquivos saiu");
        go_page(&mut s, ABOUT_PAGE);
        let (_, its) = geo(&s);
        assert!(its[0].sub.contains("0.25.0"));
        // os cartões ocultos da C3.167 não existem mais em página nenhuma
        for p in 0..PAGES.len() {
            go_page(&mut s, p);
            let (_, its) = geo(&s);
            for gone in ["Brilho e vsync por hardware", "Tela cheia 3:2", "Apagar e bloquear a tela", "Abrir Privacidade e segurança"] {
                assert!(!its.iter().any(|i| i.title.contains(gone)), "página {p} ainda tem {gone}");
            }
        }
    }
}
