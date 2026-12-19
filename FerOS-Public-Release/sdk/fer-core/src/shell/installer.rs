//! App **Instalador** (C17): instala o FerOS num disco e atualiza o sistema instalado.
//!
//! * **Instalar** só existe no modo live (o sistema foi iniciado da mídia de instalação, `fer.live=1`): escolher o
//!   disco, confirmar com dois toques (5 s), e os 8 passos de `fer_install::install::STEPS`. Disco sem driver do Fer
//!   (o NVMe do Surface, por enquanto) roda a instalação de teste: o mesmo código, num disco na memória.
//! * **Atualizar**: instalado, procura no servidor (pela rede: Wi-Fi ou cabo) um manifesto assinado mais novo, baixa
//!   só os blocos que mudaram e grava no slot que não está em uso; no modo live, atualiza um FerOS já instalado com a
//!   versão da mídia, sem formatar. Depois do reinício, se a versão nova não subir, o GRUB volta sozinho.
//! * **Cão de guarda**: num sistema instalado a interface confirma o boot (`grubenv`) quando já está no ar há 15 s.
//!
//! O disco, a mídia e o relógio vêm do laço principal por [`InstallerHost`]; a rede, pelos mesmos pedidos do
//! navegador (`net-svc`), com ids próprios.
use super::*;
use alloc::boxed::Box;
use core::task::Poll;
use fer_install::disks::{self, DiskKind, DiskView, Probe, Verdict};
use fer_install::install::{Installer, Media, Progress};
use fer_install::manifest::{FileEntry, Manifest};
use fer_install::update::{self, Fetch, Installed, Updater};
use fer_install::Block;

/// Ids dos pedidos de rede do Instalador (os do navegador são pequenos).
pub const NET_ID_BASE: u32 = 0x7100_0000;
/// Quanto tempo a interface precisa estar no ar para confirmar um boot (o "60 s para provar que subiu" do projeto;
/// a interface já é a prova, então basta ela ficar estável alguns segundos).
pub const COMMIT_AFTER_MS: u64 = 15_000;
/// E/S por volta do laço (a tela continua respondendo durante a instalação).
const BUDGET: usize = 256 * 1024;
const CONFIRM_MS: u64 = 5_000;

/// O que o kernel conta do boot (`SYS_BOOT_INFO`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BootInfo { pub live: bool, pub slot: Option<char>, pub trial: bool, pub root: String,
    /// C22.4: por que a raiz ficou na memória (vazio quando ela é o disco).
    pub root_note: String }
impl BootInfo {
    pub fn parse(text: &str) -> BootInfo {
        let mut b = BootInfo::default();
        for l in text.lines() {
            match l.split_once('=') {
                Some(("live", v)) => b.live = v == "1",
                Some(("trial", v)) => b.trial = v == "1",
                Some(("slot", "A")) => b.slot = Some('A'),
                Some(("slot", "B")) => b.slot = Some('B'),
                Some(("root", v)) => b.root = v.into(),
                Some(("rootnote", v)) => b.root_note = v.into(),
                _ => {}
            }
        }
        b
    }
}

impl BootInfo {
    /// C22.4: as configurações (papel de parede, tela, brilho…) e os arquivos ficam no disco? E a frase que diz isso.
    pub fn persists(&self) -> bool { !self.live && self.root.starts_with("nextfs") }
    pub fn storage_text(&self) -> String {
        if self.persists() {
            return String::from("Configurações e arquivos gravados no disco (NextFS na partição do FerOS); continuam depois de reiniciar");
        }
        if self.live { return String::from("Modo live (mídia de instalação): nada fica gravado; instale o FerOS para guardar as configurações"); }
        let why = if self.root_note.is_empty() { String::new() } else { alloc::format!(" — {}", self.root_note) };
        alloc::format!("NA MEMÓRIA: configurações e arquivos se perdem ao reiniciar{}", why)
    }
}

/// O que só o laço principal (Ring 3, com syscalls) sabe fazer.
pub trait InstallerHost {
    fn boot(&mut self) -> BootInfo;
    fn probes(&mut self) -> Vec<Probe>;
    /// Texto do manifesto assinado da mídia (módulo `manifest` do GRUB), se este boot veio de uma mídia.
    fn media_manifest(&mut self) -> Option<String>;
    /// Roda `f` com o disco `id` e a mídia. `false` se o disco sumiu.
    fn with_disk(&mut self, id: u32, f: &mut dyn FnMut(&mut dyn Block, &mut dyn Media)) -> bool;
    /// Roda `f` só com a mídia (instalação de teste).
    fn with_media(&mut self, f: &mut dyn FnMut(&mut dyn Media));
    fn flush(&mut self, id: u32);
    /// C21: relógio em ms para fatiar o trabalho por TEMPO (a interface nunca espera o disco mais que `SLICE_MS` por
    /// volta). Sem relógio (testes), uma fatia por volta.
    fn clock(&self) -> fn() -> u64 { no_clock }
    /// C21: roda a instalação inteira no disco `id` numa thread própria (a interface nunca espera o disco). Devolve o
    /// `Installer` (`Err`) se não der (disco USB, testes): aí ele roda fatiado no laço, como antes.
    fn start_background(&mut self, _id: u32, inst: Installer) -> Result<(), Installer> { Err(inst) }
    /// C21: progresso da instalação em segundo plano (`None` = nenhuma).
    fn poll_background(&mut self) -> Option<BgProgress> { None }
    /// C21: roda `ScanTask::run` numa thread própria (devolve a tarefa em `Err` se não der: aí roda aqui).
    fn start_scan(&mut self, t: ScanTask) -> Result<(), ScanTask> { Err(t) }
    /// C21: a varredura terminou? Devolve a tarefa com os resultados.
    fn poll_scan(&mut self) -> Option<ScanTask> { None }
}

fn no_clock() -> u64 { 0 }
/// C21: teto de tempo de disco por volta do laço da interface.
pub const SLICE_MS: u64 = 10;
/// C21: pedaço de E/S entre uma olhada no relógio e outra.
const PIECE: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab { Install, Update }

#[derive(Clone, Debug, PartialEq)]
pub enum InstallScreen {
    Disks,
    Confirm { disk: usize, armed_until: Option<u64> },
    Running,
    Finished { ok: bool, msg: String, test: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdScreen {
    Idle,
    Checking,
    UpToDate,
    Found { build: String, version: String, download: u64 },
    Running,
    Finished { ok: bool, msg: String },
    /// C18: uma versão nova já foi baixada e conferida no slot livre (em segundo plano); instala quando a pessoa mandar.
    Ready { build: String, version: String },
}

enum JobDisk { Real(u32), Test(Box<fer_install::testkit::SparseDisk>) }
enum Job {
    Install { inst: Installer, disk: JobDisk },
    Update { upd: Updater, disk: u32, mode: UpdMode },
    /// C21: a instalação no disco `id` roda numa thread de trabalho do host; a interface só lê o progresso.
    Background { id: u32 },
}

/// C21: a varredura dos discos (descrever cada um e ler o que está instalado nele). Ler GPT, FAT e manifestos leva
/// segundos em disco lento: o host roda `run` numa thread própria e devolve a tarefa; o que ele não abriu (pendrive USB,
/// que é da interface) a interface completa depois.
pub struct ScanTask { items: Vec<ScanItem> }
struct ScanItem { probe: Probe, view: Option<DiskView>, installed: Option<Installed>, done: bool }
impl ScanTask {
    fn new(probes: Vec<Probe>) -> ScanTask {
        ScanTask { items: probes.into_iter().map(|probe| ScanItem { probe, view: None, installed: None, done: false }).collect() }
    }
    /// Varre os discos que `open` consegue abrir (`open(id, f)` chama `f` com o disco e devolve `true`).
    pub fn run(&mut self, open: &mut dyn FnMut(u32, &mut dyn FnMut(&mut dyn Block)) -> bool) {
        for it in &mut self.items {
            if it.done { continue; }
            let p = it.probe.clone();
            if p.no_driver || p.kind == DiskKind::Test { it.view = Some(disks::describe(p, None)); it.done = true; continue; }
            let (mut view, mut inst) = (None, None);
            let opened = open(p.id, &mut |b| {
                let v = disks::describe(p.clone(), Some(b));
                // o que está instalado: discos com FerOS e o da raiz (em uso)
                if v.feros_build.is_some() || p.in_use { inst = update::read_installed(b).ok(); }
                view = Some(v);
            });
            if opened { it.view = view; it.installed = inst; it.done = true; }
        }
    }
    fn installed(&self, id: u32) -> Option<Installed> { self.items.iter().find(|it| it.probe.id == id).and_then(|it| it.installed.clone()) }
}

/// C21: progresso de uma instalação em segundo plano (thread de trabalho do host).
pub struct BgProgress {
    pub step: usize,
    pub fraction: f32,
    /// Terminou: o resultado e o `Installer` de volta (o log dele vai para o do Instalador).
    pub done: Option<(Result<(), fer_install::install::InstallError>, Installer)>,
}
/// C18: o que uma atualização faz: `Now` = baixa, confere e arma (o "Atualizar agora"); `Stage` = só baixa e confere
/// (automático, em segundo plano); `InstallStaged` = confere de novo o que já foi baixado, arma e reinicia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdMode { Now, Stage, InstallStaged }

#[derive(Clone, Debug, PartialEq, Eq)]
enum Req { Refresh, Install(usize), Check, Update, MediaUpdate(u32), InstallStaged }

/// C18: primeira procura automática depois do boot (o boot já foi confirmado e a rede subiu) e o intervalo padrão.
pub const AUTO_FIRST_MS: u64 = 90_000;
pub const AUTO_EVERY_MS: u64 = 6 * 3600 * 1000;
/// Depois de uma procura/download automático que falhou, tenta de novo neste prazo.
const AUTO_RETRY_MS: u64 = 30 * 60 * 1000;
/// Em segundo plano: E/S por volta (bem menos que `BUDGET`) e só com a pessoa parada há este tempo.
// C22.9: 16 KiB por volta (era 64 KiB: no Surface cada volta do download em segundo plano parava a interface 25-27 ms,
// visto no `travadas-curtas.txt`; o toque que caía ali demorava a responder)
const BG_BUDGET: usize = 16 * 1024;
const BG_QUIET_S: f32 = 1.5;

/// C22.8: um bloco que falhou (conexão cortada, tempo esgotado, Wi-Fi caiu) é pedido de novo depois destas esperas,
/// antes de a atualização desistir (antes desistia na 1ª falha e recomeçava tudo do zero).
pub const RETRY_WAIT_MS: [u64; 5] = [2_000, 5_000, 15_000, 30_000, 60_000];

/// Pedido de rede pendente / resposta que chegou.
#[derive(Default)]
struct NetState {
    next: u32,
    out: Vec<NetRequest>,
    waiting: Option<(u32, String)>,
    ready: Option<(String, Result<Vec<u8>, String>)>,
    /// C22.8: (url, tentativas que falharam, pedir de novo a partir de) e o relógio (ms) da volta atual.
    retry: Option<(String, usize, u64)>,
    now: u64,
    /// C22.8: quando o pedido em andamento saiu (para o log: quanto cada bloco demorou).
    sent_at: u64,
    pub log: Vec<String>,
}
impl NetState {
    fn get(&mut self, url: &str) -> Poll<Result<Vec<u8>, String>> {
        if self.ready.as_ref().is_some_and(|(u, _)| u == url) {
            let (_, r) = self.ready.take().unwrap();
            let short = url.rsplit('/').next().unwrap_or(url);
            let short = &short[..short.len().min(12)];
            let ms = self.now.saturating_sub(self.sent_at);
            match r {
                Ok(v) => {
                    if self.retry.as_ref().is_some_and(|(u, _, _)| u == url) { self.log.push(alloc::format!("bloco {}: veio na nova tentativa ({} KiB em {} ms)", short, v.len() / 1024, ms)); }
                    self.retry = None;
                    return Poll::Ready(Ok(v));
                }
                // o manifesto nao tenta de novo aqui: quem procura ja passa para o proximo servidor da lista
                Err(e) if url.ends_with("manifest.txt") => { self.retry = None; return Poll::Ready(Err(e)); }
                Err(e) => return self.fail(url, e, ms),
            }
        }
        if self.waiting.as_ref().is_some_and(|(_, u)| u == url) { return Poll::Pending; }
        if self.retry.as_ref().is_some_and(|(u, _, at)| u == url && self.now < *at) { return Poll::Pending; }
        self.sent_at = self.now;
        let id = NET_ID_BASE + (self.next & 0x00FF_FFFF);
        self.next = self.next.wrapping_add(1);
        let spec = netcore::FetchSpec::get(url);
        self.out.push(NetRequest { id, mode: netcore::proto::MODE_FETCH, url: spec.encode(), body: Vec::new() });
        self.waiting = Some((id, url.into()));
        Poll::Pending
    }

    /// Um bloco que falhou (rede ou conteúdo errado): pede de novo depois de `RETRY_WAIT_MS`; desiste depois de 6 falhas.
    fn fail(&mut self, url: &str, e: String, ms: u64) -> Poll<Result<Vec<u8>, String>> {
        let short = url.rsplit('/').next().unwrap_or(url);
        let short = &short[..short.len().min(12)];
        let tries = self.retry.as_ref().filter(|(u, _, _)| u == url).map_or(0, |r| r.1);
        if tries >= RETRY_WAIT_MS.len() {
            self.log.push(alloc::format!("bloco {}: falhou {} vezes ({}); desisto por agora", short, tries + 1, e));
            self.retry = None;
            return Poll::Ready(Err(e));
        }
        let wait = RETRY_WAIT_MS[tries];
        self.log.push(alloc::format!("bloco {}: {} depois de {} ms; tento de novo em {} s ({}a tentativa)", short, e, ms, wait / 1000, tries + 2));
        self.retry = Some((url.into(), tries + 1, self.now + wait));
        Poll::Pending
    }
}

struct NetFetch<'a> { net: &'a mut NetState, base: &'a str }
impl Fetch for NetFetch<'_> {
    fn chunk(&mut self, file: &FileEntry, index: usize, chunk: u64) -> Poll<Result<Vec<u8>, String>> {
        // blocos endereçados pelo conteúdo (o SHA-256 do bloco): o servidor guarda cada bloco uma vez para todas as versões
        let Some(h) = file.parts.get(index) else { return Poll::Ready(Err("manifesto sem os blocos deste arquivo".into())) };
        let url = alloc::format!("{}blocks/{}", self.base, h);
        match self.net.get(&url) {
            // C22.8: confere tamanho e SHA aqui, antes do instalador: um bloco curto (conexão caída no meio, servidor sem
            // Content-Length) ou errado é pedido de novo em vez de derrubar a atualização inteira
            Poll::Ready(Ok(v)) => {
                let off = index as u64 * chunk;
                let want = file.size.saturating_sub(off).min(chunk) as usize;
                let bad = if v.len() != want { Some(alloc::format!("veio com {} KiB de {} KiB", v.len() / 1024, want / 1024)) }
                    else if &fer_install::sha256_hex(&v) != h { Some("SHA-256 não confere".into()) } else { None };
                match bad {
                    Some(e) => { let ms = self.net.now.saturating_sub(self.net.sent_at); self.net.fail(&url, e, ms) }
                    None => Poll::Ready(Ok(v)),
                }
            }
            r => r,
        }
    }
}

pub struct InstallerUi {
    /// C21: varredura dos discos rodando numa thread do host (`rescan`: pediram outra enquanto isso).
    pub scanning: bool,
    pub rescan: bool,
    pub tab: Tab,
    pub boot: Option<BootInfo>,
    pub media: Option<Manifest>,
    pub media_note: String,
    pub disks: Vec<DiskView>,
    pub screen: InstallScreen,
    pub upd: UpdScreen,
    pub step: usize,
    pub fraction: f32,
    /// Sistema que está rodando (instalado): disco da raiz e o que está nele.
    pub installed: Option<(u32, Installed)>,
    /// Modo live: FerOS instalados encontrados nos discos (para "Atualizar sem formatar").
    pub found: Vec<(u32, String, Installed)>,
    pub server: String,
    /// C18: servidores para tentar, em ordem (o build grava os enderecos do computador que fez o `make atualizacao`).
    pub servers: Vec<String>,
    srv_idx: usize,
    /// C18: procurar e baixar sozinho (`automatico=0` em /data/atualizacao.cfg desliga).
    pub auto: bool,
    pub auto_every_ms: u64,
    next_auto_ms: u64,
    /// A procura em andamento foi automática (erros só vão para o log).
    background: bool,
    /// Versão baixada e conferida no slot livre: (build, versão).
    pub staged: Option<(String, String)>,
    pub build: String,
    pub version: String,
    pub pubkey: [u8; 32],
    pub committed: Option<bool>,
    pub error: Option<String>,
    started_ms: u64,
    reqs: Vec<Req>,
    job: Option<Job>,
    found_text: Option<String>,
    net: NetState,
    pub log: Vec<String>,
    /// Foco do teclado: (tela em que foi posto, índice em `hits`). Setas/Tab movem, Enter aciona.
    focus: Option<(u32, usize)>,
    /// C22.9: último quadro pedido pelo anel girando do passo atual (no máximo 20 por segundo).
    spin_t: f32,
    /// C22.9: em segundo plano, a próxima volta (relógio do host, ms) em que o trabalho pode rodar de novo.
    bg_next_ms: u64,
}

impl Default for InstallerUi {
    fn default() -> Self {
        InstallerUi {
            scanning: false, rescan: false,
            tab: Tab::Update, boot: None, media: None, media_note: String::new(), disks: Vec::new(), screen: InstallScreen::Disks,
            upd: UpdScreen::Idle, step: 0, fraction: 0.0, installed: None, found: Vec::new(), server: String::new(),
            servers: Vec::new(), srv_idx: 0, auto: true, auto_every_ms: AUTO_EVERY_MS, next_auto_ms: AUTO_FIRST_MS, background: false, staged: None,
            build: String::new(), version: String::new(), pubkey: [0; 32], committed: None, error: None, started_ms: 0,
            reqs: alloc::vec![Req::Refresh], job: None, found_text: None, net: NetState::default(), log: Vec::new(), focus: None, spin_t: 0.0, bg_next_ms: 0,
        }
    }
}

impl InstallerUi {
    pub fn live(&self) -> bool { self.boot.as_ref().is_some_and(|b| b.live) }
    /// O Instalar só aparece no modo live.
    pub fn tabs(&self) -> &'static [Tab] { if self.live() { &[Tab::Install, Tab::Update] } else { &[Tab::Update] } }
    pub fn busy(&self) -> bool { self.job.is_some() }
    fn quarantined(&self) -> Option<String> {
        let (_, inst) = self.installed.as_ref()?;
        let bad = inst.env.slot_var("fer_bad")?;
        if Some(bad) == self.boot.as_ref().and_then(|b| b.slot) { return None; }
        Some(match (bad == fer_install::grub::other(inst.slot), &inst.other) {
            (true, Some(m)) => alloc::format!("A versão {} não iniciou direito e foi desfeita sozinha. Você está na versão anterior.", m.build),
            _ => "Uma atualização não iniciou direito e foi desfeita sozinha.".into(),
        })
    }
}

/// Identifica a tela atual (o foco do teclado volta ao primeiro botão quando ela muda).
fn screen_sig(ui: &InstallerUi) -> u32 {
    let a = match ui.screen { InstallScreen::Disks => 0, InstallScreen::Confirm { .. } => 1, InstallScreen::Running => 2, InstallScreen::Finished { .. } => 3 };
    let b = match ui.upd { UpdScreen::Idle => 0, UpdScreen::Checking => 1, UpdScreen::UpToDate => 2, UpdScreen::Found { .. } => 3, UpdScreen::Running => 4, UpdScreen::Finished { .. } => 5, UpdScreen::Ready { .. } => 6 };
    (ui.tab == Tab::Update) as u32 | a << 1 | b << 4 | (ui.disks.len() as u32) << 8 | (ui.found.len() as u32) << 16 | (ui.live() as u32) << 24
}

// ───────────────────────────── geometria ─────────────────────────────

struct Geo { col: Rect, tabs: Option<[Rect; 2]>, top: f32 }

fn geo(body: Rect, u: f32, ui: &InstallerUi) -> Geo {
    let w = (body.w - 32.0 * u).min(560.0 * u);
    let col = Rect::new(body.x + (body.w - w) * 0.5, body.y + 8.0 * u, w, body.h - 16.0 * u);
    if ui.tabs().len() == 2 {
        let t = Rect::new(col.x, col.y, col.w, 26.0 * u);
        let half = t.w * 0.5;
        Geo { col, tabs: Some([Rect::new(t.x, t.y, half, t.h), Rect::new(t.x + half, t.y, half, t.h)]), top: t.y + t.h + 18.0 * u }
    } else {
        Geo { col, tabs: None, top: col.y + 8.0 * u }
    }
}

const CARD: Color = rgb(0x1e, 0x20, 0x27);
const BTN: Color = rgb(0x2a, 0x2c, 0x33);
const RED: Color = rgb(0xff, 0x5a, 0x5a);
const GREEN: Color = rgb(0x4c, 0xd9, 0x8a);
const ORANGE: Color = rgb(0xf0, 0xa8, 0x3c);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit { Tab(Tab), Disk(usize), Refresh, Confirm, Back, Reboot, Close, Check, Update, MediaUpdate(usize), InstallStaged, None }

/// Botões e cartões da tela atual, na mesma conta que o desenho usa.
fn hits(fonts: &mut Fonts, body: Rect, u: f32, ui: &InstallerUi) -> Vec<(Rect, Hit)> {
    let g = geo(body, u, ui);
    let mut v = Vec::new();
    if let Some(t) = g.tabs { v.push((t[0], Hit::Tab(Tab::Install))); v.push((t[1], Hit::Tab(Tab::Update))); }
    let c = g.col;
    let bh = 30.0 * u;
    if ui.tab == Tab::Install {
        match &ui.screen {
            InstallScreen::Disks => {
                let mut y = g.top + 62.0 * u;
                for (i, _) in ui.disks.iter().enumerate() { v.push((Rect::new(c.x, y, c.w, 54.0 * u), Hit::Disk(i))); y += 62.0 * u; }
                let note = fonts.wrap(Weight::Regular, 10.0 * u, NOTE, c.w);
                y += note.len() as f32 * 14.0 * u + 8.0 * u;
                v.push((Rect::new(c.x, y, c.w, bh), Hit::Refresh));
            }
            InstallScreen::Confirm { disk, .. } => {
                let y = confirm_buttons_y(fonts, g.top, c.w, u, ui, *disk);
                v.push((Rect::new(c.x, y, c.w, 34.0 * u), Hit::Confirm));
                v.push((Rect::new(c.x, y + 44.0 * u, c.w, bh), Hit::Back));
            }
            InstallScreen::Running => {}
            InstallScreen::Finished { ok, .. } => {
                let y = steps_bottom(g.top, u, 8) + 40.0 * u;
                if *ok { v.push((Rect::new(c.x, y, c.w, bh), Hit::Reboot)); v.push((Rect::new(c.x, y + 40.0 * u, c.w, bh), Hit::Close)); }
                else { v.push((Rect::new(c.x, y, c.w, bh), Hit::Back)); }
            }
        }
    } else if ui.live() {
        let mut y = g.top + 72.0 * u;
        for (i, _) in ui.found.iter().enumerate() { v.push((Rect::new(c.x + 12.0 * u, y + 44.0 * u, c.w - 24.0 * u, 26.0 * u), Hit::MediaUpdate(i))); y += 90.0 * u; }
        if !matches!(ui.upd, UpdScreen::Running) { v.push((Rect::new(c.x, y + 8.0 * u, c.w, bh), Hit::Check)); }
        if let UpdScreen::Finished { ok: true, .. } = ui.upd { v.push((Rect::new(c.x, update_status_y(g.top, u) + 200.0 * u, c.w, bh), Hit::Reboot)); }
    } else {
        let y = update_status_y(g.top, u);
        match &ui.upd {
            UpdScreen::Idle | UpdScreen::UpToDate | UpdScreen::Checking => v.push((Rect::new(c.x, y + 52.0 * u, c.w, bh), Hit::Check)),
            UpdScreen::Found { .. } => { v.push((Rect::new(c.x, y + 52.0 * u, c.w, bh), Hit::Update)); v.push((Rect::new(c.x, y + 92.0 * u, c.w, bh), Hit::Check)); }
            UpdScreen::Ready { .. } => { v.push((Rect::new(c.x, y + 52.0 * u, c.w, bh), Hit::InstallStaged)); v.push((Rect::new(c.x, y + 92.0 * u, c.w, bh), Hit::Check)); }
            UpdScreen::Running => {}
            UpdScreen::Finished { ok, .. } => {
                let by = steps_bottom(y, u, 5) + UPD_BUTTON_GAP * u;
                v.push((Rect::new(c.x, by, c.w, bh), if *ok { Hit::Reboot } else { Hit::Check }));
            }
        }
    }
    v
}

const NOTE: &str = "O disco interno (NVMe/eMMC) do Surface aparece quando o Fer tiver o driver dele; até lá a instalação nele roda no modo de teste, sem gravar nada.";

fn update_status_y(top: f32, u: f32) -> f32 { top + 96.0 * u }
/// Distância do fim da lista de passos ao botão "Reiniciar agora" (cabe a mensagem de 2 linhas entre os dois).
const UPD_BUTTON_GAP: f32 = 62.0;
fn steps_bottom(top: f32, u: f32, n: usize) -> f32 { top + 44.0 * u + n as f32 * 22.0 * u }

fn confirm_lines(ui: &InstallerUi, disk: usize) -> (String, Vec<String>) {
    let Some(d) = ui.disks.get(disk) else { return (String::new(), Vec::new()) };
    let test = d.verdict == Verdict::TestOnly;
    let what = if test {
        alloc::format!("{} ({}) ainda não tem driver no Fer: a instalação vai rodar no modo de teste, num disco na memória. Nada será gravado.", d.probe.name, d.probe.model)
    } else {
        alloc::format!("Tudo em {} ({}, {}) será APAGADO e o FerOS será instalado com NextFS.", d.probe.name, d.probe.model, fer_install::human_size(d.bytes()))
    };
    let parts = if test || d.parts == "vazio" { Vec::new() } else { alloc::vec![d.parts.clone()] };
    (what, parts)
}

fn confirm_buttons_y(fonts: &mut Fonts, top: f32, w: f32, u: f32, ui: &InstallerUi, disk: usize) -> f32 {
    let (what, parts) = confirm_lines(ui, disk);
    let n = fonts.wrap(Weight::Regular, 11.0 * u, &what, w).len();
    let mut y = top + 30.0 * u + n as f32 * 16.0 * u + 8.0 * u;
    if let Some(feros) = ui.disks.get(disk).and_then(|d| d.feros_build.as_ref()) { let _ = feros; y += 16.0 * u; }
    if !parts.is_empty() { y += 16.0 * u + parts.len() as f32 * 15.0 * u; }
    y + 12.0 * u
}

// ───────────────────────────── desenho ─────────────────────────────

fn button(cv: &mut Canvas, fonts: &mut Fonts, r: Rect, u: f32, label: &str, fill: Color, fg: Color) {
    cv.rrect(r, 8.0 * u, Paint::Solid(fill), 1.0);
    cv.text(fonts, Weight::Semi, 11.0 * u, label, r.cx(), r.y + (r.h - 11.0 * u) * 0.5 - 1.0 * u, Align::Center, fg);
}

fn check_icon(cv: &mut Canvas, cx: f32, cy: f32, u: f32, state: u8, t: f32) {
    // 2 feito (verde com visto), 1 atual (anel azul girando), 0 por fazer (anel cinza)
    let r = 7.0 * u;
    match state {
        2 => {
            cv.circle(cx, cy, r, Paint::Solid(GREEN), 1.0);
            cv.polyline(&[(cx - 3.5 * u, cy), (cx - 1.0 * u, cy + 2.8 * u), (cx + 3.8 * u, cy - 2.8 * u)], 1.8 * u, rgb(0x0e, 0x24, 0x18));
        }
        1 => {
            cv.ring(cx, cy, r - 0.8 * u, 1.6 * u, rgb(0x3a, 0x3c, 0x46));
            let a = t * 5.0;
            cv.arc(cx, cy, r - 0.8 * u, a, a + 1.9, 1.8 * u, ACCENT);
        }
        _ => cv.ring(cx, cy, r - 0.8 * u, 1.4 * u, rgb(0x4a, 0x4c, 0x56)),
    }
}

fn draw_steps(cv: &mut Canvas, fonts: &mut Fonts, u: f32, c: Rect, top: f32, names: &[&str], step: usize, done: bool, fraction: f32, t: f32) {
    for (i, n) in names.iter().enumerate() {
        let y = top + 44.0 * u + i as f32 * 22.0 * u;
        let state = if done || i < step { 2 } else if i == step { 1 } else { 0 };
        check_icon(cv, c.x + 8.0 * u, y + 6.0 * u, u, state, t);
        cv.text(fonts, Weight::Regular, 10.5 * u, n, c.x + 26.0 * u, y, Align::Left, if state == 0 { DIM } else { TEXT });
    }
    let by = steps_bottom(top, u, names.len()) + 8.0 * u;
    let track = Rect::new(c.x, by, c.w, 3.5 * u);
    cv.rrect(track, 1.75 * u, Paint::Solid(BTN), 1.0);
    cv.rrect(Rect::new(track.x, track.y, (track.w * fraction.clamp(0.0, 1.0)).max(3.5 * u), track.h), 1.75 * u, Paint::Solid(ACCENT), 1.0);
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, ui: &InstallerUi, apps: &[InstalledApp], t: f32) {
    let g = geo(body, u, ui);
    let c = g.col;
    if let Some(tabs) = g.tabs {
        let all = Rect::new(tabs[0].x, tabs[0].y, c.w, tabs[0].h);
        cv.rrect(all, all.h * 0.5, Paint::Solid(BTN), 1.0);
        for (r, tab, label) in [(tabs[0], Tab::Install, "Instalar"), (tabs[1], Tab::Update, "Atualizar")] {
            let on = ui.tab == tab;
            if on { cv.rrect(r, r.h * 0.5, Paint::Solid(ACCENT), 1.0); }
            cv.text(fonts, if on { Weight::Semi } else { Weight::Regular }, 10.5 * u, label, r.cx(), r.y + 7.0 * u, Align::Center, if on { WHITE } else { DIM });
        }
    }
    let top = g.top;
    if ui.tab == Tab::Install && ui.live() {
        draw_install(cv, fonts, u, c, top, ui, t);
    } else {
        draw_update(cv, fonts, u, c, top, ui, t);
        // a lista de apps instalados (o antigo Gerenciador) so aparece com a tela de atualização parada: com os passos
        // ou o aviso de versão nova ela ficava por cima deles
        if !ui.live() && matches!(ui.upd, UpdScreen::Idle | UpdScreen::UpToDate | UpdScreen::Checking) {
            let ay = update_status_y(top, u) + 150.0 * u;
            if ay + 60.0 * u < body.y + body.h {
                let sub = Rect::new(body.x, ay, body.w, body.y + body.h - ay);
                super::win::draw_installed_apps(cv, fonts, u, sub, apps);
            }
        }
    }
    // foco do teclado por cima de tudo (os cartões cobriam o contorno)
    if let Some((sig, i)) = ui.focus {
        if sig == screen_sig(ui) {
            if let Some((r, _)) = hits(fonts, body, u, ui).get(i) { cv.rrect_stroke(r.inset(-3.0 * u), 10.0 * u, 2.0 * u, ACCENT); }
        }
    }
}

fn draw_install(cv: &mut Canvas, fonts: &mut Fonts, u: f32, c: Rect, top: f32, ui: &InstallerUi, t: f32) {
    match &ui.screen {
        InstallScreen::Disks => {
            cv.text(fonts, Weight::Semi, 15.0 * u, "Instalar o FerOS", c.x, top, Align::Left, TEXT);
            cv.text(fonts, Weight::Regular, 10.0 * u, "Escolha o disco. Todo o conteúdo do disco escolhido será apagado.", c.x, top + 22.0 * u, Align::Left, DIM);
            let (media, col) = match &ui.media {
                Some(m) => (alloc::format!("Mídia: FerOS {} ({})", m.build, m.version), GREEN),
                None => (if ui.media_note.is_empty() { "Mídia de instalação não reconhecida".into() } else { ui.media_note.clone() }, RED),
            };
            cv.text(fonts, Weight::Regular, 10.0 * u, &media, c.x, top + 38.0 * u, Align::Left, col);
            let mut y = top + 62.0 * u;
            if ui.disks.is_empty() {
                cv.text(fonts, Weight::Regular, 10.5 * u, "Nenhum disco encontrado.", c.x, y + 8.0 * u, Align::Left, DIM);
                y += 30.0 * u;
            }
            for d in &ui.disks {
                let r = Rect::new(c.x, y, c.w, 54.0 * u);
                cv.rrect(r, 10.0 * u, Paint::Solid(CARD), 1.0);
                let on = d.selectable();
                let title = alloc::format!("{}  ·  {}", d.probe.name, d.probe.model);
                let title = fonts.fit(Weight::Semi, 11.0 * u, &title, r.w - 110.0 * u);
                cv.text(fonts, Weight::Semi, 11.0 * u, &title, r.x + 12.0 * u, r.y + 7.0 * u, Align::Left, if on { TEXT } else { DIM });
                let size = if d.probe.sectors == 0 { "—".into() } else { fer_install::human_size(d.bytes()) };
                cv.text(fonts, Weight::Semi, 11.0 * u, &size, r.x + r.w - 12.0 * u, r.y + 7.0 * u, Align::Right, if on { ACCENT } else { DIM });
                cv.text(fonts, Weight::Regular, 9.0 * u, d.kind_label(), r.x + 12.0 * u, r.y + 23.0 * u, Align::Left, DIM);
                let (line, col) = match (d.warning(), &d.feros_build) {
                    (w, _) if !w.is_empty() => (w, ORANGE),
                    (_, Some(b)) => (alloc::format!("{} · FerOS {} instalado", d.parts, b), DIM),
                    _ => (d.parts.clone(), DIM),
                };
                let line = fonts.fit(Weight::Regular, 9.0 * u, &line, r.w - 24.0 * u);
                cv.text(fonts, Weight::Regular, 9.0 * u, &line, r.x + 12.0 * u, r.y + 36.0 * u, Align::Left, col);
                y += 62.0 * u;
            }
            for l in fonts.wrap(Weight::Regular, 10.0 * u, NOTE, c.w) { cv.text(fonts, Weight::Regular, 10.0 * u, &l, c.x, y, Align::Left, DIM); y += 14.0 * u; }
            button(cv, fonts, Rect::new(c.x, y + 8.0 * u, c.w, 30.0 * u), u, "Atualizar lista", BTN, TEXT);
        }
        InstallScreen::Confirm { disk, armed_until } => {
            cv.text(fonts, Weight::Semi, 15.0 * u, "Confirmar instalação", c.x, top, Align::Left, RED);
            let (what, parts) = confirm_lines(ui, *disk);
            let mut y = top + 30.0 * u;
            for l in fonts.wrap(Weight::Regular, 11.0 * u, &what, c.w) { cv.text(fonts, Weight::Regular, 11.0 * u, &l, c.x, y, Align::Left, TEXT); y += 16.0 * u; }
            y += 8.0 * u;
            if let Some(b) = ui.disks.get(*disk).and_then(|d| d.feros_build.as_ref()) {
                cv.text(fonts, Weight::Regular, 9.5 * u, &alloc::format!("Este disco tem o FerOS {b}: para manter os dados, use Atualizar."), c.x, y, Align::Left, ORANGE);
                y += 16.0 * u;
            }
            if !parts.is_empty() {
                cv.text(fonts, Weight::Regular, 9.5 * u, "Partições que serão perdidas:", c.x, y, Align::Left, DIM);
                y += 16.0 * u;
                for p in &parts { cv.text(fonts, Weight::Regular, 9.5 * u, &alloc::format!("  {} · {}", ui.disks[*disk].probe.name, p), c.x, y, Align::Left, ORANGE); y += 15.0 * u; }
            }
            let y = confirm_buttons_y(fonts, top, c.w, u, ui, *disk);
            let label = match armed_until {
                Some(until) => { let left = until.saturating_sub((t * 1000.0) as u64).div_ceil(1000).clamp(1, 5); alloc::format!("Toque de novo para apagar e instalar ({left})") }
                None => if ui.disks.get(*disk).is_some_and(|d| d.verdict == Verdict::TestOnly) { "Instalar (teste)".into() } else { "Apagar o disco e instalar".into() },
            };
            button(cv, fonts, Rect::new(c.x, y, c.w, 34.0 * u), u, &label, RED, WHITE);
            button(cv, fonts, Rect::new(c.x, y + 44.0 * u, c.w, 30.0 * u), u, "Voltar", BTN, TEXT);
        }
        InstallScreen::Running | InstallScreen::Finished { .. } => {
            cv.text(fonts, Weight::Semi, 15.0 * u, "Instalando o FerOS", c.x, top, Align::Left, TEXT);
            let fin = if let InstallScreen::Finished { ok, msg, test } = &ui.screen { Some((*ok, msg.clone(), *test)) } else { None };
            if fin.is_none() { cv.text(fonts, Weight::Regular, 10.0 * u, "Não desligue o aparelho nem retire o pendrive.", c.x, top + 22.0 * u, Align::Left, ORANGE); }
            let done = fin.as_ref().is_some_and(|f| f.0);
            draw_steps(cv, fonts, u, c, top, &fer_install::install::STEPS, ui.step, done, if done { 1.0 } else { ui.fraction }, t);
            if let Some((ok, msg, _)) = fin {
                let y = steps_bottom(top, u, 8) + 22.0 * u;
                let line = fonts.fit(Weight::Regular, 10.0 * u, &msg, c.w);
                cv.text(fonts, Weight::Regular, 10.0 * u, &line, c.x, y, Align::Left, if ok { GREEN } else { RED });
                let by = steps_bottom(top, u, 8) + 40.0 * u;
                if ok {
                    button(cv, fonts, Rect::new(c.x, by, c.w, 30.0 * u), u, "Reiniciar agora", ACCENT, WHITE);
                    button(cv, fonts, Rect::new(c.x, by + 40.0 * u, c.w, 30.0 * u), u, "Concluir", BTN, TEXT);
                } else {
                    button(cv, fonts, Rect::new(c.x, by, c.w, 30.0 * u), u, "Voltar", BTN, TEXT);
                }
            }
        }
    }
}

fn draw_update(cv: &mut Canvas, fonts: &mut Fonts, u: f32, c: Rect, top: f32, ui: &InstallerUi, t: f32) {
    if ui.live() {
        cv.text(fonts, Weight::Semi, 15.0 * u, "Atualizar o FerOS", c.x, top, Align::Left, TEXT);
        cv.text(fonts, Weight::Regular, 10.0 * u, "Atualiza o sistema já instalado com a versão desta mídia, sem formatar: seus arquivos ficam.", c.x, top + 22.0 * u, Align::Left, DIM);
        if let Some(m) = &ui.media { cv.text(fonts, Weight::Regular, 10.0 * u, &alloc::format!("Mídia: FerOS {}", m.build), c.x, top + 38.0 * u, Align::Left, GREEN); }
        let mut y = top + 72.0 * u;
        if matches!(ui.upd, UpdScreen::Running | UpdScreen::Finished { .. }) {
            let names = if let Some(Job::Update { upd, .. }) = &ui.job { upd.steps() } else { &update::STEPS_MEDIA };
            let fin = matches!(ui.upd, UpdScreen::Finished { ok: true, .. });
            draw_steps(cv, fonts, u, c, update_status_y(top, u), names, ui.step, fin, if fin { 1.0 } else { ui.fraction }, t);
            if let UpdScreen::Finished { ok, msg } = &ui.upd {
                let ly = update_status_y(top, u) + 176.0 * u;
                for (i, l) in fonts.wrap(Weight::Regular, 10.0 * u, msg, c.w).into_iter().take(2).enumerate() { cv.text(fonts, Weight::Regular, 10.0 * u, &l, c.x, ly + i as f32 * 13.0 * u, Align::Left, if *ok { GREEN } else { RED }); }
                if *ok { button(cv, fonts, Rect::new(c.x, update_status_y(top, u) + 200.0 * u, c.w, 30.0 * u), u, "Reiniciar agora", ACCENT, WHITE); }
            }
            return;
        }
        if ui.found.is_empty() { cv.text(fonts, Weight::Regular, 10.5 * u, "Nenhum FerOS instalado encontrado nos discos.", c.x, y, Align::Left, DIM); y += 24.0 * u; }
        for (_, label, inst) in &ui.found {
            let r = Rect::new(c.x, y, c.w, 80.0 * u);
            cv.rrect(r, 10.0 * u, Paint::Solid(CARD), 1.0);
            let b = inst.manifest.as_ref().map(|m| m.build.clone()).unwrap_or_else(|| "?".into());
            cv.text(fonts, Weight::Semi, 11.0 * u, &alloc::format!("FerOS {b}"), r.x + 12.0 * u, r.y + 8.0 * u, Align::Left, TEXT);
            cv.text(fonts, Weight::Regular, 9.0 * u, &alloc::format!("{label} · slot {}", inst.slot), r.x + 12.0 * u, r.y + 23.0 * u, Align::Left, DIM);
            let newer = ui.media.as_ref().is_some_and(|m| m.is_newer_than(&b));
            let msg = match &ui.media { Some(m) if newer => alloc::format!("Versão {} disponível", m.build), Some(_) => "A mídia tem a mesma versão (ou mais velha)".into(), None => "Sem mídia".into() };
            cv.text(fonts, Weight::Regular, 9.0 * u, &msg, r.x + 12.0 * u, r.y + 36.0 * u, Align::Left, if newer { GREEN } else { DIM });
            button(cv, fonts, Rect::new(r.x + 12.0 * u, r.y + 44.0 * u + 4.0 * u, r.w - 24.0 * u, 24.0 * u), u, "Atualizar sem formatar", if newer { ACCENT } else { BTN }, WHITE);
            y += 90.0 * u;
        }
        button(cv, fonts, Rect::new(c.x, y + 8.0 * u, c.w, 30.0 * u), u, "Procurar de novo", BTN, TEXT);
        if let Some(e) = &ui.error { let e = fonts.fit(Weight::Regular, 10.0 * u, e, c.w); cv.text(fonts, Weight::Regular, 10.0 * u, &e, c.x, y + 48.0 * u, Align::Left, RED); }
        return;
    }
    cv.text(fonts, Weight::Semi, 15.0 * u, "Atualizar o FerOS", c.x, top, Align::Left, TEXT);
    cv.text(fonts, Weight::Regular, 9.5 * u, "Versão em uso", c.x, top + 24.0 * u, Align::Left, DIM);
    let cur = if ui.build.is_empty() { alloc::format!("FerOS {}", ui.version) } else { alloc::format!("FerOS {}", ui.build) };
    cv.text(fonts, Weight::Semi, 15.0 * u, &cur, c.x, top + 38.0 * u, Align::Left, TEXT);
    let slot = ui.boot.as_ref().and_then(|b| b.slot).map(|s| alloc::format!("slot {s} · ")).unwrap_or_default();
    let state = match (ui.boot.as_ref().is_some_and(|b| b.trial), ui.committed) {
        (true, Some(_)) => "versão nova confirmada",
        (true, None) => "testando a versão nova (confirma sozinho quando estiver estável)",
        _ => if ui.boot.as_ref().is_some_and(|b| b.slot.is_some()) { "instalado" } else { "sem instalação (disco de desenvolvimento)" },
    };
    cv.text(fonts, Weight::Regular, 9.5 * u, &alloc::format!("{}{} · {}", slot, ui.version, state), c.x, top + 60.0 * u, Align::Left, DIM);
    if let Some(q) = ui.quarantined() {
        let q = fonts.fit(Weight::Regular, 9.5 * u, &q, c.w);
        cv.text(fonts, Weight::Regular, 9.5 * u, &q, c.x, top + 76.0 * u, Align::Left, ORANGE);
    }
    let y = update_status_y(top, u);
    let say = |cv: &mut Canvas, fonts: &mut Fonts, s: &str, col: Color| {
        for (i, l) in fonts.wrap(Weight::Regular, 10.0 * u, s, c.w).into_iter().take(3).enumerate() { cv.text(fonts, Weight::Regular, 10.0 * u, &l, c.x, y + i as f32 * 14.0 * u, Align::Left, col); }
    };
    match &ui.upd {
        UpdScreen::Idle => {
            let auto = if ui.auto { "Procura sozinho e baixa em segundo plano; só instala quando você mandar." } else { "Procura uma versão nova no servidor e grava no slot que não está em uso." };
            say(cv, fonts, &alloc::format!("{auto} Seus arquivos e configurações ficam como estão."), DIM);
            button(cv, fonts, Rect::new(c.x, y + 52.0 * u, c.w, 30.0 * u), u, "Procurar atualizações", ACCENT, WHITE);
        }
        UpdScreen::Ready { build, version } => {
            say(cv, fonts, &alloc::format!("FerOS {build} ({version}) já foi baixado e conferido. Instalar reinicia o aparelho; se a versão nova não subir direito, ele volta sozinho para esta."), GREEN);
            button(cv, fonts, Rect::new(c.x, y + 52.0 * u, c.w, 30.0 * u), u, "Instalar agora e reiniciar", ACCENT, WHITE);
            button(cv, fonts, Rect::new(c.x, y + 92.0 * u, c.w, 30.0 * u), u, "Procurar de novo", BTN, TEXT);
        }
        UpdScreen::Checking => { say(cv, fonts, "Procurando…", DIM); button(cv, fonts, Rect::new(c.x, y + 52.0 * u, c.w, 30.0 * u), u, "Procurando…", BTN, DIM); }
        UpdScreen::UpToDate => { say(cv, fonts, "Você já tem a versão mais nova.", GREEN); button(cv, fonts, Rect::new(c.x, y + 52.0 * u, c.w, 30.0 * u), u, "Procurar de novo", BTN, TEXT); }
        UpdScreen::Found { build, version, download } => {
            say(cv, fonts, &alloc::format!("Versão {build} ({version}) disponível: {} para baixar.", fer_install::human_size(*download)), GREEN);
            button(cv, fonts, Rect::new(c.x, y + 52.0 * u, c.w, 30.0 * u), u, "Atualizar agora", ACCENT, WHITE);
            button(cv, fonts, Rect::new(c.x, y + 92.0 * u, c.w, 30.0 * u), u, "Procurar de novo", BTN, TEXT);
        }
        UpdScreen::Running | UpdScreen::Finished { .. } => {
            let fin = if let UpdScreen::Finished { ok, msg } = &ui.upd { Some((*ok, msg.clone())) } else { None };
            let bg = matches!(&ui.job, Some(Job::Update { mode: UpdMode::Stage, .. }));
            if fin.is_none() { cv.text(fonts, Weight::Regular, 10.0 * u, if bg { "Baixando em segundo plano. Nada muda até você mandar instalar." } else { "Pode continuar usando o aparelho; não desligue até terminar." }, c.x, y, Align::Left, if bg { DIM } else { ORANGE }); }
            let ok = fin.as_ref().is_some_and(|f| f.0);
            let names = if let Some(Job::Update { upd, .. }) = &ui.job { upd.steps() } else { &update::STEPS };
            draw_steps(cv, fonts, u, c, y, names, ui.step, ok, if ok { 1.0 } else { ui.fraction }, t);
            if let Some((ok, msg)) = fin {
                let ly = steps_bottom(y, u, 5) + 20.0 * u;
                for (i, l) in fonts.wrap(Weight::Regular, 10.0 * u, &msg, c.w).into_iter().take(2).enumerate() { cv.text(fonts, Weight::Regular, 10.0 * u, &l, c.x, ly + i as f32 * 14.0 * u - 6.0 * u, Align::Left, if ok { GREEN } else { RED }); }
                let by = steps_bottom(y, u, 5) + UPD_BUTTON_GAP * u;
                if ok { button(cv, fonts, Rect::new(c.x, by, c.w, 30.0 * u), u, "Reiniciar agora", ACCENT, WHITE); }
                else { button(cv, fonts, Rect::new(c.x, by, c.w, 30.0 * u), u, "Procurar de novo", BTN, TEXT); }
            }
        }
    }
    if let Some(e) = &ui.error {
        if !matches!(ui.upd, UpdScreen::Running | UpdScreen::Finished { .. }) {
            let e = fonts.fit(Weight::Regular, 9.5 * u, e, c.w);
            cv.text(fonts, Weight::Regular, 9.5 * u, &e, c.x, y + 128.0 * u, Align::Left, RED);
        }
    }
    if !matches!(ui.upd, UpdScreen::Running | UpdScreen::Finished { .. }) {
        let srv = fonts.fit(Weight::Regular, 9.0 * u, &alloc::format!("Servidor: {}", ui.server), c.w);
        cv.text(fonts, Weight::Regular, 9.0 * u, &srv, c.x, y + 32.0 * u, Align::Left, rgb(0x6c, 0x6c, 0x78));
    }
}

// ───────────────────────────── lógica ─────────────────────────────

impl Shell {
    pub fn installer_configure(&mut self, build: &str, version: &str, server: &str, pubkey: [u8; 32]) {
        let i = &mut self.installer;
        i.build = build.into();
        i.version = version.into();
        // C18: varios servidores separados por espaco, virgula ou ponto e virgula (o `make atualizacao` grava todos os
        // enderecos do computador); o primeiro que responder vira o servidor em uso
        i.servers = server.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|s| !s.is_empty())
            .map(|s| if s.ends_with('/') { String::from(s) } else { alloc::format!("{s}/") }).collect();
        i.srv_idx = 0;
        i.server = i.servers.first().cloned().unwrap_or_default();
        i.pubkey = pubkey;
    }

    /// C18: procura/baixa automática (`automatico=` e `intervalo_min=` de /data/atualizacao.cfg).
    pub fn installer_set_auto(&mut self, on: bool, every_min: u64) {
        self.installer.auto = on;
        self.installer.auto_every_ms = every_min.clamp(5, 7 * 24 * 60) * 60_000;
    }

    /// Abre o app já na aba Atualizar (cartão de Configurações → Sobre o Fer).
    pub(super) fn installer_open_update(&mut self) {
        self.installer.tab = Tab::Update;
        self.open_app(AppId::Installer);
    }

    /// O laço principal só chama `installer_tick` quando isto é verdade (ou com o app na frente).
    pub fn installer_busy(&self) -> bool {
        self.installer.busy() || self.installer.scanning || !self.installer.reqs.is_empty() || self.installer_commit_due()
            || self.installer.upd == UpdScreen::Checking || self.installer_auto_due()
    }
    #[cfg(test)]
    pub(crate) fn installer_drain_for_test(&mut self) { self.installer.reqs.clear(); }
    /// C26: atualização trabalhando agora (baixando, conferindo, instalando, procurando): segura o sono profundo. A hora
    /// da procura automática não conta (ela espera o aparelho acordar).
    pub fn installer_working(&self) -> bool {
        self.installer.busy() || self.installer.scanning || !self.installer.reqs.is_empty() || self.installer_commit_due() || self.installer.upd == UpdScreen::Checking
    }
    /// C18: hora da procura automática (com o app fechado também: é o que faz a atualização chegar sozinha).
    fn installer_auto_due(&self) -> bool {
        let i = &self.installer;
        i.auto && !i.live() && i.installed.is_some() && i.committed.is_some() && i.job.is_none()
            && matches!(i.upd, UpdScreen::Idle | UpdScreen::UpToDate) && self.net_info().state == 2 && !i.servers.is_empty()
            && self.now_ms() >= i.next_auto_ms
    }
    fn installer_commit_due(&self) -> bool {
        let i = &self.installer;
        i.committed.is_none() && i.boot.as_ref().is_some_and(|b| !b.live && b.slot.is_some()) && i.installed.is_some()
            && self.now_ms().saturating_sub(i.started_ms) >= COMMIT_AFTER_MS
    }
    fn now_ms(&self) -> u64 { (self.time * 1000.0) as u64 }

    /// Linhas para o log serial (o laço principal imprime com o prefixo `[instalador]`).
    pub fn take_installer_log(&mut self) -> Vec<String> { core::mem::take(&mut self.installer.log) }

    pub fn take_installer_net_request(&mut self) -> Option<NetRequest> {
        if self.installer.net.out.is_empty() { None } else { Some(self.installer.net.out.remove(0)) }
    }
    pub(super) fn installer_owns(&self, id: u32) -> bool { self.installer.net.waiting.as_ref().is_some_and(|(w, _)| *w == id) }
    pub(super) fn installer_net_done(&mut self, d: &netcore::proto::Done, body: Option<&[u8]>) {
        let Some((_, url)) = self.installer.net.waiting.take() else { return };
        // C22.8: o erro diz também quanto chegou (para o log de /downloads/atualizacao.txt)
        // um bloco tem tamanho exato: resposta cortada (/cache cheio, teto do net-svc) também é erro, e o bloco vem de novo
        let r = if d.error == netcore::proto::E_TRUNCATED { Err(alloc::format!("resposta cortada em {} KiB (a conexão caiu antes do fim, ou faltou espaço em /cache)", d.size / 1024)) }
            else if d.error != 0 { Err(alloc::format!("{} (erro {} da rede, {} KiB recebidos)", net_err(d.error), d.error, d.size / 1024)) }
            else if d.status != 200 { Err(alloc::format!("o servidor respondeu {}", d.status)) }
            else { body.map(|b| b.to_vec()).ok_or_else(|| "resposta vazia".into()) };
        self.installer.net.ready = Some((url, r));
        self.dirty = true;
    }

    /// Uma volta do laço: atende os pedidos da tela e anda com a instalação/atualização (no máximo `BUDGET` de E/S).
    pub fn installer_tick(&mut self, host: &mut dyn InstallerHost) {
        let now = self.now_ms();
        if self.installer.boot.is_none() {
            let b = host.boot();
            self.installer.tab = if b.live { Tab::Install } else { Tab::Update };
            self.installer.boot = Some(b);
            self.installer.started_ms = now;
        }
        // C21: a varredura dos discos roda numa thread; quando volta, a tela se atualiza (e varre de novo se pediram)
        if self.installer.scanning {
            if let Some(task) = host.poll_scan() {
                self.installer.scanning = false;
                self.installer_scan_done(host, task);
                if core::mem::take(&mut self.installer.rescan) { self.installer.reqs.push(Req::Refresh); }
            }
        }
        let reqs = core::mem::take(&mut self.installer.reqs);
        for r in reqs { self.installer_request(host, r); }
        if self.installer_commit_due() { self.installer_commit(host); }
        if let InstallScreen::Confirm { armed_until: Some(until), disk } = self.installer.screen.clone() {
            if now >= until { self.installer.screen = InstallScreen::Confirm { disk, armed_until: None }; self.dirty = true; }
        }
        // C18: procura automática (sistema instalado, boot confirmado, rede no ar, nada acontecendo)
        let net_up = self.net_info().state == 2;
        let due = self.installer_auto_due();
        {
            let i = &mut self.installer;
            let _ = net_up;
            if due {
                i.next_auto_ms = now + i.auto_every_ms;
                i.background = true;
                i.srv_idx = 0;
                i.net.ready = None;
                i.upd = UpdScreen::Checking;
                i.log.push(alloc::format!("procura automatica em {}", i.servers.join(" ")));
            }
        }
        // checagem da atualização (manifesto pela rede); um servidor que não responde passa para o próximo da lista
        if self.installer.upd == UpdScreen::Checking && !self.installer.live() {
            let i = &mut self.installer;
            let base = i.servers.get(i.srv_idx).cloned().unwrap_or_else(|| i.server.clone());
            let url = alloc::format!("{}manifest.txt", base);
            match i.net.get(&url) {
                Poll::Pending => {}
                Poll::Ready(Err(e)) => {
                    i.log.push(alloc::format!("servidor {base}: erro {e}"));
                    if i.srv_idx + 1 < i.servers.len() { i.srv_idx += 1; }
                    else {
                        if i.background { i.next_auto_ms = now + AUTO_RETRY_MS; }
                        else { i.error = Some(alloc::format!("Não deu para falar com o servidor: {e}")); }
                        i.background = false;
                        i.upd = if let Some((b, v)) = i.staged.clone() { UpdScreen::Ready { build: b, version: v } } else { UpdScreen::Idle };
                    }
                    self.dirty = true;
                }
                Poll::Ready(Ok(body)) => { i.server = base; self.installer_got_manifest(&body); self.dirty = true; }
            }
        }
        self.installer_work(host);
    }

    fn installer_got_manifest(&mut self, body: &[u8]) {
        let i = &mut self.installer;
        let Ok(text) = core::str::from_utf8(body) else { i.error = Some("manifesto não é texto".into()); i.upd = UpdScreen::Idle; return };
        let m = match Manifest::parse(text).and_then(|m| m.verify(&i.pubkey).map(|_| m)) {
            Ok(m) => m,
            Err(e) => { i.log.push(alloc::format!("servidor: manifesto recusado: {e}")); i.error = Some(alloc::format!("Atualização recusada: {e}")); i.upd = UpdScreen::Idle; return; }
        };
        let cur = i.installed.as_ref().and_then(|(_, inst)| inst.manifest.as_ref().map(|m| m.build.clone())).unwrap_or_else(|| i.build.clone());
        let background = core::mem::take(&mut i.background);
        let ready = i.staged.clone().map(|(b, v)| UpdScreen::Ready { build: b, version: v });
        if !m.is_newer_than(&cur) { i.log.push(alloc::format!("servidor: build {} (em uso {cur}): nada novo", m.build)); i.upd = ready.unwrap_or(UpdScreen::UpToDate); return; }
        let download = i.installed.as_ref().and_then(|(_, inst)| Updater::new(text, &i.pubkey, inst, false, false).ok()).map(|u| u.download_bytes()).unwrap_or(m.total_bytes());
        i.log.push(alloc::format!("servidor: versao nova {} ({} bytes a baixar)", m.build, download));
        i.found_text = Some(text.into());
        if background {
            // C18: automático: já baixada (e conferida)? só mostra. Já falhou ao subir (quarentena)? não baixa de novo
            // sozinho (ia falhar outra vez). Senão baixa em segundo plano sem armar o boot de teste.
            if i.staged.as_ref().is_some_and(|(b, _)| *b == m.build) { i.upd = ready.unwrap_or(UpdScreen::Idle); return; }
            let failed = i.installed.as_ref().is_some_and(|(_, inst)| inst.env.slot_var("fer_bad") == Some(fer_install::grub::other(inst.slot))
                && inst.other.as_ref().is_some_and(|o| o.build == m.build));
            if failed { i.log.push(alloc::format!("servidor: {} ja falhou ao iniciar aqui; nao baixa sozinho", m.build)); i.upd = UpdScreen::Found { build: m.build.clone(), version: m.version.clone(), download }; return; }
            i.upd = UpdScreen::Found { build: m.build.clone(), version: m.version.clone(), download };
            i.reqs.push(Req::Update);
            i.background = true; // o pedido abaixo vira download em segundo plano
            return;
        }
        i.upd = UpdScreen::Found { build: m.build.clone(), version: m.version.clone(), download };
    }

    fn installer_request(&mut self, host: &mut dyn InstallerHost, r: Req) {
        self.dirty = true;
        match r {
            Req::Refresh => {
                // C21: já varrendo numa thread: varre de novo quando ela voltar
                if self.installer.scanning { self.installer.rescan = true; return; }
                let task = ScanTask::new(host.probes());
                match host.start_scan(task) {
                    Ok(()) => self.installer.scanning = true,
                    Err(task) => self.installer_scan_done(host, task),
                }
            }
            Req::Install(idx) => {
                let i = &mut self.installer;
                let (Some(d), Some(m)) = (i.disks.get(idx).cloned(), i.media.as_ref()) else { return };
                let text = m.full_text();
                let test = d.verdict == Verdict::TestOnly;
                let sectors = if test { 4 * 1024 * 1024 } else { d.probe.sectors };
                let entropy = entropy(self.time, d.probe.sectors);
                match Installer::new(&text, &i.pubkey, sectors, entropy) {
                    Ok(inst) => {
                        let disk = if test { JobDisk::Test(Box::new(fer_install::testkit::SparseDisk::new(sectors))) } else { JobDisk::Real(d.probe.id) };
                        i.job = Some(Job::Install { inst, disk });
                        i.screen = InstallScreen::Running;
                        i.step = 0;
                        i.fraction = 0.0;
                        i.log.push(alloc::format!("instalando em {} ({}){}", d.probe.name, d.probe.model, if test { " — teste" } else { "" }));
                        i.log.push(alloc::format!("passo 1: {}", fer_install::install::STEPS[0]));
                    }
                    Err(e) => i.screen = InstallScreen::Finished { ok: false, msg: alloc::format!("Não foi possível instalar: {e}"), test },
                }
            }
            Req::Check => {
                let i = &mut self.installer;
                i.error = None;
                if i.live() { i.reqs.push(Req::Refresh); return; }
                if i.installed.is_none() { i.error = Some("Este sistema não está instalado num disco (rodando da mídia ou do disco de desenvolvimento).".into()); return; }
                i.net.ready = None;
                i.upd = UpdScreen::Checking;
            }
            Req::Update => {
                let i = &mut self.installer;
                let bg = core::mem::take(&mut i.background);
                let (Some(text), Some((disk, inst))) = (i.found_text.clone(), i.installed.clone()) else { return };
                match Updater::new(&text, &i.pubkey, &inst, false, false) {
                    Ok(upd) => {
                        let (upd, mode) = if bg { (upd.staged(), UpdMode::Stage) } else { (upd, UpdMode::Now) };
                        i.log.push(alloc::format!("{} {} no slot {}; passo 1: {}", if bg { "baixando em segundo plano" } else { "atualizando para" }, upd.manifest.build, upd.target, upd.steps()[0]));
                        i.job = Some(Job::Update { upd, disk, mode }); i.upd = UpdScreen::Running; i.step = 0; i.fraction = 0.0;
                    }
                    Err(e) => { if bg { i.log.push(alloc::format!("download automatico recusado: {e}")); i.upd = UpdScreen::Idle; } else { i.error = Some(alloc::format!("{e}")); } }
                }
            }
            Req::InstallStaged => {
                let i = &mut self.installer;
                let Some((disk, inst)) = i.installed.clone() else { return };
                match Updater::install_staged(&i.pubkey, &inst) {
                    Ok(upd) => {
                        i.log.push(alloc::format!("instalando a versao baixada {} (slot {}): conferindo de novo", upd.manifest.build, upd.target));
                        i.job = Some(Job::Update { upd, disk, mode: UpdMode::InstallStaged }); i.upd = UpdScreen::Running; i.step = 2; i.fraction = 0.0; i.error = None;
                    }
                    Err(e) => { i.staged = None; i.upd = UpdScreen::Idle; i.error = Some(alloc::format!("{e}")); i.log.push(alloc::format!("versao baixada recusada: {e}")); }
                }
            }
            Req::MediaUpdate(disk) => {
                let i = &mut self.installer;
                let Some(m) = i.media.as_ref() else { return };
                let text = m.full_text();
                let Some((_, _, inst)) = i.found.iter().find(|(d, _, _)| *d == disk) else { return };
                match Updater::new(&text, &i.pubkey, inst, true, true) {
                    Ok(upd) => { i.job = Some(Job::Update { upd, disk, mode: UpdMode::Now }); i.upd = UpdScreen::Running; i.step = 0; i.fraction = 0.0; i.error = None; }
                    Err(e) => i.error = Some(alloc::format!("{e}")),
                }
            }
        }
    }

    fn installer_commit(&mut self, host: &mut dyn InstallerHost) {
        let i = &mut self.installer;
        let (Some((disk, _)), Some(slot)) = (i.installed.clone(), i.boot.as_ref().and_then(|b| b.slot)) else { i.committed = Some(false); return };
        let mut res = None;
        host.with_disk(disk, &mut |b, _| { res = Some(update::commit_boot(b, slot)); });
        let trial = i.boot.as_ref().is_some_and(|b| b.trial);
        match res {
            Some(Ok(changed)) => {
                if changed { host.flush(disk); }
                i.committed = Some(changed);
                i.log.push(alloc::format!("boot no slot {slot} confirmado{}", if changed { " (grubenv gravado)" } else { "" }));
                if let Some((_, inst)) = i.installed.as_mut() { inst.env.commit(slot); inst.slot = slot; }
                if trial { let b = i.build.clone(); self.push_notice("FerOS atualizado", &alloc::format!("A versão {b} subiu bem e foi confirmada.")); }
            }
            Some(Err(e)) => { i.committed = Some(false); i.log.push(alloc::format!("não deu para confirmar o boot: {e}")); }
            None => i.committed = Some(false),
        }
        self.dirty = true;
    }

    /// C21: a varredura voltou (da thread ou daqui): completa o que a thread não abriu e atualiza a tela.
    fn installer_scan_done(&mut self, host: &mut dyn InstallerHost, mut task: ScanTask) {
        self.dirty = true;
        task.run(&mut |id, f| host.with_disk(id, &mut |b, _| f(b)));
        let views: Vec<DiskView> = task.items.iter().map(|it| it.view.clone().unwrap_or_else(|| disks::describe(it.probe.clone(), None))).collect();
        {
                let i = &mut self.installer;
                i.disks = views;
                if i.media.is_none() {
                    match host.media_manifest() {
                        Some(t) => match Manifest::parse(&t).and_then(|m| m.verify(&i.pubkey).map(|_| m)) {
                            Ok(m) => { i.media = Some(m); i.media_note.clear(); }
                            Err(e) => i.media_note = alloc::format!("Mídia: {e}"),
                        },
                        None => i.media_note = "Este boot não veio de uma mídia de instalação".into(),
                    }
                }
                // instalado: o disco da raiz e o que está nele; live: FerOS encontrados para atualizar
                let live = i.live();
                // C19: a raiz pode estar no ATA (QEMU), no NVMe ou no eMMC (Surface Go): qualquer disco do driver do kernel
                let root = i.disks.iter().find(|d| d.probe.in_use && matches!(d.probe.kind, DiskKind::Ata | DiskKind::Nvme | DiskKind::Emmc | DiskKind::Sd)).map(|d| d.probe.id);
                let mut found = Vec::new();
                let targets: Vec<(u32, String)> = i.disks.iter().filter(|d| d.feros_build.is_some() || (Some(d.probe.id) == root)).map(|d| (d.probe.id, d.probe.name.clone())).collect();
                let mut installed = None;
                for (id, name) in targets {
                    let got = task.installed(id);
                    if let Some(inst) = got {
                        if !live && Some(id) == root { installed = Some((id, inst.clone())); }
                        if live { found.push((id, name, inst)); }
                    }
                }
                let summary: Vec<String> = self.installer.disks.iter().map(|d| alloc::format!("{}={:?}{}", d.probe.name, d.verdict, d.feros_build.as_ref().map(|b| alloc::format!("(FerOS {b})")).unwrap_or_default())).collect();
                self.installer.log.push(alloc::format!("discos: {}; midia {}", summary.join(" "), self.installer.media.as_ref().map(|m| m.build.as_str()).unwrap_or("ausente")));
                if let Some((_, inst)) = &installed { self.installer.log.push(alloc::format!("instalado: slot {} build {} grubenv fer_try={} fer_trying={} fer_bad={}", inst.slot, inst.manifest.as_ref().map(|m| m.build.as_str()).unwrap_or("?"), inst.env.get("fer_try"), inst.env.get("fer_trying"), inst.env.get("fer_bad"))); }
                // C18: sistema instalado num pendrive (o Surface Go sobe dele; a raiz do kernel fica na memoria): o disco
                // que tem o FerOS deste build no slot em que o GRUB subiu
                if installed.is_none() && !live {
                    let slot = self.installer.boot.as_ref().and_then(|b| b.slot);
                    let build = self.installer.build.clone();
                    let cands: Vec<u32> = self.installer.disks.iter().filter(|d| d.feros_build.is_some()).map(|d| d.probe.id).collect();
                    for id in cands {
                        let got = task.installed(id);
                        if let Some(inst) = got {
                            let mine = inst.manifest.as_ref().is_some_and(|m| m.build == build) || slot.is_some_and(|s| inst.env.slot_var("fer_trying") == Some(s) || inst.slot == s);
                            if mine { self.installer.log.push(alloc::format!("instalado no disco {id} (fora do ATA)")); installed = Some((id, inst)); break; }
                        }
                    }
                }
                // C18: versão já baixada (em segundo plano, num boot anterior?) esperando a pessoa mandar instalar
                let i = &mut self.installer;
                i.staged = installed.as_ref().and_then(|(_, inst)| {
                    let o = inst.other.as_ref()?;
                    let cur = inst.manifest.as_ref().map(|m| m.build.clone()).unwrap_or_default();
                    let ok = o.verify(&i.pubkey).is_ok() && o.is_newer_than(&cur) && inst.env.slot_var("fer_bad") != Some(fer_install::grub::other(inst.slot))
                        && inst.env.get("fer_try").is_empty() && inst.env.get("fer_trying").is_empty();
                    ok.then(|| (o.build.clone(), o.version.clone()))
                });
                if let Some((b, v)) = i.staged.clone() {
                    if matches!(i.upd, UpdScreen::Idle | UpdScreen::UpToDate) { i.upd = UpdScreen::Ready { build: b.clone(), version: v }; }
                    i.log.push(alloc::format!("versao {b} ja baixada no slot livre: espera a pessoa mandar instalar"));
                }
                self.installer.installed = installed;
                self.installer.found = found;
        }
    }

    fn installer_work(&mut self, host: &mut dyn InstallerHost) {
        // C21: não grava enquanto a thread de varredura lê os discos
        if self.installer.scanning { return; }
        let Some(mut job) = self.installer.job.take() else { return };
        let mut result: Option<Result<Progress, fer_install::install::InstallError>> = None;
        // C21: instalação num disco do kernel vai para a thread de trabalho do host (BeOS: o trabalho pesado nunca no
        // laço da interface); sem thread (USB, testes) continua fatiada aqui
        if let Job::Install { disk: JobDisk::Real(id), .. } = &job {
            let id = *id;
            let Job::Install { inst, .. } = job else { unreachable!() };
            match host.start_background(id, inst) {
                Ok(()) => {
                    self.installer.log.push("instalacao em segundo plano: thread propria (a interface nao espera o disco)".into());
                    self.installer.job = Some(Job::Background { id });
                    self.dirty = true;
                    return;
                }
                Err(inst) => job = Job::Install { inst, disk: JobDisk::Real(id) },
            }
        }
        if let Job::Background { id } = job {
            let Some(p) = host.poll_background() else { self.installer.job = Some(job); return };
            let i = &mut self.installer;
            // a thread pode ter passado por vários passos entre duas voltas do laço: registra todos
            for s in (i.step + 1)..=p.step.min(fer_install::install::STEPS.len() - 1) { i.log.push(alloc::format!("passo {}: {}", s + 1, fer_install::install::STEPS[s])); }
            i.step = p.step;
            i.fraction = p.fraction;
            self.dirty = true;
            match p.done {
                None => { self.installer.job = Some(job); return; }
                Some((r, inst)) => {
                    // volta ao caminho comum de "terminou" (mensagens, tela final, log)
                    job = Job::Install { inst, disk: JobDisk::Real(id) };
                    result = Some(r.map(|_| Progress::Done));
                    return self.installer_finish(job, result);
                }
            }
        }
        let base = self.installer.server.clone();
        match &mut job {
            Job::Install { inst, disk: JobDisk::Real(id) } => {
                let id = *id;
                let clock = host.clock();
                // C21: fatias pequenas até `SLICE_MS` (antes: 256 KiB de uma vez, 0,5 a 1,6 s de tela parada no QEMU)
                let ok = host.with_disk(id, &mut |b, m| {
                    let t0 = clock();
                    let mut spent = 0usize;
                    loop {
                        let r = inst.work(b, m, PIECE);
                        spent += PIECE;
                        let again = matches!(r, Ok(Progress::Working)) && clock().saturating_sub(t0) < SLICE_MS && (t0 != 0 || spent < BUDGET);
                        result = Some(r);
                        if !again { break; }
                    }
                });
                if !ok { result = Some(Err(fer_install::install::InstallError::Disk("o disco sumiu".into()))); }
                if matches!(result, Some(Ok(Progress::Done))) { host.flush(id); }
            }
            Job::Install { inst, disk: JobDisk::Test(d) } => {
                host.with_media(&mut |m| { result = Some(inst.work(&mut **d, m, BUDGET * 4)); });
            }
            Job::Background { .. } => {}
            Job::Update { upd, disk, mode } => {
                let id = *disk;
                let from_media = upd.from_media;
                // C18: em segundo plano, pouca E/S por volta e só com a pessoa parada (o disco e o laço são da interface)
                let bg = *mode == UpdMode::Stage;
                if bg && self.time - self.input_t < BG_QUIET_S { self.installer.job = Some(job); return; }
                // C22.9: em segundo plano, no máximo ~1/3 do tempo: depois de uma volta de trabalho de T ms, espera 2T
                let clock = host.clock();
                let t_start = clock();
                if bg && t_start != 0 && t_start < self.installer.bg_next_ms { self.installer.job = Some(job); return; }
                let budget = if bg { BG_BUDGET } else { BUDGET };
                let now = self.now_ms();
                let net = &mut self.installer.net;
                if from_media {
                    host.with_disk(id, &mut |b, m| {
                        let t0 = clock();
                        let mut spent = 0usize;
                        loop {
                            let r = upd.work(b, &mut update::MediaFetch(m), PIECE.min(budget));
                            spent += PIECE;
                            let again = matches!(r, Ok(Progress::Working)) && clock().saturating_sub(t0) < SLICE_MS && (t0 != 0 || spent < budget);
                            result = Some(r);
                            if !again { break; }
                        }
                    });
                } else {
                    net.now = now;
                    host.with_disk(id, &mut |b, _| { result = Some(upd.work(b, &mut NetFetch { net, base: &base }, budget)); });
                    let l = core::mem::take(&mut net.log);
                    self.installer.log.extend(l);
                }
                if matches!(result, Some(Ok(Progress::Done))) { host.flush(id); }
                if bg && t_start != 0 { let t_end = clock(); self.installer.bg_next_ms = t_end + 2 * t_end.saturating_sub(t_start); }
            }
        }
        self.installer_finish(job, result);
    }

    fn installer_finish(&mut self, job: Job, result: Option<Result<Progress, fer_install::install::InstallError>>) {
        let visible = self.foreground() == Some(AppId::Installer);
        let now_t = self.time;
        let i = &mut self.installer;
        let before = i.step;
        let frac_before = i.fraction;
        match &job {
            Job::Install { inst, .. } => { i.step = inst.step(); i.fraction = inst.fraction(); if i.step != before { i.log.push(alloc::format!("passo {}: {}", i.step + 1, fer_install::install::STEPS[i.step])); } }
            Job::Update { upd, .. } => { i.step = upd.step(); i.fraction = upd.fraction(); if i.step != before { i.log.push(alloc::format!("passo {}: {}", i.step + 1, upd.steps()[i.step])); } }
            Job::Background { .. } => {}
        }
        // C22.9: antes pedia um quadro INTEIRO a cada volta enquanto houvesse trabalho (até baixando em segundo plano,
        // com o Instalador fechado). Agora só quando ele está na tela e a barra andou o bastante para se ver, ou mudou de
        // passo, ou terminou.
        let spin = now_t - i.spin_t >= 0.05;
        let moved = i.step != before || (i.fraction - frac_before).abs() >= 0.004 || spin || !matches!(result, Some(Ok(Progress::Working)) | None);
        if visible && moved { i.spin_t = now_t; }
        if visible && moved { self.dirty = true; } else if !visible && !matches!(result, Some(Ok(Progress::Working)) | None) { self.dirty = true; }
        match result {
            Some(Ok(Progress::Working)) | None => { self.installer.job = Some(job); }
            Some(Ok(Progress::Done)) => match job {
                Job::Install { inst, disk } => {
                    let test = matches!(disk, JobDisk::Test(_));
                    for l in &inst.log { self.installer.log.push(l.clone()); }
                    let msg = if test { "Instalação de teste concluída. Nada foi gravado no disco.".into() } else { alloc::format!("Instalação concluída: FerOS {} no slot A. Reinicie sem a mídia.", inst.manifest.build) };
                    self.installer.log.push(alloc::format!("FIM instalacao ok: {msg}"));
                    self.installer.screen = InstallScreen::Finished { ok: true, msg, test };
                    self.installer.reqs.push(Req::Refresh);
                }
                Job::Update { upd, mode: UpdMode::Stage, .. } => {
                    for l in &upd.log { self.installer.log.push(l.clone()); }
                    let (b, v) = (upd.manifest.build.clone(), upd.manifest.version.clone());
                    self.installer.log.push(alloc::format!("FIM download ok: FerOS {b} pronto no slot {} (baixados {} bytes); espera a pessoa mandar instalar", upd.target, upd.fetched_bytes));
                    self.installer.staged = Some((b.clone(), v.clone()));
                    self.installer.upd = UpdScreen::Ready { build: b.clone(), version: v };
                    self.installer.reqs.push(Req::Refresh);
                    self.push_notice("Atualização pronta para instalar", &alloc::format!("O FerOS {b} foi baixado e conferido. Instale quando quiser em Configurações → Sobre o Fer → Atualização do sistema."));
                }
                Job::Update { upd, mode: UpdMode::InstallStaged, .. } => {
                    for l in &upd.log { self.installer.log.push(l.clone()); }
                    let msg = alloc::format!("FerOS {} conferido de novo e armado no slot {}. Reiniciando…", upd.manifest.build, upd.target);
                    self.installer.log.push(alloc::format!("FIM instalar baixada ok: {msg}"));
                    self.installer.staged = None;
                    self.installer.upd = UpdScreen::Finished { ok: true, msg };
                    self.qs.action = Some(PowerAction::Reboot);
                }
                Job::Update { upd, .. } => {
                    for l in &upd.log { self.installer.log.push(l.clone()); }
                    let msg = alloc::format!("FerOS {} gravado no slot {}. Reinicie para usar; se a versão nova não subir direito, o FerOS volta sozinho para esta.", upd.manifest.build, upd.target);
                    self.installer.log.push(alloc::format!("FIM atualizacao ok: {msg} (baixados {} bytes)", upd.fetched_bytes));
                    self.installer.staged = None;
                    self.installer.upd = UpdScreen::Finished { ok: true, msg };
                    self.installer.reqs.push(Req::Refresh);
                }
                Job::Background { .. } => {}
            },
            Some(Err(e)) => match job {
                Job::Install { disk, .. } => { let test = matches!(disk, JobDisk::Test(_)); self.installer.log.push(alloc::format!("FIM instalacao erro: {e}")); self.installer.screen = InstallScreen::Finished { ok: false, msg: alloc::format!("Falhou: {e}"), test }; }
                Job::Update { mode: UpdMode::Stage, .. } => {
                    // automático: só o log; tenta de novo mais tarde (a versão em uso não foi tocada)
                    self.installer.log.push(alloc::format!("FIM download erro: {e}"));
                    self.installer.next_auto_ms = self.now_ms() + AUTO_RETRY_MS;
                    self.installer.upd = UpdScreen::Idle;
                }
                Job::Update { mode: UpdMode::InstallStaged, .. } => {
                    self.installer.log.push(alloc::format!("FIM instalar baixada erro: {e}"));
                    self.installer.staged = None;
                    self.installer.upd = UpdScreen::Finished { ok: false, msg: alloc::format!("A versão baixada não passou na conferência ({e}). Nada foi alterado; procure de novo.") };
                }
                Job::Update { .. } => { self.installer.log.push(alloc::format!("FIM atualizacao erro: {e}")); self.installer.upd = UpdScreen::Finished { ok: false, msg: alloc::format!("Falhou: {e}. A versão em uso não foi alterada.") }; }
                Job::Background { .. } => {}
            },
        }
    }

    pub(super) fn installer_tap(&mut self, x: f32, y: f32) {
        let body = super::win::body_rect(self.w as f32, self.h as f32, self.u);
        let hs = hits(&mut self.fonts, body, self.u, &self.installer);
        let hit = hs.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h).unwrap_or(Hit::None);
        if hit == Hit::None {
            // a lista de pacotes .fer (aba Atualizar de um sistema instalado), como no Gerenciador da C3.160
            if self.installer.tab == Tab::Update && !self.installer.live() && matches!(self.installer.upd, UpdScreen::Idle | UpdScreen::UpToDate | UpdScreen::Checking) {
                let top = geo(body, self.u, &self.installer).top;
                let sub_y = update_status_y(top, self.u) + 150.0 * self.u;
                let index = ((y - (sub_y + 82.0 * self.u)) / (62.0 * self.u)).floor();
                if index >= 0.0 {
                    if let Some(app) = self.installed_apps.get(index as usize) {
                        self.app_launch_request = Some(app.path.clone());
                        self.say(alloc::format!("Abrindo {}…", app.name));
                    }
                }
            }
            return;
        }
        self.installer_activate(hit);
    }

    /// Teclado: setas/Tab passam pelos botões e cartões da tela, Enter/Espaço aciona, Esquerda/Direita trocam de aba.
    pub(super) fn installer_key(&mut self, k: Key) -> bool {
        let body = super::win::body_rect(self.w as f32, self.h as f32, self.u);
        let hs = hits(&mut self.fonts, body, self.u, &self.installer);
        if hs.is_empty() { return false; }
        let sig = screen_sig(&self.installer);
        let first = hs.iter().position(|(_, h)| !matches!(h, Hit::Tab(_))).unwrap_or(0);
        let cur = match self.installer.focus { Some((s, i)) if s == sig && i < hs.len() => Some(i), _ => None };
        let n = hs.len();
        let next = match k {
            Key::Down | Key::Tab => Some(cur.map_or(first, |i| (i + 1) % n)),
            Key::Up => Some(cur.map_or(first, |i| (i + n - 1) % n)),
            Key::Left | Key::Right if self.installer.tabs().len() == 2 => {
                let t = if k == Key::Left { Tab::Install } else { Tab::Update };
                self.installer_activate(Hit::Tab(t));
                return true;
            }
            Key::Enter | Key::Char(' ') => {
                let i = cur.unwrap_or(first);
                let h = hs[i].1;
                self.installer.focus = Some((sig, i));
                self.installer_activate(h);
                return true;
            }
            _ => None,
        };
        match next { Some(i) => { self.installer.focus = Some((sig, i)); self.dirty = true; true } None => false }
    }

    fn installer_activate(&mut self, hit: Hit) {
        self.sound(Sound::Click);
        self.dirty = true;
        let now = self.now_ms();
        let i = &mut self.installer;
        if i.busy() && !matches!(hit, Hit::Tab(_)) { return; }
        match hit {
            Hit::Tab(t) => { if i.tabs().contains(&t) { i.tab = t; } }
            Hit::Disk(n) => {
                if i.disks.get(n).is_some_and(|d| d.selectable()) {
                    if i.media.is_none() { let note = i.media_note.clone(); self.say(if note.is_empty() { "Sem mídia de instalação conferida".into() } else { note }); return; }
                    i.screen = InstallScreen::Confirm { disk: n, armed_until: None };
                } else if let Some(d) = i.disks.get(n) {
                    let w = d.warning();
                    self.say(w);
                }
            }
            Hit::Refresh => { i.reqs.push(Req::Refresh); }
            Hit::Confirm => {
                if let InstallScreen::Confirm { disk, armed_until } = i.screen.clone() {
                    let test = i.disks.get(disk).is_some_and(|d| d.verdict == Verdict::TestOnly);
                    match armed_until {
                        Some(until) if now < until => { i.reqs.push(Req::Install(disk)); }
                        _ if test => { i.reqs.push(Req::Install(disk)); }
                        _ => i.screen = InstallScreen::Confirm { disk, armed_until: Some(now + CONFIRM_MS) },
                    }
                }
            }
            Hit::Back => { i.screen = InstallScreen::Disks; i.upd = UpdScreen::Idle; i.reqs.push(Req::Refresh); }
            Hit::Close => { i.screen = InstallScreen::Disks; self.win_close_foreground(); }
            Hit::Reboot => { self.qs.action = Some(PowerAction::Reboot); }
            Hit::Check => { i.reqs.push(Req::Check); }
            Hit::Update => { i.background = false; i.reqs.push(Req::Update); }
            Hit::InstallStaged => { i.reqs.push(Req::InstallStaged); }
            Hit::MediaUpdate(n) => {
                if let Some((d, _, inst)) = i.found.get(n) {
                    let newer = i.media.as_ref().zip(inst.manifest.as_ref()).is_none_or(|(m, cur)| m.is_newer_than(&cur.build) || m.build == cur.build);
                    if newer { let d = *d; i.reqs.push(Req::MediaUpdate(d)); }
                }
            }
            Hit::None => {}
        }
    }
}

fn net_err(e: i16) -> String {
    use netcore::proto::*;
    match e {
        E_NO_NIC => "sem placa de rede (o Wi-Fi do Surface ainda não tem driver)".into(),
        E_NO_LINK => "sem conexão de rede".into(),
        E_DNS => "o nome do servidor não foi encontrado".into(),
        E_CONNECT => "o servidor não atendeu".into(),
        E_TIMEOUT => "o servidor demorou demais".into(),
        E_TLS_CERT => "certificado do servidor inválido".into(),
        E_TLS | E_TLS_UNAVAILABLE => "falha no HTTPS".into(),
        other => alloc::format!("erro de rede {other}"),
    }
}

/// Entropia para os GUIDs do GPT: o relógio da interface e o tamanho do disco bastam para não repetir entre discos
/// (os GUIDs só precisam ser únicos; não são segredo).
fn entropy(time: f32, sectors: u64) -> [u8; 52] {
    let mut out = [0u8; 52];
    let mut x = (time.to_bits() as u64) << 32 ^ sectors ^ 0x9E37_79B9_7F4A_7C15;
    for b in out.iter_mut() {
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        *b = x as u8;
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fer_install::install::MemMedia;
    use fer_install::testkit::SparseDisk;

    pub const SECRET: [u8; 32] = [11; 32];

    pub struct FakeHost {
        pub boot: BootInfo,
        pub disks: Vec<(Probe, SparseDisk)>,
        pub media: MemMedia,
        pub manifest: Option<String>,
        pub flushes: u32,
    }
    impl InstallerHost for FakeHost {
        fn boot(&mut self) -> BootInfo { self.boot.clone() }
        fn probes(&mut self) -> Vec<Probe> { self.disks.iter().map(|(p, _)| p.clone()).collect() }
        fn media_manifest(&mut self) -> Option<String> { self.manifest.clone() }
        fn with_disk(&mut self, id: u32, f: &mut dyn FnMut(&mut dyn Block, &mut dyn Media)) -> bool {
            let Some((_, d)) = self.disks.iter_mut().find(|(p, _)| p.id == id) else { return false };
            f(d, &mut self.media);
            true
        }
        fn with_media(&mut self, f: &mut dyn FnMut(&mut dyn Media)) { f(&mut self.media); }
        fn flush(&mut self, _id: u32) { self.flushes += 1; }
    }

    pub fn media(build: &str, gui_len: usize) -> (String, MemMedia) {
        let kernel = alloc::vec![1u8; 200_000];
        let disk = alloc::vec![2u8; 5000];
        let gui: Vec<u8> = (0..gui_len).map(|i| (i * 7 % 256) as u8).collect();
        let efi = alloc::vec![3u8; 100_000];
        let text = fer_install::manifest::build_signed(build, "0.26.0", 1 << 20,
            &[("kernel", "feros-x86_64.elf", &kernel), ("disk", "disk.nximg", &disk), ("gui", "gui.nximg", &gui)], Some(("BOOTX64.EFI", &efi)), &SECRET);
        (text, MemMedia { files: alloc::vec![("feros-x86_64.elf".into(), kernel), ("disk.nximg".into(), disk), ("gui.nximg".into(), gui), ("BOOTX64.EFI".into(), efi)] })
    }

    pub fn probe(id: u32, name: &str, sectors: u64) -> Probe {
        Probe { id, name: name.into(), model: "QEMU HARDDISK".into(), sectors, kind: DiskKind::Ata, removable: false, in_use: false, install_media: false, no_driver: false }
    }

    /// Desbloqueia e abre o Instalador como uma pessoa faria (busca "instalador" + Enter).
    pub fn open_installer(build: &str, server: &str) -> Shell {
        let mut s = Shell::new(1024, 768);
        s.set_unix_time(1_793_795_415);
        s.installer_configure(build, "0.26.0", server, fer_install::manifest::public_key_of(&SECRET));
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "instalador".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Installer));
        s
    }
    pub fn shell() -> Shell { open_installer("20261128.2000", "http://10.0.2.2:8090/feros/stable") }

    pub fn run(s: &mut Shell, host: &mut FakeHost, max: usize) {
        for _ in 0..max { s.installer_tick(host); s.update(1.0 / 60.0); if !s.installer.busy() && s.installer.reqs.is_empty() { break; } }
    }

    fn tap_hit(s: &mut Shell, want: Hit) {
        let body = super::super::win::body_rect(s.w as f32, s.h as f32, s.u);
        let hs = hits(&mut s.fonts, body, s.u, &s.installer);
        let (r, _) = hs.into_iter().find(|(_, h)| *h == want).unwrap_or_else(|| panic!("{want:?} nao esta na tela"));
        s.pointer_down(r.cx(), r.cy());
        s.pointer_up(r.cx(), r.cy());
        s.render();
    }

    fn live_host() -> FakeHost {
        let (text, media) = media("20261203.1530", 1_500_000);
        let mut root = probe(0, "sda", 32768); root.in_use = true;
        let mut nv = probe(100, "nvme0", 0); nv.kind = DiskKind::Nvme; nv.no_driver = true; nv.model = "NVMe 1344:5405".into();
        FakeHost {
            boot: BootInfo { live: true, slot: None, trial: false, root: "nextfs-disco".into(), ..Default::default() },
            disks: alloc::vec![(root, SparseDisk::new(32768)), (probe(1, "sdb", 4 << 20), SparseDisk::new(4 << 20)), (probe(2, "sdc", 1_000_000), SparseDisk::new(1_000_000)), (nv, SparseDisk::new(1))],
            media, manifest: Some(text), flushes: 0,
        }
    }

    #[test]
    fn c224_frase_do_armazenamento() {
        let disco = BootInfo::parse("live=0\nslot=A\ntrial=0\nroot=nextfs-gpt\ncmdline=x\n");
        assert!(disco.persists() && disco.storage_text().contains("no disco"));
        let ram = BootInfo::parse("live=0\nslot=A\nroot=ram\nrootnote=nenhum disco com a particao FerOS (discos: 3)\n");
        assert!(!ram.persists());
        assert!(ram.storage_text().contains("NA MEMÓRIA") && ram.storage_text().contains("discos: 3"), "{}", ram.storage_text());
        let live = BootInfo::parse("live=1\nroot=nextfs-disco\n");
        assert!(!live.persists() && live.storage_text().contains("live"));
    }

    #[test]
    fn live_mode_shows_both_tabs_and_installs_after_two_taps() {
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        assert_eq!(s.installer.tabs(), &[Tab::Install, Tab::Update]);
        assert_eq!(s.installer.tab, Tab::Install);
        assert_eq!(s.installer.media.as_ref().unwrap().build, "20261203.1530");
        let verdicts: Vec<Verdict> = s.installer.disks.iter().map(|d| d.verdict).collect();
        assert_eq!(verdicts, [Verdict::InUse, Verdict::Ok, Verdict::TooSmall, Verdict::TestOnly]);
        s.render();
        tap_hit(&mut s, Hit::Disk(0));
        assert_eq!(s.installer.screen, InstallScreen::Disks, "disco em uso nao abre a confirmacao");
        tap_hit(&mut s, Hit::Disk(1));
        assert!(matches!(s.installer.screen, InstallScreen::Confirm { disk: 1, armed_until: None }));
        tap_hit(&mut s, Hit::Confirm);
        assert!(matches!(s.installer.screen, InstallScreen::Confirm { armed_until: Some(_), .. }), "o primeiro toque so arma");
        assert!(!s.installer.busy());
        tap_hit(&mut s, Hit::Confirm);
        run(&mut s, &mut host, 2000);
        let InstallScreen::Finished { ok, msg, test } = s.installer.screen.clone() else { panic!("{:?}", s.installer.screen) };
        assert!(ok && !test, "{msg}");
        assert!(host.flushes >= 1, "descarrega o cache do disco no fim");
        let inst = fer_install::update::read_installed(&mut host.disks[1].1).unwrap();
        assert_eq!(inst.manifest.unwrap().build, "20261203.1530");
        assert_eq!(s.installer.disks[1].feros_build.as_deref(), Some("20261203.1530"), "a lista e refeita depois");
    }

    #[test]
    fn keyboard_alone_can_install() {
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        s.render();
        s.key(Key::Down); // primeiro botao da tela: o sda (em uso)
        s.key(Key::Down); // sdb
        s.key(Key::Enter);
        assert!(matches!(s.installer.screen, InstallScreen::Confirm { disk: 1, .. }), "{:?}", s.installer.screen);
        s.key(Key::Enter); // arma
        s.key(Key::Enter); // confirma (o foco voltou ao botao vermelho)
        run(&mut s, &mut host, 2000);
        assert!(matches!(s.installer.screen, InstallScreen::Finished { ok: true, .. }), "{:?}", s.installer.screen);
        s.key(Key::Right);
        assert_eq!(s.installer.tab, Tab::Update);
    }

    #[test]
    fn confirmation_expires_after_five_seconds() {
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        s.render();
        tap_hit(&mut s, Hit::Disk(1));
        tap_hit(&mut s, Hit::Confirm);
        for _ in 0..(6 * 60) { s.update(1.0 / 60.0); s.installer_tick(&mut host); }
        assert!(matches!(s.installer.screen, InstallScreen::Confirm { armed_until: None, .. }));
        assert!(!s.installer.busy());
    }

    #[test]
    fn disk_without_driver_runs_the_test_install() {
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        s.render();
        tap_hit(&mut s, Hit::Disk(3));
        tap_hit(&mut s, Hit::Confirm);
        run(&mut s, &mut host, 4000);
        let InstallScreen::Finished { ok, msg, test } = s.installer.screen.clone() else { panic!() };
        assert!(ok && test);
        assert!(msg.contains("teste") && msg.contains("Nada foi gravado"));
        assert_eq!(host.flushes, 0);
    }

    /// Disco com o FerOS 20261203.1530 instalado (pela "midia" do teste) e o host do sistema instalado (slot A).
    fn installed_host() -> FakeHost {
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        s.render();
        tap_hit(&mut s, Hit::Disk(1)); tap_hit(&mut s, Hit::Confirm); tap_hit(&mut s, Hit::Confirm);
        run(&mut s, &mut host, 2000);
        let disk = core::mem::replace(&mut host.disks[1].1, SparseDisk::new(1));
        let mut p = probe(0, "sda", 4 << 20); p.in_use = true;
        let (_, old_media) = media("20261203.1530", 1_500_000);
        FakeHost { boot: BootInfo { live: false, slot: Some('A'), trial: false, root: "nextfs-gpt".into(), ..Default::default() }, disks: alloc::vec![(p, disk)], media: old_media, manifest: None, flushes: 0 }
    }

    #[test]
    fn background_update_downloads_by_itself_and_installs_only_when_asked() {
        let mut host = installed_host();
        // servidor que nao responde primeiro, depois o certo (a lista que o `make atualizacao` grava)
        let mut s = open_installer("20261203.1530", "http://192.168.0.9:8090/feros/stable/ http://10.0.2.2:8090/feros/stable/");
        s.net_state(2, [10, 0, 2, 15], [0; 6], false);
        let (new_text, new_media) = media("20261210.0900", 1_600_000);
        let m = Manifest::parse(&new_text).unwrap();
        let done = |id, n: usize, status: u16| netcore::proto::Done { id, status, error: 0, size: n as u32, name: String::new() };
        let mut asked_manifest = Vec::new();
        let mut served = 0usize;
        // o app fechado: o laco principal so chama o tick quando `installer_busy()` (como em apps/shell)
        run(&mut s, &mut host, 5);
        s.win_close_foreground();
        for _ in 0..40 { s.update(0.05); }
        // 2 minutos de interface parada: confirma o boot (15 s), procura sozinho (90 s) e baixa em segundo plano
        for _ in 0..(240 * 4) {
            s.update(0.25);
            if s.installer_busy() { s.installer_tick(&mut host); }
            while let Some(r) = s.take_installer_net_request() {
                let url = r.url.clone();
                if url.ends_with("manifest.txt") {
                    asked_manifest.push(url.clone());
                    if url.contains("192.168.0.9") { s.installer_net_done(&done(r.id, 0, 0), None); } // sem resposta
                    else { s.installer_net_done(&done(r.id, new_text.len(), 200), Some(new_text.as_bytes())); }
                    continue;
                }
                let h = String::from(url.rsplit('/').next().unwrap());
                let f = m.files.iter().find(|f| f.parts.contains(&h)).expect("bloco do manifesto");
                let idx = f.parts.iter().position(|p| *p == h).unwrap();
                let data = new_media.files.iter().find(|(n, _)| *n == f.file).unwrap().1.clone();
                let a = idx * (1 << 20); let z = ((idx + 1) * (1 << 20)).min(data.len());
                served += z - a;
                s.installer_net_done(&done(r.id, z - a, 200), Some(&data[a..z]));
            }
            if matches!(s.installer.upd, UpdScreen::Ready { .. }) { break; }
        }
        assert_eq!(asked_manifest.len(), 2, "tentou o primeiro servidor e passou para o segundo: {asked_manifest:?}");
        let UpdScreen::Ready { build, .. } = s.installer.upd.clone() else { panic!("{:?} {:?}", s.installer.upd, s.installer.log) };
        assert_eq!(build, "20261210.0900");
        assert_eq!(served, 1_600_000 - (1 << 20), "so os pedacos que mudaram");
        let inst = fer_install::update::read_installed(&mut host.disks[0].1).unwrap();
        assert_eq!(inst.env.get("fer_try"), "", "baixou sozinho mas NAO armou o boot de teste");
        assert!(s.notices().first().is_some_and(|n| n.title.contains("pronta")), "avisou a pessoa");
        assert_eq!(s.take_power_action(), None, "nao reinicia sozinho");
        // um boot depois, sem nada na memoria: o app acha a versao baixada no disco e mostra "Instalar"
        let mut s2 = open_installer("20261203.1530", "http://10.0.2.2:8090/feros/stable/");
        run(&mut s2, &mut host, 5);
        assert!(matches!(s2.installer.upd, UpdScreen::Ready { .. }), "{:?}", s2.installer.upd);
        // a pessoa manda instalar: confere tudo de novo, arma e pede o reinicio
        s2.render();
        tap_hit(&mut s2, Hit::InstallStaged);
        for _ in 0..400 { s2.installer_tick(&mut host); if matches!(s2.installer.upd, UpdScreen::Finished { .. }) { break; } }
        assert!(matches!(s2.installer.upd, UpdScreen::Finished { ok: true, .. }), "{:?}", s2.installer.upd);
        let armed = fer_install::update::read_installed(&mut host.disks[0].1).unwrap();
        assert_eq!(armed.env.slot_var("fer_try"), Some('B'));
        for _ in 0..40 { s2.update(0.05); }
        assert_eq!(s2.take_power_action(), Some(PowerAction::Reboot));
    }

    #[test]
    fn automatic_update_can_be_turned_off() {
        let mut host = installed_host();
        let mut s = open_installer("20261203.1530", "http://10.0.2.2:8090/feros/stable/");
        s.installer_set_auto(false, 360);
        s.net_state(2, [10, 0, 2, 15], [0; 6], false);
        for _ in 0..(200 * 4) { s.update(0.25); s.installer_tick(&mut host); assert!(s.take_installer_net_request().is_none(), "procurou sozinho com o automatico desligado"); }
    }

    #[test]
    fn installed_mode_hides_install_tab_checks_server_updates_and_commits_the_boot() {
        // primeiro instala (no "live")
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        s.render();
        tap_hit(&mut s, Hit::Disk(1)); tap_hit(&mut s, Hit::Confirm); tap_hit(&mut s, Hit::Confirm);
        run(&mut s, &mut host, 2000);
        // agora o disco instalado sobe sozinho (sem a midia): slot A, raiz nele
        let disk = core::mem::replace(&mut host.disks[1].1, SparseDisk::new(1));
        let mut p = probe(0, "sda", 4 << 20); p.in_use = true;
        let (_, old_media) = media("20261203.1530", 1_500_000);
        let mut host2 = FakeHost { boot: BootInfo { live: false, slot: Some('A'), trial: false, root: "nextfs-gpt".into(), ..Default::default() }, disks: alloc::vec![(p, disk)], media: old_media, manifest: None, flushes: 0 };
        let mut s = open_installer("20261203.1530", "http://10.0.2.2:8090/feros/stable/");
        run(&mut s, &mut host2, 5);
        assert_eq!(s.installer.tabs(), &[Tab::Update], "instalado: so a aba Atualizar");
        assert!(s.installer.installed.is_some());
        s.render();
        tap_hit(&mut s, Hit::Check);
        s.installer_tick(&mut host2);
        let req = s.take_installer_net_request().expect("pede o manifesto");
        assert!(req.url.ends_with("http://10.0.2.2:8090/feros/stable/manifest.txt"), "{}", req.url);
        // servidor responde uma versao nova (so o gui mudou)
        let (new_text, new_media) = media("20261210.0900", 1_600_000);
        let done = |id, n: usize| netcore::proto::Done { id, status: 200, error: 0, size: n as u32, name: String::new() };
        s.installer_net_done(&done(req.id, new_text.len()), Some(new_text.as_bytes()));
        s.installer_tick(&mut host2);
        let UpdScreen::Found { build, download, .. } = s.installer.upd.clone() else { panic!("{:?} {:?}", s.installer.upd, s.installer.error) };
        // o 1o pedaco de 1 MiB do gui novo e igual ao do instalado: vem do disco; so o resto vem da rede
        assert_eq!((build.as_str(), download), ("20261210.0900", 1_600_000 - (1 << 20)));
        s.render();
        tap_hit(&mut s, Hit::Update);
        // serve os blocos pedidos (enderecados pelo SHA-256)
        let m = Manifest::parse(&new_text).unwrap();
        let mut served = 0;
        for _ in 0..500 {
            s.installer_tick(&mut host2);
            while let Some(r) = s.take_installer_net_request() {
                let h = String::from(r.url.rsplit('/').next().unwrap());
                let f = m.files.iter().find(|f| f.parts.contains(&h)).expect("bloco do manifesto");
                let idx = f.parts.iter().position(|p| *p == h).unwrap();
                let data = new_media.files.iter().find(|(n, _)| *n == f.file).unwrap().1.clone();
                let a = idx * (1 << 20); let z = ((idx + 1) * (1 << 20)).min(data.len());
                served += z - a;
                s.installer_net_done(&done(r.id, z - a), Some(&data[a..z]));
            }
            if matches!(s.installer.upd, UpdScreen::Finished { .. }) { break; }
        }
        let UpdScreen::Finished { ok, msg } = s.installer.upd.clone() else { panic!("{:?}", s.installer.upd) };
        assert!(ok, "{msg}");
        assert_eq!(served, 1_600_000 - (1 << 20), "so os pedacos que mudaram vieram da rede");
        let inst = fer_install::update::read_installed(&mut host2.disks[0].1).unwrap();
        assert_eq!(inst.env.slot_var("fer_try"), Some('B'));
        // boot de teste no B: 15 s depois a interface confirma
        let disk = core::mem::replace(&mut host2.disks[0].1, SparseDisk::new(1));
        let mut host3 = FakeHost { boot: BootInfo { live: false, slot: Some('B'), trial: true, root: "nextfs-gpt".into(), ..Default::default() }, disks: alloc::vec![(host2.disks[0].0.clone(), disk)], media: MemMedia { files: Vec::new() }, manifest: None, flushes: 0 };
        { // o GRUB consumiu o fer_try
            let (mut fat, _) = fer_install::install::mount_esp(&mut host3.disks[0].1).unwrap();
            let mut env = inst.env.clone(); env.set("fer_try", ""); env.set("fer_trying", "B");
            use fer_install::fatcore::Fs;
            fat.write(&mut host3.disks[0].1, "/boot/grub/grubenv", 0, &env.encode().unwrap()).unwrap();
        }
        let mut s = Shell::new(1024, 768);
        s.installer_configure("20261210.0900", "0.26.0", "http://x/", fer_install::manifest::public_key_of(&SECRET));
        for _ in 0..(16 * 60) { s.update(1.0 / 60.0); s.installer_tick(&mut host3); }
        assert_eq!(s.installer.committed, Some(true));
        let fin = fer_install::update::read_installed(&mut host3.disks[0].1).unwrap();
        assert_eq!((fin.slot, fin.env.get("fer_trying")), ('B', ""));
    }

    #[test]
    fn c228_bloco_cortado_ou_com_erro_e_pedido_de_novo_e_a_atualizacao_termina() {
        let mut host = installed_host();
        let mut s = open_installer("20261203.1530", "http://10.0.2.2:8090/feros/stable/");
        run(&mut s, &mut host, 5);
        s.render();
        tap_hit(&mut s, Hit::Check);
        s.installer_tick(&mut host);
        let req = s.take_installer_net_request().expect("pede o manifesto");
        let (new_text, new_media) = media("20261210.0900", 1_600_000);
        let done = |id, n: usize, status: u16, error: i16| netcore::proto::Done { id, status, error, size: n as u32, name: String::new() };
        s.installer_net_done(&done(req.id, new_text.len(), 200, 0), Some(new_text.as_bytes()));
        s.installer_tick(&mut host);
        assert!(matches!(s.installer.upd, UpdScreen::Found { .. }), "{:?}", s.installer.upd);
        s.render();
        tap_hit(&mut s, Hit::Update);
        let m = Manifest::parse(&new_text).unwrap();
        let mut asked = 0usize;
        let mut log = Vec::new();
        // 1o pedido: so 256 KiB e "ok" (servidor sem Content-Length); 2o: cortado (E_TRUNCATED); 3o: tempo esgotado;
        // 4o em diante: o bloco certo
        for _ in 0..(200 * 20) {
            s.update(0.05);
            s.installer_tick(&mut host);
            log.extend(s.take_installer_log());
            while let Some(r) = s.take_installer_net_request() {
                let h = String::from(r.url.rsplit('/').next().unwrap());
                let f = m.files.iter().find(|f| f.parts.contains(&h)).expect("bloco do manifesto");
                let idx = f.parts.iter().position(|p| *p == h).unwrap();
                let data = new_media.files.iter().find(|(n, _)| *n == f.file).unwrap().1.clone();
                let a = idx * (1 << 20); let z = ((idx + 1) * (1 << 20)).min(data.len());
                asked += 1;
                match asked {
                    1 => s.installer_net_done(&done(r.id, 256 << 10, 200, 0), Some(&data[a..a + (256 << 10)])),
                    2 => s.installer_net_done(&done(r.id, 300 << 10, 200, netcore::proto::E_TRUNCATED), Some(&data[a..a + (300 << 10)])),
                    3 => s.installer_net_done(&done(r.id, 0, 0, netcore::proto::E_TIMEOUT), None),
                    _ => s.installer_net_done(&done(r.id, z - a, 200, 0), Some(&data[a..z])),
                }
            }
            if matches!(s.installer.upd, UpdScreen::Finished { .. }) { break; }
        }
        let UpdScreen::Finished { ok, msg } = s.installer.upd.clone() else { panic!("{:?} {log:?}", s.installer.upd) };
        assert!(ok, "{msg} {log:?}");
        assert_eq!(asked, 4, "3 falhas no mesmo bloco, depois o certo: {log:?}");
        let retries: Vec<_> = log.iter().filter(|l| l.contains("tento de novo")).collect();
        assert_eq!(retries.len(), 3, "{log:?}");
        assert!(retries[0].contains("veio com 256 KiB de "), "{}", retries[0]);
        assert!(retries[1].contains("cortada"), "{}", retries[1]);
        assert!(log.iter().any(|l| l.contains("veio na nova tentativa")), "{log:?}");
        let inst = fer_install::update::read_installed(&mut host.disks[0].1).unwrap();
        assert_eq!(inst.env.slot_var("fer_try"), Some('B'));
    }

    #[test]
    fn every_installer_screen_draws() {
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        for screen in [InstallScreen::Disks, InstallScreen::Confirm { disk: 1, armed_until: Some(3000) }, InstallScreen::Running, InstallScreen::Finished { ok: true, msg: "ok".into(), test: false }, InstallScreen::Finished { ok: false, msg: "x".into(), test: false }] {
            s.installer.screen = screen; s.dirty = true; s.render();
        }
        s.installer.tab = Tab::Update;
        for u in [UpdScreen::Idle, UpdScreen::Checking, UpdScreen::UpToDate, UpdScreen::Found { build: "b".into(), version: "v".into(), download: 5 }, UpdScreen::Running, UpdScreen::Finished { ok: true, msg: "m".into() }] {
            s.installer.upd = u.clone(); s.dirty = true; s.render();
            s.installer.boot = Some(BootInfo { live: false, slot: Some('A'), trial: true, root: String::new(), ..Default::default() });
            s.dirty = true; s.render();
            s.installer.boot = Some(BootInfo { live: true, ..Default::default() });
        }
    }

    /// Quadros do Instalador (como os de `tests/snapshots.rs`): `FER_SNAP_DIR` grava os PNGs para olhar e
    /// `tests/golden-installer.txt` guarda o hash de cada um (`FER_BLESS=1` regrava depois de mudança intencional).
    #[test]
    fn installer_golden_frames() {
        fn fnv(px: &[u32]) -> u64 { let mut h = 0xcbf2_9ce4_8422_2325u64; for p in px { for b in p.to_le_bytes() { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); } } h }
        let mut frames: Vec<(&str, Vec<u32>)> = Vec::new();
        let mut s = shell();
        let mut host = live_host();
        run(&mut s, &mut host, 5);
        s.time = 100.0; // relógio fixo: o anel girando e a contagem ficam iguais a cada execução
        s.dirty = true;
        frames.push(("i1_discos", s.render().px.clone()));
        tap_hit(&mut s, Hit::Disk(1));
        s.dirty = true;
        frames.push(("i2_confirmar", s.render().px.clone()));
        tap_hit(&mut s, Hit::Confirm);
        s.installer.screen = InstallScreen::Confirm { disk: 1, armed_until: Some(100_000 + 4_200) };
        s.dirty = true;
        frames.push(("i3_confirmar_de_novo", s.render().px.clone()));
        s.installer.screen = InstallScreen::Running;
        s.installer.step = 5; s.installer.fraction = 0.55;
        s.dirty = true;
        frames.push(("i4_instalando", s.render().px.clone()));
        s.installer.screen = InstallScreen::Finished { ok: true, msg: "Instalação concluída: FerOS 20261203.1530 no slot A. Reinicie sem a mídia.".into(), test: false };
        s.dirty = true;
        frames.push(("i5_concluido", s.render().px.clone()));
        s.installer.tab = Tab::Update;
        s.installer.found = Vec::new();
        s.dirty = true;
        frames.push(("i6_live_atualizar", s.render().px.clone()));
        // sistema instalado: só a aba Atualizar
        s.installer.boot = Some(BootInfo { live: false, slot: Some('A'), trial: false, root: "nextfs-gpt".into(), ..Default::default() });
        s.installer.build = "20261203.1530".into();
        s.installer.upd = UpdScreen::Found { build: "20261210.0900".into(), version: "0.26.0".into(), download: 3_100_000 };
        s.dirty = true;
        frames.push(("i7_atualizacao_disponivel", s.render().px.clone()));
        s.installer.upd = UpdScreen::Running; s.installer.step = 1; s.installer.fraction = 0.4;
        s.dirty = true;
        frames.push(("i8_atualizando", s.render().px.clone()));
        let (w, h) = (s.w, s.h);
        if let Ok(dir) = std::env::var("FER_SNAP_DIR") {
            for (n, px) in &frames {
                std::fs::create_dir_all(&dir).unwrap();
                let mut rgb = Vec::with_capacity(w * h * 3);
                for p in px { rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
                let f = std::fs::File::create(std::format!("{dir}/{n}.png")).unwrap();
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
                enc.set_color(png::ColorType::Rgb);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&rgb).unwrap();
            }
        }
        let path = std::format!("{}/tests/golden-installer.txt", env!("CARGO_MANIFEST_DIR"));
        let text: String = frames.iter().map(|(n, p)| std::format!("{n} {:016x}\n", fnv(p))).collect();
        if std::env::var("FER_BLESS").is_ok() { std::fs::write(&path, &text).unwrap(); return; }
        let want = std::fs::read_to_string(&path).expect("tests/golden-installer.txt ausente: rode com FER_BLESS=1");
        for (line_want, line_now) in want.lines().zip(text.lines()) { assert_eq!(line_want, line_now, "regressao visual (se intencional: FER_BLESS=1)"); }
    }
}
