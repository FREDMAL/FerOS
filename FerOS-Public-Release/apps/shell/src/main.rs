//! Fer no Fer (Ring 3): liga o nucleo grafico ao framebuffer, ao mouse/teclado
//! PS/2 e ao relogio, atraves das syscalls do kernel.
#![no_std]
#![no_main]
extern crate alloc;

use fer_core::bootanim::BootAnim;
use fer_core::gfx::Canvas;
use fer_core::display::{self, DisplayCfg, DisplayEnv, Scratch};
use fer_core::present::{present_ex, RowPresenter, Fmt};
use fer_core::compasso::{Compasso, Feixe, Medida, Pedido, Plano};
use alloc::{string::String, vec::Vec};
use fer_core::shell::{FsEntry, PowerAction, Screen, Shell, SysInfo};
use netcore::proto as np;
use netcore::proto::wifi as pw;
use fer_rt::abi::{Event, FbDesc};
use fer_rt::{println, sys};
mod gpu;
mod music_data;
mod servicos;
mod audio;
mod som;
/// C3.176: a GUI como camada de baixo quando o App Server e o dono da tela.
mod desk;
/// C3.175: saida de audio do Media Kit numa thread de tempo real (120).
mod som_rt;
mod usb;
mod jobs;
mod media;
mod ipc;
mod video;
mod vidlib;
mod shared;
mod stall;
mod touch;
mod rotacao;
mod prefs;
mod kfile;
mod videoteste;
mod compteste;
mod fileshost;
mod instalador;

fer_rt::entry!(main);

/// Lê um diretório pelo kernel (só leitura): nomes e tipos de `readdir`, tamanhos de `stat` (no máximo 256 entradas).
fn list_dir(path: &str) -> Result<Vec<FsEntry>, i64> {
    let mut out = Vec::new();
    let mut raw = [[0u8; 64]; 32];
    let mut start = 0u64;
    loop {
        let n = sys::readdir(path, &mut raw, start);
        if n < 0 { return Err(n); }
        if n == 0 { break; }
        for b in &raw[..n as usize] {
            let len = (b[5] as usize).min(56);
            let name = String::from(core::str::from_utf8(&b[8..8 + len]).unwrap_or("?"));
            if name == "." || name == ".." || out.len() >= 256 { continue; }
            let dir = b[4] == 2;
            let size = if dir { 0 } else {
                let full = if path == "/" { alloc::format!("/{}", name) } else { alloc::format!("{}/{}", path, name) };
                sys::stat(&full).map(|(_, s)| s).unwrap_or(0)
            };
            out.push(FsEntry { name, dir, size });
        }
        start += n as u64;
        if out.len() >= 256 { break; }
    }
    Ok(out)
}


/// `Vfs` do motor de copiar/mover/excluir: caminhos `/usb/...` vao para os pendrives, o resto para os syscalls do kernel.
struct GuiVfs<'a> { usb: &'a mut usb::Usb }
fn kerr(r: i64) -> Result<(), i64> { if r < 0 { Err(-r) } else { Ok(()) } }
impl fer_core::fsjobs::Vfs for GuiVfs<'_> {
    fn list(&mut self, path: &str) -> Result<Vec<fer_core::fsjobs::Entry>, i64> {
        list_any(self.usb, path).map(|v| v.into_iter().map(|e| fer_core::fsjobs::Entry { name: e.name, dir: e.dir, size: e.size }).collect())
    }
    fn stat(&mut self, path: &str) -> Result<(bool, u64), i64> {
        if usb::is_usb_path(path) { return self.usb.u_stat(path); }
        // o kernel devolve o tipo em stat: 2 = pasta (mesmo codigo do readdir)
        sys::stat(path).map(|(k, s)| (k == 2, s)).map_err(|e| e.abs())
    }
    fn open_read(&mut self, path: &str) -> Result<u64, i64> {
        if usb::is_usb_path(path) { return self.usb.u_open_read(path); }
        let fd = sys::open(path, fer_rt::abi::O_READ); if fd < 0 { Err(-fd) } else { Ok(fd as u64) }
    }
    fn open_write(&mut self, path: &str) -> Result<u64, i64> {
        if usb::is_usb_path(path) { return self.usb.u_open_write(path); }
        let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
        if fd < 0 { Err(-fd) } else { Ok(fd as u64) }
    }
    fn read(&mut self, h: u64, buf: &mut [u8]) -> Result<usize, i64> {
        if h >= 1 << 32 { return self.usb.u_read(h, buf); }
        let n = sys::read(h, buf); if n < 0 { Err(-n) } else { Ok(n as usize) }
    }
    fn write(&mut self, h: u64, buf: &[u8]) -> Result<usize, i64> {
        if h >= 1 << 32 { return self.usb.u_write(h, buf); }
        let n = sys::write(h, buf); if n < 0 { Err(-n) } else { Ok(n as usize) }
    }
    fn close(&mut self, h: u64) { if h >= 1 << 32 { self.usb.u_close(h); } else { sys::close(h); } }
    fn mkdir(&mut self, path: &str) -> Result<(), i64> { if usb::is_usb_path(path) { self.usb.u_mkdir(path) } else { kerr(sys::mkdir(path)) } }
    fn unlink(&mut self, path: &str) -> Result<(), i64> { if usb::is_usb_path(path) { self.usb.u_unlink(path) } else { kerr(sys::unlink(path)) } }
    fn rmdir(&mut self, path: &str) -> Result<(), i64> { if usb::is_usb_path(path) { self.usb.u_rmdir(path) } else { kerr(sys::rmdir(path)) } }
}

/// Lista uma pasta do kernel ou de um pendrive.
/// Avisa o usuário e o log quando o supervisor põe um driver experimental em quarentena.
fn drv_event(shell: &mut Shell, ev: drivercore::Event) {
    if let drivercore::Event::Quarantined { name, secs, why } = ev {
        println!("[drivers] {} em quarentena por {} s: {}", name, secs, why);
        shell.notify(alloc::format!("Driver {} travou várias vezes: desligado por {} s", name, secs));
    }
}

fn list_any(usb: &mut usb::Usb, path: &str) -> Result<Vec<FsEntry>, i64> {
    if usb::is_usb_path(path) { usb.u_list(path) } else { list_dir(path) }
}

/// Pastas padrao do sistema (melhor esforco: o RamFs raiz tem poucos nos, entao falhar aqui nao e erro).
const DEFAULT_FOLDERS: [&str; 5] = ["/downloads", "/imagens", "/videos", "/documentos", "/musicas"];
fn make_default_folders() {
    for d in DEFAULT_FOLDERS {
        if sys::stat(d).is_err() { let r = sys::mkdir(d); println!("[fer] pasta {}: {}", d, if r < 0 { alloc::format!("erro {}", r) } else { "criada".into() }); }
    }
}

/// Numero do servico de rede no catalogo do kernel (`kernel::PROG_NET`).
const PROG_NET: u32 = 17;
/// FS (grava em /tmp e /downloads) | IPC | PCI (acha a placa) | DMA (buffers e bus-master da placa). Nada de FB/INPUT/POWER.
const NET_CAPS: u32 = 1 | 2 | 128 | 256;
/// C3.184: o navegador em processo proprio e as permissoes dele: arquivos, IPC e a superficie de app. Sem tela, toque,
/// PCI ou DMA. `processo=0` em /config/navegador.cfg volta ao navegador dentro da interface.
const WEB_APP: &str = "/apps/web-app.fer";
/// Numero do navegador no catalogo do kernel (`kernel::PROG_WEB`, modulo `web` do GRUB).
const PROG_WEB: u32 = 19;
/// C22.8: SANDBOX: sem CAP_FS (arquivos só em /cache: respostas da rede, console do JS) e Kernel Kit só dos próprios
/// objetos; IPC só com a interface e o net-svc (máscara de envio). O que ele lê de /config a interface copia para /cache.
/// C22.8: compositor (display-svc, módulo `display`): IPC + superfície + tela (CAP_FB).
const PROG_DISPLAY: u32 = 28;
const DISPLAY_CAPS: u32 = ((1 << 1) | (1 << 10) | fer_rt::abi::CAP_FB) as u32;
const WEB_CAPS: u32 = (fer_rt::abi::CAP_IPC | fer_rt::abi::CAP_APP_SURFACE | fer_rt::abi::CAP_SANDBOX) as u32;
/// C3.185: o app Arquivos em processo proprio (pastas do sistema, copiar/colar/excluir, miniaturas); os pendrives ele
/// pede a interface pela caixa de correio. Arquivos, IPC e a superficie de app; nada mais. `processo=0` em
/// /config/arquivos.cfg volta ao Arquivos de dentro da interface.
const FILES_APP: &str = "/apps/files-app.fer";
/// C30: GRID8 (sinuca) como app `.fer` nativo: módulo de boot `grid8` (ou `/apps/grid8.fer`, se instalado)
const GRID8_APP: &str = "/apps/grid8.fer";
const PROG_GRID8: u32 = 29;
/// IPC + superfície própria + sandbox (grava só em /cache: opções, skins e vitórias)
const GRID8_CAPS: u32 = (fer_rt::abi::CAP_IPC | fer_rt::abi::CAP_APP_SURFACE | fer_rt::abi::CAP_SANDBOX) as u32;
/// Numero do Arquivos no catalogo do kernel (`kernel::PROG_FILES`, modulo `files` do GRUB).
const PROG_FILES: u32 = 20;
const FILES_CAPS: u32 = 1 | 2 | (1 << 10);
/// C3.187: Imagens (JPEG/PNG) e a biblioteca do Vídeos (varredura, cabeçalhos, capas) em processos próprios; o player de
/// vídeo continua aqui. Arquivos, IPC e a superfície de app. `processo=0` em /config/imagens.cfg ou
/// /config/videos-processo.cfg volta ao app de dentro da interface.
const MEDIA_APPS: [(fer_core::shell::RemoteApp, u32, &str, &str, &str); 2] = [
    (fer_core::shell::RemoteApp::Photos, 22, "/apps/photos-app.fer", fer_rt::paths::IMAGENS, "imagens"),
    (fer_core::shell::RemoteApp::Videos, 23, "/apps/vids-app.fer", fer_rt::paths::VIDEOS_PROC, "videos"),
];
const MEDIA_CAPS: u32 = 1 | 2 | (1 << 10);
/// Maximo lido do corpo de uma pagina para o texto (o resto do arquivo fica no disco, mas nao e mostrado).
/// Página inteira (já sem script/svg pelo `net-svc`). Não há mais o corte de 96 KiB: o teto só protege a RAM se o
/// arquivo for absurdo.
const MAX_PAGE_READ: usize = netcore::MAX_BODY;

const DISPLAY_FILE: &str = fer_rt::paths::DISPLAY;

/// Escolha de resolucao salva (`preset=N|auto aspect=N smooth=0|1|auto`). So persiste se o sistema de arquivos persistir.
fn load_display_cfg() -> DisplayCfg {
    let mut c = DisplayCfg::default();
    let Some(t) = prefs::load_cfg(DISPLAY_FILE, 512) else { return c };
    let t = t.as_str();
    // C22.3: escolhas gravadas antes da C22.3 (sem `v=3`) ficam para trás uma vez: o padrão novo é a resolução nativa e
    // a qualidade Alta. O que a pessoa escolher daqui em diante é gravado com `v=3` e respeitado.
    if !t.split_whitespace().any(|kv| kv == "v=3") {
        println!("[fer] tela: configuracao antiga ignorada uma vez (padrao novo: resolucao nativa, qualidade Alta)");
        save_display_cfg(&c);
        return c;
    }
    for kv in t.split_whitespace() {
        let Some((k, v)) = kv.split_once('=') else { continue };
        match k {
            "preset" => c.preset = v.parse::<usize>().ok().filter(|&i| i < display::PRESETS.len()),
            "aspect" => if let Some(a) = v.parse::<usize>().ok().and_then(|i| display::ASPECTS.get(i).copied()) { c.aspect = a },
            "smooth" => c.smooth = match v { "1" => Some(true), "0" => Some(false), _ => None },
            _ => {}
        }
    }
    c
}

const SLEEP_FILE: &str = fer_rt::paths::SLEEP;
/// Tela de bloqueio (`blank=… lock=… delay=… notif=…`); lê também o formato antigo (só o índice da suspensão).
fn load_lock_cfg() -> Option<fer_core::shell::LockCfg> {
    prefs::load_cfg(SLEEP_FILE, 128).and_then(|t| fer_core::shell::LockCfg::parse(&t))
}

/// Mede a velocidade de escrita no framebuffer com escritas de 32 bits e de 128 bits e grava `/downloads/video-escrita.txt`.
/// Diz se a memoria de video esta mesmo em write-combining (>= ~800 MiB/s) ou sem cache (~100-300 MiB/s). Escreve preto nas primeiras
/// linhas (o primeiro quadro da interface sobrescreve tudo logo depois).
fn fb_write_bench(dst: &mut [u32]) {
    let n = (256 * 1024).min(dst.len()); // 1 MiB
    if n < 4096 { return; }
    let src = alloc::vec![0u32; n];
    let reps = 16u64;
    let t = sys::time_ms();
    for _ in 0..reps { for (o, &p) in dst[..n].iter_mut().zip(src.iter()) { unsafe { core::ptr::write_volatile(o, p); } } }
    unsafe { core::arch::x86_64::_mm_sfence(); }
    let ms32 = sys::time_ms().saturating_sub(t).max(1);
    let t = sys::time_ms();
    for _ in 0..reps { fer_core::present::copy_u32(&mut dst[..n], &src); }
    unsafe { core::arch::x86_64::_mm_sfence(); }
    let ms128 = sys::time_ms().saturating_sub(t).max(1);
    let (m32, m128) = (reps * 1000 / ms32, reps * 1000 / ms128);
    let verdict = if m128 >= 800 { "write-combining efetivo" } else if m128 >= 400 { "intermediario" } else { "lento: provavelmente SEM cache (UC); o PAT pede WC mas o tipo efetivo (MTRR) pode ser UC" };
    let text = alloc::format!("escrita no framebuffer ({} MiB por teste)\n32 bits (um pixel por vez): {} ms = {} MiB/s\n128 bits (16 bytes por vez): {} ms = {} MiB/s\nveredito: {}\n", reps, ms32, m32, ms128, m128, verdict);
    println!("[video] {}", text.replace('\n', " | "));
    touch::save_text("/downloads/video-escrita.txt", &text);
}

const VIDEO_FILE: &str = fer_rt::paths::VIDEO;

const WALL_FILE: &str = fer_rt::paths::WALLPAPER;
/// Sessao do desktop: apps abertos, janela em foco e aba selecionada.
const DESKTOP_SESSION_FILE: &str = fer_rt::paths::DESKTOP_SESSION;
fn load_wallpaper() -> (usize, char) {
    // C22.4: com a cópia .bak (arquivo gravado pela metade não zera a escolha); `COUNT a|b` = foto em wallpaper-a|b.qoi
    prefs::load_cfg(WALL_FILE, 64).and_then(|t| prefs::parse_wall_cfg(&t)).filter(|&(i, _)| i <= fer_core::wallpaper::COUNT).unwrap_or((fer_core::wallpaper::DEFAULT, 'a'))
}


fn save_display_cfg(c: &DisplayCfg) {
    let a = display::ASPECTS.iter().position(|&x| x == c.aspect).unwrap_or(1);
    let t = alloc::format!("v=3 preset={} aspect={} smooth={}\n", c.preset.map_or("auto".into(), |i| alloc::format!("{}", i)), a, match c.smooth { Some(true) => "1", Some(false) => "0", None => "auto" });
    prefs::save_cfg(DISPLAY_FILE, &t);
}

/// Imagem de uma pagina (o `net-svc` ja a limita a 1 MiB).
/// Console das páginas com JavaScript (erros de script, console.log), para quem quiser ver o que um site fez.
const JS_CONSOLE_FILE: &str = "/downloads/js-console.txt";
/// C18: no maximo a cada 5 s e so os ultimos 32 KiB (antes: ate 256 KiB regravados a cada resposta da rede, com a
/// interface parada enquanto o trabalhador de arquivos gravava).
static JS_CONSOLE_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// C22.8: acrescenta linhas a /downloads/atualizacao.txt (com o segundo desde o boot); passa de 128 KiB, fica a metade
/// mais nova.
fn atualizacao_log(lines: &[alloc::string::String]) {
    const FILE: &str = "/downloads/atualizacao.txt";
    let mut t = touch::load_text(FILE).unwrap_or_default();
    if t.len() > 128 << 10 {
        let cut = t.len() - (64 << 10);
        let cut = t[cut..].find('\n').map_or(cut, |i| cut + i + 1);
        t = alloc::string::String::from(&t[cut..]);
    }
    let s = sys::time_ms() / 1000;
    for l in lines { t.push_str(&alloc::format!("[{:>5}s] {}\n", s, l)); }
    touch::save_text(FILE, &t);
}

/// C22.8: traz de /cache o que o navegador em sandbox gravou (console do JS; pânico). Devolve `true` se havia pânico.
fn copy_web_reports() -> bool {
    if let Some(t) = touch::load_text("/cache/js-console.txt") { touch::save_text(JS_CONSOLE_FILE, &t); }
    match touch::load_text("/cache/panico.txt") {
        Some(t) => { touch::save_text("/downloads/panico.txt", &t); let _ = sys::unlink("/cache/panico.txt"); true }
        None => false,
    }
}
fn save_js_console(shell: &mut Shell) {
    let now = sys::time_ms();
    if now.saturating_sub(JS_CONSOLE_AT.load(core::sync::atomic::Ordering::Relaxed)) < 5000 { return; }
    let Some(t) = shell.take_js_console() else { return };
    JS_CONSOLE_AT.store(now, core::sync::atomic::Ordering::Relaxed);
    let fd = sys::open(JS_CONSOLE_FILE, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { return; }
    let b = t.as_bytes();
    let b = &b[b.len().saturating_sub(32 * 1024)..];
    let _ = sys::write(fd as u64, b);
    sys::close(fd as u64);
}

fn read_file(path: &str, max: usize) -> Option<(Vec<u8>, bool)> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut out = Vec::new();
    // C3.122: páginas e respostas do net-svc: reserva o tamanho certo de uma vez (sem o Vec dobrando a cada 4 KiB)
    if let Ok((_, len)) = sys::stat(path) { let _ = out.try_reserve_exact((len as usize).min(max)); }
    let mut buf = [0u8; 4096];
    loop {
        let n = sys::read(fd as u64, &mut buf);
        if n <= 0 { break; }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() >= max { out.truncate(max); sys::close(fd as u64); return Some((out, true)); }
    }
    sys::close(fd as u64);
    Some((out, false))
}

/// C3.189: quadro de um app separado esperando a copia (juntado por volta: um app que avisa varias vezes por volta e
/// copiado uma vez so, com a uniao das linhas que mudaram). Antes cada aviso copiava o corpo inteiro (ate 8 MB): com a
/// fila do kernel de 32, eram ate 32 copias por volta.
#[derive(Clone, Copy)]
struct PendingFrame { pid: u32, f: (usize, usize, usize, usize, usize) }
fn merge_frame(slot: &mut Option<PendingFrame>, pid: u32, f: (usize, usize, usize, usize, usize)) {
    match slot {
        Some(p) if p.pid == pid && (p.f.0, p.f.1, p.f.2) == (f.0, f.1, f.2) => { p.f.3 = p.f.3.min(f.3); p.f.4 = p.f.4.max(f.4); }
        _ => *slot = Some(PendingFrame { pid, f }),
    }
}

/// C3.188: encerra um processo filho do jeito certo. Antes so `terminate`: o registro do morto ficava no gerenciador de
/// apps e o kernel reaproveitava o numero de endpoint no proximo processo, entao as mensagens do novo eram atribuidas ao
/// morto (o app novo ficava esperando respostas que nunca vinham); e a superficie dele ficava presa a interface para
/// sempre (14 MiB contiguos e uma das 64 vagas de memoria compartilhada a cada abrir/fechar).
fn end_child(apps: &mut fer_rt::app::AppManager, pid: u32, code: u8) {
    let va = apps.surface_for_pid(pid).map(|s| s.va);
    let _ = apps.terminate(pid, code);
    apps.forget(pid);
    if let Some(va) = va { release_surface(pid, va); }
}
/// Larga a superficie de um filho (depois de esquece-lo: ninguem mais le esse endereco).
fn release_surface(pid: u32, va: u64) {
    let r = sys::app_surface_release(va);
    println!("[apps] superficie do PID {} ({:#x}) devolvida: {}", pid, va, if r == 0 { alloc::string::String::from("ok") } else { alloc::format!("erro {}", r) });
}

/// C3.191: mensagens da interface para um app separado que ainda nao couberam na fila dele no kernel.
/// Antes, `send_to` com a fila cheia (EAGAIN) era tratado como "o app parou": a interface encerrava um app que so estava
/// ocupado (uma pagina pesada, uma foto grande, uma pasta enorme) enquanto o toque ou o arrasto mandavam dezenas de
/// mensagens. Agora a fila cheia so adia o resto para a proxima volta; o app so e dado como parado quando o kernel diz que
/// ele nao existe mais. Se ele ficar travado de verdade, o pulso mostra "nao esta respondendo", como antes.
struct AppOutbox { pid: u32, q: alloc::collections::VecDeque<(u16, Vec<u8>)> }
const APP_OUTBOX_MAX: usize = 1024;
const EAGAIN: i64 = -11;
impl AppOutbox {
    const fn new() -> Self { Self { pid: 0, q: alloc::collections::VecDeque::new() } }
    fn deliver(&mut self, apps: &fer_rt::app::AppManager, pid: u32, fresh: Vec<(u16, Vec<u8>)>) -> Result<(), fer_rt::app::LaunchError> {
        if self.pid != pid { self.pid = pid; self.q.clear(); }
        for m in fresh {
            if self.q.len() >= APP_OUTBOX_MAX { self.q.pop_front(); }
            self.q.push_back(m);
        }
        while let Some((k, p)) = self.q.front() {
            match apps.send_to(pid, *k, p) {
                Ok(()) => { self.q.pop_front(); }
                Err(fer_rt::app::LaunchError::Kernel(EAGAIN)) => return Ok(()),
                Err(e) => { self.q.clear(); return Err(e); }
            }
        }
        Ok(())
    }
}

/// C3.186: diagnosticos do chip Wi-Fi em processo proprio (`wifi-diag`). Um de cada vez; quem pede so enfileira.
const PROG_WIFIDIAG: u32 = 21;
const WIFIDIAG_APP: &str = "/apps/wifi-diag.fer";
/// Arquivos, IPC, PCI (acha o chip) e DMA (os testes de arena). Nada de tela, toque ou energia.
const WIFIDIAG_CAPS: u32 = 1 | 2 | 128 | 256;
const WIFI_DIAG_PROBE: u8 = 0;
const WIFIDIAG_K_DONE: u16 = 0xA190;
const WIFIDIAG_K_RUN: u16 = 0xA191;
const WIFIDIAG_TIMEOUT_MS: u64 = 120_000;
struct WifiDiag { queue: alloc::collections::VecDeque<u8>, running: Option<(u32, u8, u64)>, missing: bool }
impl WifiDiag {
    fn want(&mut self, id: u8) { if !self.queue.contains(&id) && self.queue.len() < 8 { self.queue.push_back(id); } }
    fn pid(&self) -> Option<u32> { self.running.map(|r| r.0) }
    /// Lanca o proximo da fila; encerra o que passou do prazo.
    fn step(&mut self, apps: &mut fer_rt::app::AppManager, shell: &mut Shell) {
        if let Some((pid, id, t0)) = self.running {
            if sys::time_ms().saturating_sub(t0) > WIFIDIAG_TIMEOUT_MS {
                println!("[wifi-diag] diagnostico {} nao terminou em {} s: encerrado", id, WIFIDIAG_TIMEOUT_MS / 1000);
                end_child(apps, pid, 1);
                self.running = None;
                shell.notify("O diagnóstico do Wi-Fi não terminou em 2 minutos e foi encerrado; a interface continua".into());
            }
            return;
        }
        let Some(id) = self.queue.pop_front() else { return };
        if self.missing { return; }
        let mask = fer_rt::app_protocol::TO_PARENT;
        let r = apps.launch(PROG_WIFIDIAG, WIFIDIAG_CAPS, mask).or_else(|e| if sys::stat(WIFIDIAG_APP).is_ok() { apps.launch_file(WIFIDIAG_APP, WIFIDIAG_CAPS, mask) } else { Err(e) });
        match r {
            Ok(p) => {
                println!("[wifi-diag] diagnostico {} no PID {} (endpoint {})", id, p.pid, p.endpoint);
                let _ = apps.send_to(p.pid, WIFIDIAG_K_RUN, &[id]);
                self.running = Some((p.pid, id, sys::time_ms()));
            }
            Err(e) => {
                println!("[wifi-diag] nao abriu ({:?}): sem o modulo wifidiag e sem {}", e, WIFIDIAG_APP);
                self.missing = true;
                self.queue.clear();
                if id != WIFI_DIAG_PROBE { shell.notify(alloc::format!("O processo de diagnóstico do Wi-Fi não abriu ({:?})", e)); }
            }
        }
    }
    /// O processo avisou que terminou: o resultado esta no arquivo.
    fn done(&mut self, apps: &mut fer_rt::app::AppManager, shell: &mut Shell, pid: u32) {
        let Some((_, id, t0)) = self.running.filter(|r| r.0 == pid) else { return };
        self.running = None;
        end_child(apps, pid, 0);
        println!("[wifi-diag] diagnostico {} terminou ({} ms)", id, sys::time_ms().saturating_sub(t0));
        if id == WIFI_DIAG_PROBE {
            if let Some((b, _)) = read_file("/downloads/wifi-diag-sondagem.txt", 64 * 1024) {
                let t = alloc::string::String::from_utf8_lossy(&b).into_owned();
                let mut lines = t.lines().map(alloc::string::String::from);
                let summary = lines.next().unwrap_or_default();
                shell.set_wifi_diag_info(summary, lines.collect());
            }
        } else if let Some((b, _)) = read_file("/downloads/wifi-diag-resultado.txt", 4096) {
            shell.notify(alloc::string::String::from_utf8_lossy(&b).into_owned());
        }
    }
}

/// Ponte entre o navegador do `Shell` e o processo `net-svc`.
/// C3.186: o que nao coube na fila do `net-svc` (8 mensagens; ela enche quando ele esta ocupado, por exemplo carregando o
/// firmware do Wi-Fi) espera aqui e vai no proximo quadro. Antes a interface tentava 50 vezes cedendo o processador a
/// cada uma (centenas de ms de tela parada por mensagem) e, se nao conseguisse, desligava a rede para sempre.
struct Net { ep: Option<u32>, pid: Option<u32>, last_hello: u64, hello_pending: bool, wifi_asked: bool, outbox: alloc::collections::VecDeque<(u16, Vec<u8>)>, stuck_since: u64, stuck_said: bool }
/// Teto da fila de saida para o `net-svc` (pedidos de pagina em partes de 64 bytes cabem com folga).
const NET_OUTBOX: usize = 512;
impl Net {
    fn start(shell: &mut Shell) -> Net {
        match sys::spawn(PROG_NET, NET_CAPS, 1) {
            Ok((ep, pid)) => { println!("[fer] net-svc lancado (pid {pid}, endpoint {ep})"); Net { ep: Some(ep), pid: Some(pid), last_hello: 0, hello_pending: false, wifi_asked: false, outbox: Default::default(), stuck_since: 0, stuck_said: false } }
            Err(e) => { println!("[fer] sem servico de rede (spawn errno {e})"); shell.net_state(0, [0; 4], [0; 6], false); shell.wifi_state(pw::State { state: pw::S_NO_CHIP, ..Default::default() }); Net { ep: None, pid: None, last_hello: 0, hello_pending: false, wifi_asked: false, outbox: Default::default(), stuck_since: 0, stuck_said: false } }
        }
    }
    /// Entra na fila de saida e vai assim que couber (nunca espera aqui).
    fn send(&mut self, shell: &mut Shell, kind: u16, payload: &[u8]) {
        if self.ep.is_none() { return; }
        // a mesma pergunta de estado ja na fila nao entra de novo
        if kind == pw::K_WIFI && payload == pw::cmd(pw::OP_STATUS).as_slice() && self.outbox.iter().any(|(k, p)| *k == kind && p.as_slice() == payload) { return; }
        if self.outbox.len() >= NET_OUTBOX { println!("[fer] fila para o net-svc cheia ({} mensagens): descartada a de tipo {:#x}", NET_OUTBOX, kind); return; }
        self.outbox.push_back((kind, payload.into()));
        self.flush(shell);
    }
    /// Manda o que der. Fila do `net-svc` cheia: para e tenta no proximo quadro. So o servico ter sumido desliga a rede.
    fn flush(&mut self, shell: &mut Shell) {
        let Some(ep) = self.ep else { self.outbox.clear(); return };
        while let Some((k, p)) = self.outbox.front() {
            // C27: comandos e pedidos ao net-svc vão pela ida dele; as respostas voltam pela volta da interface
            let r = fer_rt::rodovia::mandar(ep, *k, p);
            if r >= 0 { self.outbox.pop_front(); continue; }
            if r == -11 {
                // ocupado (EAGAIN): fica para o proximo quadro
                let now = sys::time_ms();
                if self.stuck_since == 0 { self.stuck_since = now.max(1); }
                if !self.stuck_said && now.saturating_sub(self.stuck_since) > 15_000 {
                    self.stuck_said = true;
                    println!("[fer] net-svc sem ler a fila ha 15 s ({} mensagens esperando); a interface continua e tenta de novo", self.outbox.len());
                }
                return;
            }
            println!("[fer] net-svc nao existe mais (errno {r}); rede desligada");
            self.ep = None;
            self.outbox.clear();
            shell.net_lost();
            return;
        }
        if self.stuck_since != 0 && self.stuck_said { println!("[fer] net-svc voltou a ler a fila"); }
        self.stuck_since = 0;
        self.stuck_said = false;
    }
    fn poll(&mut self, shell: &mut Shell, now: u64, auto: &mut fer_core::wifi_auto::AutoWifi) {
        // C3.126: a bomba separa o que é do FerMedia; aqui só chega o que veio da rede
        ipc::pump();
        while let Some(msg) = ipc::next_net() {
            let kind = u16::from_le_bytes([msg[4], msg[5]]);
            let len = (msg[6] as usize).min(64);
            let p = &msg[8..8 + len];
            match kind {
                np::K_STATE if len >= 12 => {
                    self.hello_pending = false;
                    let (mut ip, mut mac) = ([0u8; 4], [0u8; 6]);
                    ip.copy_from_slice(&p[1..5]);
                    mac.copy_from_slice(&p[5..11]);
                    shell.net_state(p[0], ip, mac, p[11] != 0);
                }
                pw::K_WIFI_STATE => if let Some(st) = pw::State::decode(p) { shell.wifi_state(st); },
                pw::K_WIFI_NET => if let Some(n) = pw::Net::decode(p) { shell.wifi_net(n); },
                pw::K_WIFI_MSG => { let t = alloc::string::String::from_utf8_lossy(p).into_owned(); println!("[fer] wi-fi: {}", t); shell.wifi_msg(t); }
                np::K_DONE => if let Some(d) = np::decode_done(p) {
                    println!("[fer] rede: pedido {} -> status {} erro {} tamanho {} nome '{}'", d.id, d.status, d.error, d.size, d.name);
                    // cada pedido grava a resposta no seu arquivo (vários andam ao mesmo tempo); lido, é apagado
                    let body = shell.net_body_cap(&d).and_then(|cap| { let p = np::cache_path(d.id); let b = read_file(&p, cap.min(MAX_PAGE_READ)).map(|(b, _)| b); let _ = sys::unlink(&p); b });
                    if body.is_none() { let _ = sys::unlink(&np::cache_path(d.id)); }
                    // C23: endereço final depois de redirecionamento (os links relativos partem dele)
                    if let Some((u, _)) = read_file(&np::url_path(d.id), netcore::MAX_URL) { let _ = sys::unlink(&np::url_path(d.id)); if let Ok(u) = core::str::from_utf8(&u) { shell.net_final_url(d.id, u); } }
                    shell.net_done(&d, body.as_deref());
                    save_js_console(shell);
                },
                _ => {}
            }
        }
        if self.ep.is_none() { return; }
        self.flush(shell);
        // C22.6: o que a pessoa pediu fica guardado (ligado/desligado, a rede que conectou, "esquecer")
        let mut reqs: Vec<fer_core::shell::WifiRequest> = Vec::new();
        while let Some(r) = shell.take_wifi_request() { auto.on_user(&r, now); reqs.push(r); }
        // e, com o Wi-Fi ligado na configuração, o boot liga o chip e volta para a rede guardada
        let ssid_now = shell.wifi_info().ssid.clone();
        if let Some(r) = auto.tick(shell.wifi_info().state, &ssid_now, now) {
            println!("[fer] wi-fi automatico: {}", match &r { fer_core::shell::WifiRequest::Enable => alloc::string::String::from("ligando (estava ligado antes de reiniciar)"), fer_core::shell::WifiRequest::Connect { ssid, .. } => alloc::format!("voltando para a rede guardada {}", ssid), _ => alloc::string::String::from("?") });
            reqs.push(r);
        }
        if let Some(t) = auto.take_save() {
            let _ = sys::mkdir("/config");
            let ok = prefs::save_cfg(fer_core::wifi_auto::CFG_FILE, &t);
            println!("[fer] wi-fi: configuracao gravada ({}{}){}", if auto.cfg.on { "ligado" } else { "desligado" }, if auto.cfg.has_net() { alloc::format!(", rede {}", auto.cfg.ssid) } else { alloc::string::String::from(", sem rede guardada") }, if ok { "" } else { " — FALHOU" });
        }
        shell.set_wifi_saved(&auto.cfg.ssid);
        for r in reqs {
            use fer_core::shell::WifiRequest as W;
            match r {
                W::Enable => self.send(shell, pw::K_WIFI, &pw::cmd(pw::OP_ENABLE)),
                W::Disable => self.send(shell, pw::K_WIFI, &pw::cmd(pw::OP_DISABLE)),
                W::Scan => self.send(shell, pw::K_WIFI, &pw::cmd(pw::OP_SCAN)),
                W::Disconnect => self.send(shell, pw::K_WIFI, &pw::cmd(pw::OP_DISCONNECT)),
                W::Status => self.send(shell, pw::K_WIFI, &pw::cmd(pw::OP_STATUS)),
                W::Connect { ssid, pass } => {
                    self.send(shell, pw::K_WIFI, &pw::ssid_cmd(ssid.as_bytes()));
                    self.send(shell, pw::K_WIFI, &pw::pass_cmd(pass.as_bytes()));
                }
            }
        }
        // primeira consulta do estado do Wi-Fi (o servico so responde a quem pergunta)
        if !self.wifi_asked { self.wifi_asked = true; self.send(shell, pw::K_WIFI, &pw::cmd(pw::OP_STATUS)); }
        // C17: manifesto e blocos das atualizacoes (Instalador)
        while let Some(r) = shell.take_installer_net_request() {
            println!("[instalador] rede: #{:#x} {}", r.id, r.url.rsplit('\x1f').next().unwrap_or(""));
            for part in np::encode_req(r.id, r.mode, &r.url) { self.send(shell, np::K_REQ, &part); }
        }
        while let Some(r) = shell.take_net_request() {
            println!("[fer] rede: #{} {} (modo {})", r.id, r.url.replace('\x1f', " "), r.mode);
            // fetch/XHR com corpo: o corpo vai num arquivo (o IPC só leva 64 bytes)
            if !r.body.is_empty() {
                let p = np::body_path(r.id);
                let fd = sys::open(&p, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
                if fd >= 0 { let _ = sys::write(fd as u64, &r.body); sys::close(fd as u64); }
            }
            for part in np::encode_req(r.id, r.mode, &r.url) { self.send(shell, np::K_REQ, &part); }
        }
        // Pergunta o estado de tempos em tempos (o serviço atende pedidos e perguntas ao mesmo tempo desde a C3.107).
        let every = if shell.net_info().state == 2 { 10_000 } else { 1_000 };
        if !self.hello_pending && now.saturating_sub(self.last_hello) >= every {
            self.last_hello = now;
            self.hello_pending = true;
            self.send(shell, np::K_HELLO, &[]);
        }
        if self.hello_pending && now.saturating_sub(self.last_hello) > 5_000 { self.hello_pending = false; }
    }
}

#[inline]
fn tsc() -> u64 { unsafe { core::arch::x86_64::_rdtsc() } }

/// Acumuladores de uma janela de medicao (em ciclos de TSC; convertidos para ms ao entregar ao Monitor).
#[derive(Default)]
struct Acc { loops: u32, frames: u32, touch: u64, input: u64, update: u64, video: u64, sleep: u64, render: u64, present: u64, cycle: u64, cycle_max: u64, polls: u32, poll_ticks: u64,
    /// C22.9: a "Atualização" por parte (ciclos) e quantos quadros cada parte pediu (passou o shell de "sem nada para
    /// desenhar" para "precisa desenhar"); índices em `PARTS`.
    parts: [u64; PARTS.len()], why: [u32; PARTS.len()],
    /// C27.6: ciclos esperando o feixe sair das linhas a copiar (total e os desta volta): é espera, não trabalho.
    feixe: u64, feixe_volta: u64 }

/// C22.9: partes do laço medidas à parte (as duas primeiras não entram na "Atualização"; elas têm linhas próprias).
const PARTS: [&str; 11] = ["toque", "teclado/mouse", "rede", "instalador", "apps", "interface", "arquivos/USB", "som e música", "biblioteca de vídeos", "bateria/ACPI", "serviços"];
const P_TOUCH: usize = 0; const P_INPUT: usize = 1; const P_NET: usize = 2; const P_INST: usize = 3; const P_APPS: usize = 4; const P_UI: usize = 5;
const P_FILES: usize = 6; const P_SOUND: usize = 7; const P_VIDLIB: usize = 8; const P_ACPI: usize = 9; const P_SVC: usize = 10;

/// C22.9: marca o começo de uma parte; `end` soma o tempo e conta se ela pediu quadro.
struct PartMark { t: u64, d: bool }
impl PartMark {
    #[inline] fn new(dirty: bool) -> PartMark { PartMark { t: tsc(), d: dirty } }
    #[inline] fn end(self, acc: &mut Acc, i: usize, dirty: bool) { acc.parts[i] += tsc().wrapping_sub(self.t); if !self.d && dirty { acc.why[i] += 1; } }
}

/// C3.173: grava chaves em `/config/video.cfg` preservando as outras linhas (`None` apaga a chave).
fn video_cfg_set(keys: &[(&str, Option<&str>)]) {
    let old = touch::load_text(VIDEO_FILE).unwrap_or_default();
    let mut out = alloc::string::String::new();
    for l in old.lines() {
        let k = l.trim().split('=').next().unwrap_or("");
        if !l.trim().is_empty() && !keys.iter().any(|(kk, _)| *kk == k) { out.push_str(l.trim()); out.push('\n'); }
    }
    for (k, v) in keys { if let Some(v) = v { out.push_str(&alloc::format!("{}={}\n", k, v)); } }
    touch::save_text(VIDEO_FILE, &out);
}

fn video_cfg_get(key: &str) -> Option<alloc::string::String> {
    touch::load_text(VIDEO_FILE)?.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().into()))
}

/// C3.173: varre o buffer da troca de resolucao `idx` (escalador do pipe, sem modeset) e refaz o estado da GUI que dependia
/// da tela. `Err` = nada mudou na tela ou o hardware recusou e voltou ao buffer do firmware (a GUI volta junto).
#[allow(clippy::too_many_arguments)]
fn apply_mode(hw: &mut gpu::Hw, idx: usize, fb: &FbDesc, w: &mut usize, h: &mut usize, pitch_px: &mut usize, dst: &mut &mut [u32], denv: &mut DisplayEnv, dcfg: &mut display::DisplayCfg, shell: &mut Shell, presenter: &mut RowPresenter) -> Result<(), alloc::string::String> {
    let plan = hw.mode_plan(idx)?;
    let (nw, nh, np) = (plan.width as usize, plan.height as usize, plan.stride_bytes as usize / 4);
    // SEGURANCA: `plan` so existe se `surf + bytes` cabe na janela da abertura que o kernel mapeou a partir de fb.addr
    // (conferido em gpucore::scanout::plan); o plano "do firmware" e o proprio framebuffer do GRUB (surf 0, pitch do GRUB).
    let nbuf = unsafe { core::slice::from_raw_parts_mut((fb.addr as usize + plan.surf as usize) as *mut u32, np * nh) };
    nbuf.fill(0);
    unsafe { core::arch::x86_64::_mm_sfence(); }
    if let Err(e) = hw.mode_apply(idx, &plan) { fb_geometry_reset(fb, w, h, pitch_px, dst, denv, dcfg, shell, presenter); shell.set_display_mode_active(hw.mode_active()); return Err(e); }
    *w = nw; *h = nh; *pitch_px = np;
    *dst = nbuf;
    denv.panel = (nw, nh);
    // a interface e desenhada no proprio tamanho do buffer (copia 1:1); o escalador do hardware amplia ate o painel
    *dcfg = DisplayCfg { preset: None, aspect: display::Aspect::Panel, smooth: dcfg.smooth };
    shell.set_resolution(nw, nh);
    shell.set_display(*denv, *dcfg);
    presenter.invalidate();
    shell.set_display_mode_active(Some(idx));
    Ok(())
}

/// Volta a GUI ao framebuffer que o GRUB entregou (dimensoes, `dst`, resolucao interna e apresentador).
#[allow(clippy::too_many_arguments)]
fn fb_geometry_reset(fb: &FbDesc, w: &mut usize, h: &mut usize, pitch_px: &mut usize, dst: &mut &mut [u32], denv: &mut DisplayEnv, dcfg: &mut display::DisplayCfg, shell: &mut Shell, presenter: &mut RowPresenter) {
    *w = fb.width as usize; *h = fb.height as usize; *pitch_px = fb.pitch as usize / 4;
    // SEGURANCA: o kernel mapeou exatamente `pitch * height` bytes em `fb.addr` (e mais: a janela da abertura).
    *dst = unsafe { core::slice::from_raw_parts_mut(fb.addr as *mut u32, *pitch_px * *h) };
    dst.fill(0);
    denv.panel = (*w, *h);
    *dcfg = load_display_cfg();
    let (iw, ih) = display::choose(dcfg, denv);
    shell.set_resolution(iw, ih);
    shell.set_display(*denv, *dcfg);
    presenter.invalidate();
}

fn note(log: &mut Vec<String>, msg: alloc::string::String) {
    if log.len() >= 9 { log.remove(0); }
    log.push(alloc::format!("{:>4}s {}", sys::time_ms() / 1000, msg));
}

/// C3.72/C3.75/C3.84: le o snapshot do mapa de boot e a auditoria EFI pelas syscalls somente-leitura e grava os relatorios
/// `/downloads/efi-mmap-audit.txt` e `/downloads/mapa-memoria-boot.txt`. C3.120: chamada depois do primeiro quadro.
fn boot_reports() -> Vec<fer_core::shell::BootMapRegion> {
    // C3.72: lê o snapshot do mapa de boot pela syscall somente-leitura e salva TXT para inspeção.
    let mut boot_map: Vec<fer_core::shell::BootMapRegion> = Vec::new();
    let mut boot_report = alloc::format!("Fer {} — mapa de memória do boot (Multiboot2)\nMODO: somente leitura; nenhuma região foi mapeada ou alterada.\n", env!("CARGO_PKG_VERSION"));
    // C3.84: publica tipo e atributos do descritor EFI em arquivo acessivel no Fer.
    let mut efi_audit = fer_rt::sys::BootEfiMmapAudit::default();
    let efi_result = sys::boot_efi_mmap_audit(&mut efi_audit);
    let mut efi_report = alloc::format!("Fer {} — auditoria EFI Memory Map C3.84 (Multiboot2 tag 17)\nMODO: somente leitura; nao reclassifica nem libera memoria.\nALVO: 0x8bcde000..0x8bede000 (2 MiB; entrada Multiboot2 tipo 20).\n", env!("CARGO_PKG_VERSION"));
    if efi_result == 0 {
        efi_report.push_str(&alloc::format!("EFI-C384: tags={} efi_bs_not_terminated_tags={} descriptor_size={} descriptor_version={} descriptors={} trailing_bytes={} malformed_tags={} intersecting={}\n", efi_audit.tags, efi_audit.boot_services_tags, efi_audit.descriptor_size, efi_audit.descriptor_version, efi_audit.descriptors, efi_audit.trailing_bytes, efi_audit.malformed_tags, efi_audit.intersecting));
        if efi_audit.intersecting > 0 {
            let efi_type_name = match efi_audit.first_intersection_type {
                0 => "EfiReservedMemoryType", 1 => "EfiLoaderCode", 2 => "EfiLoaderData",
                3 => "EfiBootServicesCode", 4 => "EfiBootServicesData", 5 => "EfiRuntimeServicesCode",
                6 => "EfiRuntimeServicesData", 7 => "EfiConventionalMemory", 8 => "EfiUnusableMemory",
                9 => "EfiACPIReclaimMemory", 10 => "EfiACPIMemoryNVS", 11 => "EfiMemoryMappedIO",
                12 => "EfiMemoryMappedIOPortSpace", 13 => "EfiPalCode", _ => "EFI_TYPE_DESCONHECIDO",
            };
            let runtime_attr = (efi_audit.first_intersection_attributes & (1u64 << 63)) != 0;
            let exact_target = efi_audit.first_intersection_start == 0x8bcde000 && efi_audit.first_intersection_end == 0x8bede000;
            efi_report.push_str(&alloc::format!("EFI-C384-INTERSECTION: type={} ({}) start={:#018x} end={:#018x} attributes={:#018x} EFI_MEMORY_RUNTIME={} cobertura_exata={}\n", efi_audit.first_intersection_type, efi_type_name, efi_audit.first_intersection_start, efi_audit.first_intersection_end, efi_audit.first_intersection_attributes, runtime_attr, exact_target));
            if efi_audit.first_intersection_type == 5 || efi_audit.first_intersection_type == 6 || runtime_attr {
                efi_report.push_str("EFI-C384-RESULTADO: regiao associada a Runtime Services; preservar, nao recuperar como RAM livre.\n");
            } else if efi_audit.first_intersection_type == 3 || efi_audit.first_intersection_type == 4 {
                efi_report.push_str("EFI-C384-RESULTADO: tipo Boot Services; ExitBootServices nao indicado pela tag 18, mas ainda exige auditoria de reservas antes de qualquer recuperacao.\n");
            } else {
                efi_report.push_str("EFI-C384-RESULTADO: tipo EFI nao autoriza recuperacao; manter regiao protegida.\n");
            }
        } else if efi_audit.tags == 0 {
            efi_report.push_str("EFI-C384-RESULTADO: tag EFI mmap ausente; origem da regiao desconhecida; manter NAO_MAPEAR_NEM_ALOCAR.\n");
        } else {
            efi_report.push_str("EFI-C384-RESULTADO: nenhum descritor EFI sobrepoe o alvo; manter NAO_MAPEAR_NEM_ALOCAR.\n");
        }
        if efi_audit.tags > 1 || efi_audit.malformed_tags > 0 || efi_audit.trailing_bytes > 0 {
            efi_report.push_str("EFI-C384-ATENCAO: dados multiplos/incompletos/malformados; nenhuma conclusao de seguranca pode ser tomada.\n");
        }
    } else {
        efi_report.push_str(&alloc::format!("EFI-C384-INDISPONIVEL: syscall retornou {}; snapshot nao acessivel ao Ring 3.\n", efi_result));
    }
    efi_report.push_str("POLITICA: nenhum mapeamento, alocacao, DMA, bus-master, CE, reset ou envio de firmware foi executado.\n");
    touch::save_text("/downloads/efi-mmap-audit.txt", &efi_report);
    let mmap_count = sys::boot_mmap_count();
    let mut mmap_audit = fer_rt::sys::BootMmapAudit::default();
    let mmap_audit_result = sys::boot_mmap_audit(&mut mmap_audit);
    if mmap_audit_result == 0 {
        boot_report.push_str(&alloc::format!("MMAP-C375: tags={} entry_size={} version={} entradas_completas={} bytes_residuais={} tipos_desconhecidos={} bytes_desconhecidos={:#x}\n",
            mmap_audit.tags, mmap_audit.entry_size, mmap_audit.version, mmap_audit.entries, mmap_audit.trailing_bytes, mmap_audit.unknown_entries, mmap_audit.unknown_bytes));
        if mmap_audit.tags > 1 { boot_report.push_str("MMAP-C375_ATENCAO: multiplas tags mmap; nao mesclar automaticamente.\n"); }
        if mmap_audit.trailing_bytes != 0 { boot_report.push_str("MMAP-C375_ATENCAO: existem bytes residuais fora de entradas completas.\n"); }
        let mut unknown_ordinal = 0u32;
        while unknown_ordinal < mmap_audit.unknown_entries.min(8) {
            let mut raw = fer_rt::sys::BootMmapUnknown::default();
            let rr = sys::boot_mmap_unknown(unknown_ordinal, &mut raw);
            if rr != 0 { boot_report.push_str(&alloc::format!("MMAP-C377_ERRO: ordinal={} retorno={}\n", unknown_ordinal, rr)); break; }
            boot_report.push_str(&alloc::format!("MMAP-C377-UNKNOWN: indice={} tipo={} base={:#018x} tamanho={:#x} reservado={:#010x} entry_size={} origem=NAO_DETERMINADA; manter_NAO_MAPEAR_NEM_ALOCAR\n",
                raw.index, raw.kind, raw.base, raw.len, raw.reserved, raw.entry_size));
            unknown_ordinal += 1;
        }
    } else {
        boot_report.push_str(&alloc::format!("MMAP-C375_INDISPONIVEL: syscall retornou {}.\n", mmap_audit_result));
    }
    if mmap_count >= 0 {
        boot_report.push_str(&alloc::format!("entradas={}\n", mmap_count));
        for i in 0..(mmap_count as u32).min(64) {
            let mut e = fer_rt::sys::BootMmapEntry::default();
            let r = sys::boot_mmap_entry(i, &mut e);
            if r != 0 { boot_report.push_str(&alloc::format!("ERRO entrada {}: {}\n", i, r)); continue; }
            boot_map.push(fer_core::shell::BootMapRegion { base: e.base, len: e.len, kind: e.kind });
            let label = match e.kind { 1 => "RAM disponível", 2 => "reservada", 3 => "ACPI reclaim", 4 => "ACPI NVS", 5 => "memória defeituosa", _ => "outro" };
            boot_report.push_str(&alloc::format!("#{:02} tipo={} ({}) base={:#018x} tamanho={:#x} ({} KiB) fim={:#018x}\n", i, e.kind, label, e.base, e.len, e.len >> 10, e.base.saturating_add(e.len)));
        }
        let mut malformed = 0usize;
        for e in &boot_map {
            if e.len == 0 || e.base.checked_add(e.len).is_none() { malformed += 1; }
        }
        let audit = fer_core::shell::BootMapAudit::analyze(&boot_map);
        boot_report.push_str(&alloc::format!("resumo: entradas_lidas={} RAM_tipo1={}MiB reservada_tipo2={}MiB ACPI_reclaim_tipo3={}MiB ACPI_NVS_tipo4={}MiB RAM_defeituosa_tipo5={}MiB desconhecida={}MiB malformadas={}\n", boot_map.len(), audit.ram_bytes >> 20, audit.reserved_bytes >> 20, audit.acpi_reclaim_bytes >> 20, audit.acpi_nvs_bytes >> 20, audit.bad_ram_bytes >> 20, audit.unknown_bytes >> 20, malformed));
        boot_report.push_str(&alloc::format!("AUDITORIA_C374: status={} entradas={} tamanho_zero={} overflow_endereco={} tipo_desconhecido={} fora_de_ordem={} sobreposicoes={}\n", if audit.is_clean() { "LIMPO" } else { "ATENCAO" }, audit.entries, audit.zero_length, audit.address_overflow, audit.unknown_type, audit.unsorted, audit.overlaps.len()));
        for (index, kind, len) in &audit.unknown_regions {
            boot_report.push_str(&alloc::format!("TIPO_NAO_RECONHECIDO: regiao=#{:02} tipo={} tamanho={:#x} ({} KiB); politica=NAO_MAPEAR_NEM_ALOCAR; origem_precisa_ser_identificada\n", index, kind, len, len >> 10));
        }
        for (a, b) in &audit.overlaps {
            boot_report.push_str(&alloc::format!("SOBREPOSICAO: regioes #{} e #{}\n", a, b));
        }
    } else {
        boot_report.push_str(&alloc::format!("INACESSIVEL: syscall boot_mmap_count retornou {} (verifique CAP_PCI e a versão do kernel).\n", mmap_count));
    }
    touch::save_text("/downloads/mapa-memoria-boot.txt", &boot_report);
    println!("[fer] mapa de memoria do boot: {} entrada(s), relatorio /downloads/mapa-memoria-boot.txt", boot_map.len());
    boot_map
}

/// C3.121: formato do plano de video no framebuffer: ordem de cor do GRUB/UEFI e o mesmo brilho por software do
/// apresentador (0..=256), para o video e a interface ficarem com o mesmo escurecimento.
fn plane_format(fb: &FbDesc, bright: f32) -> mp3core::yuvplane::FbFormat {
    let b = ((if bright.is_finite() { bright } else { 1.0 }).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
    mp3core::yuvplane::FbFormat { red: fb.red_pos, green: fb.green_pos, blue: fb.blue_pos, brightness: b }
}

/// C3.177: o quadro do video vai ao plano NV12 por hardware, se a opcao esta ligada e da (superficie na GGTT, sem brilho
/// por software, reducao < 3x). `true` = o plano mostra o video e nada precisa ser escrito no framebuffer.
/// C3.183: esta interface foi recriada pelo kernel depois de a anterior cair? Grava `/downloads/gui-reinicio.txt` com
/// o motivo (e o panico, se foi um) e mostra um aviso.
fn restart_report(shell: &mut Shell) {
    let arg = fer_rt::rt::start_arg();
    if arg >> 63 != 1 { return; }
    let (n, fault, code) = ((arg >> 40) & 0xFF, (arg >> 16) & 1 == 1, arg & 0xFF);
    let why: String = if fault {
        match code {
            32 => "o watchdog do kernel a parou (mais de 30 s sem ceder o processador)".into(),
            14 => "falta de pagina (acesso a memoria invalida)".into(),
            13 => "falta de protecao geral".into(),
            6 => "instrucao invalida".into(),
            0 => "divisao por zero".into(),
            v => alloc::format!("falta (vetor {})", v),
        }
    } else if code == 101 { "panico (detalhes abaixo)".into() } else { alloc::format!("saiu com o codigo {}", code) };
    let panic_txt = if !fault && code == 101 { touch::load_text("/downloads/panico.txt").unwrap_or_default() } else { String::new() };
    touch::save_text("/downloads/gui-reinicio.txt", &alloc::format!("A interface do Fer caiu e o kernel a recriou ({}a vez de 3).\nmotivo: {}\n{}", n, why, panic_txt));
    println!("[fer] interface recriada pelo kernel ({}a vez): a anterior caiu por {}", n, why);
    shell.notify(alloc::format!("A interface caiu ({}) e foi reiniciada", why));
}

/// C3.182: um quadro do canvas `cv` (na rotacao `rot`) ja no formato e no tamanho FISICO da tela (`w` x `h`), em RAM:
/// as duas pontas da animacao de rotacao.
#[allow(clippy::too_many_arguments)]
fn phys_frame(cv: &Canvas, rot: u8, w: usize, h: usize, fmt: Fmt, bright: f32, smooth: bool, scratch: &mut Scratch) -> Vec<u32> {
    let mut out = alloc::vec![0u32; w * h];
    if (cv.w, cv.h) == if rot % 2 == 1 { (h, w) } else { (w, h) } { present_ex(cv, &mut out, w, fmt, rot, bright); }
    else { display::present_scaled_hole(cv, &mut out, w, fmt, rot, bright, w, h, smooth, scratch, None); }
    out
}

/// C22.9: espera a borda do vblank girando e devolve o instante dela (µs). Com o contador de quadros do painel: se ele
/// já andou desde a última borda vista, a volta chegou tarde (reancora pela contagem e volta na hora); senão gira até ele
/// andar (no máximo 25 ms). Sem contador: dorme/gira até o próximo instante da grade.
/// C22.9: até quando (µs do sistema) a leitura de blocos do pendrive pode ir nesta volta: o acordar da próxima borda
/// menos o desenho pendente (estimado) e uma folga. Sem âncora, sem prazo.
fn io_deadline(vp: &fer_core::vpace::VPace, redraw: bool, ui_est_us: u64) -> Option<u64> {
    let now = fer_rt::kernel_kit::system_time();
    let reserve = fer_core::vpace::PREWAKE_US + 1_000 + if redraw { ui_est_us } else { 0 };
    vp.next_vblank(now).map(|n| n.saturating_sub(reserve))
}

fn vblank_edge(vp: &mut fer_core::vpace::VPace, hw: Option<&mut gpu::Hw>, now: u64) -> u64 {
    use fer_rt::kernel_kit::system_time;
    match hw.filter(|h| h.vblank_ok() && vp.hw) {
        Some(h) => {
            let c0 = h.frame_count();
            if c0 == 0xFFFF_FFFF { vp.on_late(now, None); return vp.edge_us(); }
            if let Some(a) = vp.anchor_count() { if c0 != a && vp.anchored() { vp.on_late(now, Some(c0)); return vp.edge_us(); } }
            loop {
                let c = h.frame_count();
                let t = system_time();
                if c != c0 { vp.on_edge(t, Some(c), t.saturating_sub(now)); return t; }
                if t.saturating_sub(now) > 25_000 { vp.on_late(t, None); return vp.edge_us(); }
                core::hint::spin_loop();
            }
        }
        None => {
            // a borda que acabou de passar sem ser atendida: atende já (a volta acordou atrasada)
            if vp.missed_edge(now).is_some() { vp.on_late(now, None); return vp.edge_us(); }
            let target = vp.next_vblank(now).unwrap_or(now);
            if target > now + 300 { fer_rt::kernel_kit::snooze_until(target - 300); }
            while system_time() < target { core::hint::spin_loop(); }
            let t = system_time();
            vp.on_edge(target, None, t.saturating_sub(now));
            t
        }
    }
}

/// C22.10: agenda o próximo quadro pelo que o shell vai desenhar (área, passadas) e pelo que está acontecendo.
fn planejar_quadro(c: &mut Compasso, shell: &Shell, now: u64, input: bool, finger: bool) -> Plano {
    let (mpx, passadas) = shell.pending_work();
    let continuo = shell.is_animating();
    c.planejar(now, Pedido { mpx, passadas, imediato: input && !continuo, continuo, entrada: finger })
}

/// C22.10: a regra do feixe. Espera (girando se for pouco, dormindo se for mais) só até o feixe não cruzar as linhas
/// `[y0, y1)` durante a escrita; relê a linha do feixe a cada passo. Nunca mais que uma varredura. Devolve µs esperados.
fn esperar_feixe(c: &mut Compasso, hw: &mut gpu::Hw, y0: u32, y1: u32, escrita_us: u64, alvo: Option<u64>) -> u64 {
    use fer_rt::kernel_kit::system_time;
    let t0 = system_time();
    let teto = t0 + c.periodo_us + 2_000;
    loop {
        let now = system_time();
        let Some((l, k)) = hw.beam() else { break };
        c.ver_feixe(now, l, Some(k));
        match c.feixe(now, y0, y1, escrita_us, alvo) {
            Feixe::Agora => break,
            Feixe::Esperar(us) => {
                let ate = now + us;
                if ate >= teto { break; }
                // dorme até 1,3 ms antes (o acordar pode atrasar ~1 ms) e gira o resto: a cópia inteira tem só o vblank
                // (~0,5 ms) para começar à frente do feixe
                if us > 2_000 { fer_rt::kernel_kit::snooze_until(ate - 1_300); }
                while system_time() < ate { core::hint::spin_loop(); }
            }
        }
    }
    system_time().saturating_sub(t0)
}

fn try_overlay(video: &mut video::VideoPlay, hw: Option<&mut gpu::Hw>, r: (usize, usize, usize, usize), bright: f32, force: bool) -> bool {
    let Some(h) = hw else { return false };
    if !h.overlay_allowed() || bright < 0.99 || !video.remote() {
        if h.overlay_active() { h.overlay_hide(); video.overlay_shown(false); }
        return false;
    }
    if !(video.plane_pending() || force) { return h.overlay_active(); } // nada novo: o plano segue mostrando o ultimo
    match video.overlay_frame(true) {
        Some((gtt, src)) => {
            let ok = h.overlay_show(gtt, src, r);
            video.overlay_shown(ok);
            ok
        }
        None => { if h.overlay_active() { h.overlay_hide(); video.overlay_shown(false); } false }
    }
}

fn forward_app_pointer(apps: &mut fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell) {
    let (x, y) = shell.pointer();
    if let Some((pid, lx, ly, buttons)) = shell.external_app_pointer(x, y) {
        if buttons != 0 { let _ = apps.activate_surface(pid); let _ = shell.activate_external_app_surface(pid); }
        let mut p = [0u8; 5]; p[..2].copy_from_slice(&lx.to_le_bytes()); p[2..4].copy_from_slice(&ly.to_le_bytes()); p[4] = buttons;
        let _ = apps.send_to(pid, fer_rt::app_protocol::KIND_POINTER, &p);
    }
}
/// C30: manda ao app o tamanho que a superfície dele ocupa agora (para desenhar 1:1).
fn send_app_resize(apps: &fer_rt::app::AppManager, shell: &fer_core::shell::Shell, pid: u32) {
    if let Some((w, h, fs)) = shell.external_app_target_size(pid) {
        let mut p = [0u8; 5];
        p[..2].copy_from_slice(&w.to_le_bytes()); p[2..4].copy_from_slice(&h.to_le_bytes()); p[4] = fs as u8;
        let _ = apps.send_to(pid, fer_rt::app_protocol::KIND_RESIZE, &p);
    }
}
fn forward_app_key(apps: &fer_rt::app::AppManager, code: u16, pressed: bool) {
    if let Some(surface) = apps.active_surface() {
        let mut p = [0u8; 3]; p[..2].copy_from_slice(&code.to_le_bytes()); p[2] = pressed as u8;
        let _ = apps.send_to(surface.pid, fer_rt::app_protocol::KIND_KEY, &p);
    }
}
/// C3.184: quadro novo do navegador em processo proprio: confere a superficie no kernel e copia as linhas mudadas.
fn web_frame(apps: &fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell, pid: u32, f: (usize, usize, usize, usize, usize)) {
    let (w, h, stride, y0, y1) = f;
    let Some(s) = apps.surface_for_pid(pid) else { return };
    let (sw, sh) = (s.width as usize, s.height as usize);
    if stride != sw || w > sw || h > sh { return; }
    if sys::app_surface_validate(pid, s.va, sw * sh * 4).is_err() { return; }
    // SEGURANCA: o kernel acabou de confirmar que `va` e uma superficie de `sw`x`sh` pixels deste filho, mapeada aqui
    let src = unsafe { core::slice::from_raw_parts(s.va as *const u32, sw * sh) };
    shell.web_frame(w, h, stride, y0, y1, src);
}

fn refresh_app_surface(apps: &fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell, pid: u32) -> Result<(), i64> {
    let s = apps.surface_for_pid(pid).ok_or(-2i64)?;
    let bytes = s.width as usize * s.height as usize * 4;
    sys::app_surface_validate(pid, s.va, bytes)?;
    let src = unsafe { core::slice::from_raw_parts(s.va as *const u32, s.width as usize * s.height as usize) };
    let title = apps.title_for_pid(pid).map(String::from).unwrap_or_else(|| alloc::format!("Aplicativo {}", pid));
    shell.update_external_app_surface(pid, title, s.width as usize, s.height as usize, src);
    Ok(())
}

/// C3.192: a interface terminou de carregar (a animacao de boot pode fazer a ultima batida e chegar a 100%).
static BOOT_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// C3.192: toca a animacao de boot inteira, no tempo dela, direto no framebuffer. Roda numa thread propria enquanto a
/// thread principal monta a interface por tras; so termina quando a coreografia acabou (a tela fica preta).
fn boot_anim_main(addr: u64, w: usize, h: usize, pitch_px: usize, fmt: Fmt) -> i64 {
    let _ = fer_rt::kernel_kit::set_thread_priority(0, fer_rt::kernel_kit::B_DISPLAY_PRIORITY);
    // SEGURANCA: o kernel mapeou `pitch * height` bytes em `addr`; a thread principal nao toca no framebuffer ate esta
    // thread terminar (ela so cria o `dst` dela depois do `join`).
    let dst: &mut [u32] = unsafe { core::slice::from_raw_parts_mut(addr as *mut u32, pitch_px * h) };
    let mut boot = BootAnim::new(w, h);
    let mut cv = Canvas::new(w, h);
    let (t0, mut last, mut frames) = (sys::time_ms(), sys::time_ms(), 0i64);
    let mut phase = boot.phase();
    println!("[fer] boot: animacao iniciada ({:?})", phase);
    loop {
        if BOOT_READY.load(core::sync::atomic::Ordering::Acquire) { boot.set_ready(); }
        let now = sys::time_ms();
        boot.update(now.saturating_sub(last) as f32 / 1000.0);
        last = now;
        boot.render(&mut cv);
        present_ex(&cv, dst, pitch_px, fmt, 0, 1.0);
        frames += 1;
        if boot.phase() != phase {
            phase = boot.phase();
            println!("[fer] boot: {:?} em {} ms ({}%)", phase, sys::time_ms().saturating_sub(t0), boot.percent());
        }
        if boot.done() { break; }
        // ~60 quadros por segundo; o tempo da cena vem do relogio, nao do numero de quadros
        let spent = sys::time_ms().saturating_sub(now);
        sys::sleep_ms(16u64.saturating_sub(spent).max(1));
    }
    println!("[fer] boot: animacao terminou ({} quadros em {} ms)", frames, sys::time_ms().saturating_sub(t0));
    frames
}

fn main() -> u8 {
    let fb = match sys::fb_info() {
        Ok(d) if d.bpp == 32 => d,
        Ok(d) => { println!("[fer] framebuffer de {} bpp nao suportado", d.bpp); return 2; }
        Err(e) => { println!("[fer] sem framebuffer (errno {})", e); return 1; }
    };
    let (mut w, mut h, mut pitch_px) = (fb.width as usize, fb.height as usize, fb.pitch as usize / 4);
    // SEGURANCA: o kernel mapeou exatamente `pitch * height` bytes em `fb.addr` (RW, nao executavel).
    println!("[fer] tela {}x{} pitch {} cores R@{} G@{} B@{}", w, h, fb.pitch, fb.red_pos, fb.green_pos, fb.blue_pos);

    let t_boot = sys::time_ms();
    // C22.8: configurações moram em /config; na 1a partida depois da atualização, as antigas de /downloads vêm para cá
    // (antes de ler qualquer uma e antes de subir os serviços, que também leem /config).
    let mig = fer_rt::paths::migrate();
    if mig != fer_rt::paths::Report::default() {
        println!("[fer] configuracoes: {} movidas de /downloads para /config, {} sobras apagadas, {} falharam", mig.moved, mig.dropped, mig.failed);
    }
    // C3.192: a animacao de boot toca inteira, no tempo dela (~7,5 s), numa thread propria, enquanto esta thread monta a
    // interface por tras. O kernel deixou na tela o 1o quadro dela (flag em `FbDesc.reserved`), entao a troca nao aparece.
    // Ninguem pula a animacao; a interface aparece quando ela termina (ver o `join` antes do 1o quadro).
    let fmt = Fmt { red: fb.red_pos, green: fb.green_pos, blue: fb.blue_pos };
    println!("[fer] boot: {}", if fb.reserved & 1 != 0 { "o kernel deixou o 1o quadro da animacao na tela; a interface continua dele" } else { "o kernel nao desenhou nada; a animacao comeca agora" });
    let (fb_addr, aw, ah, apitch) = (fb.addr, w, h, pitch_px);
    let boot_thread = fer_rt::thread::spawn_with_stack(64 * 1024, move || boot_anim_main(fb_addr, aw, ah, apitch, fmt));
    if boot_thread.is_none() {
        // sem thread: toca aqui mesmo (a interface so comeca a carregar depois, como antes da C3.192)
        println!("[fer] boot: thread da animacao nao subiu; tocando antes de carregar a interface");
        BOOT_READY.store(true, core::sync::atomic::Ordering::Release);
        boot_anim_main(fb_addr, aw, ah, apitch, fmt);
    }
    // Resolucao: tela fisica = a do GRUB/UEFI; a interna vem da escolha salva (ou automatica) e e escalonada ao copiar.
    let mut denv = DisplayEnv { panel: (w, h), heap_limit: fer_rt::rt::heap_size() };
    let mut dcfg = load_display_cfg();
    let (iw0, ih0) = display::choose(&dcfg, &denv);
    println!("[fer] resolucao: tela {}x{}, interna {}x{} ({}), heap {} MiB", w, h, iw0, ih0, display::describe((iw0, ih0), &denv, 0), denv.heap_limit >> 20);
    // C3.120: o shell ja nasce com o papel de parede salvo (antes desenhava o padrao e depois o salvo).
    let (wp, wall_tag) = load_wallpaper();
    // C22.4: arquivo da foto em uso (o próximo vai no outro) e a gravação em andamento
    let mut wall_cur: Option<char> = if wp == fer_core::wallpaper::COUNT { Some(wall_tag) } else { None };
    let mut wall_writer: Option<prefs::WallWriter> = None;
    let mut shell = Shell::with_wallpaper(iw0, ih0, wp);
    if wp != fer_core::wallpaper::DEFAULT { println!("[fer] papel de parede: {} ({})", wp, if wp < fer_core::wallpaper::COUNT { fer_core::wallpaper::name(wp) } else { "foto" }); }
    // C22.4: a foto escolhida como papel de parede volta do disco (antes nunca era gravada)
    if wp == fer_core::wallpaper::COUNT {
        match prefs::load_wall_image(wall_tag) { Some(img) => shell.restore_wallpaper_image(img), None => println!("[fer] papel de parede: a foto gravada nao abriu; ficou o padrao") }
    }
    // C22.4: brilho e volume da última vez
    let saved_prefs = prefs::load_prefs();
    if let Some(p) = saved_prefs {
        shell.set_brightness(p.brightness());
        shell.set_volume_boost(p.reforco); // C27.5 (antes do volume)
        shell.set_envolvente(p.envolvente);
        shell.set_volume(p.volume_f());
        // C32: o estilo do sistema (Fer ou FerStyle) da última vez
        shell.set_style(p.estilo);
        let _ = shell.take_style_change();
        println!("[prefs] brilho {}% e volume {}% da ultima vez; estilo {}", p.brilho, p.volume, fer_core::theme::key(p.estilo));
    }
    let mut prefs_saver = prefs::PrefsSaver::new(saved_prefs);
    // C22.4: onde as configurações ficam; se a raiz não é o disco, a pessoa fica sabendo (antes era silencioso)
    let boot_kind = { let mut b = [0u8; 1024]; let n = sys::boot_info(&mut b).max(0) as usize; fer_core::shell::BootInfo::parse(core::str::from_utf8(&b[..n.min(b.len())]).unwrap_or("")) };
    let storage_text = boot_kind.storage_text();
    println!("[prefs] armazenamento: raiz={} {} ({})", boot_kind.root, if boot_kind.persists() { "PERSISTE" } else { "NAO persiste" }, storage_text);
    if !boot_kind.persists() && !boot_kind.live {
        shell.push_notice("As configurações não ficam gravadas", &storage_text);
    }
    // C3.183: scripts das paginas com prazo em tempo real (uma tecla, um timer ou um script nunca seguram a tela)
    fer_core::set_js_clock(sys::time_ms);
    // C3.183: o kernel recriou a interface porque a anterior caiu: registra por que e avisa
    restart_report(&mut shell);
    // C21: bateria e botões físicos no acpi-svc (processo próprio, supervisionado); antes o motor AML rodava aqui
    let mut acpi = servicos::Acpi::new();
    let mut bateria_auto = false;
    let crash_test = servicos::crash_test_list();
    let mut net_sup = fer_core::supervisor::Supervised::new("net-svc");
    let mut sup_next = 0u64;
    // teste de auto-recuperação: 1 = armado (o instante conta a partir de quando o serviço sobe)
    let mut crash_net_at = if crash_test.contains("net") { 1u64 } else { 0 };
    let mut crash_media_at = if crash_test.contains("media") { 1u64 } else { 0 };
    if !crash_test.is_empty() { println!("[supervisor] teste de auto-recuperacao: vai derrubar de proposito: {}", crash_test); }
    let som = som_rt::SomRt::new(som::Som::new());
    // C30: app .fer dono do banco de sons (jogo); apps que pediram tela cheia antes de mostrar a superfície
    let mut bank_owner: Option<u32> = None;
    let mut want_fullscreen: Vec<u32> = Vec::new();
    let mut grid8_pid: Option<u32> = None;
    let mut som_auto = false;
    let mut usb = usb::Usb::new();
    usb.selftest = servicos::crash_test_list().contains("usb");
    // C17: modulos da midia (kernel, GRUB UEFI, manifesto) para o Instalador
    let mut install_media = instalador::ModMedia::new();
    let mut stalls = stall::Stalls::new();
    // C3.134: threads auxiliares para o trabalho pesado de cada quadro (plano de video em faixas). Padrao: 2 (com a da
    // interface, 3 linhas de execucao nos 4 threads do Pentium 4415Y; sobra um para rede/midia). `/config/nucleos.cfg`
    // com `auxiliares=N` (0..=7) muda; 0 = tudo na thread da interface, como antes.
    let aux = touch::load_text(fer_rt::paths::NUCLEOS).and_then(|c| c.lines().find_map(|l| l.trim().strip_prefix("auxiliares=").and_then(|v| v.trim().parse::<u32>().ok()))).unwrap_or(2).min(7);
    // C3.176: a interface e as auxiliares do quadro em B_DISPLAY (15), acima dos decodificadores (10): quem poe o quadro
    // na tela nunca espera quem o produz (na C3.175 o decodificador em 20 passava na frente das faixas do plano)
    match fer_rt::kernel_kit::set_thread_priority(0, fer_rt::kernel_kit::B_DISPLAY_PRIORITY) {
        Ok(_) => println!("[fer] interface na prioridade {} (B_DISPLAY)", fer_rt::kernel_kit::B_DISPLAY_PRIORITY),
        Err(e) => println!("[fer] prioridade da interface recusada ({:?})", e),
    }
    // C22.3: os drivers em processo próprio (toque, som) ficam no último processador; a interface roda em qualquer um
    // (prender a interface fora dele fez o teclado e o mouse se perderem com 4 processadores no QEMU; a causa no
    // escalonador ainda não foi isolada, então a interface fica livre e só os drivers ficam presos)
    fer_rt::thread::set_helper_priority(Some(fer_rt::kernel_kit::B_DISPLAY_PRIORITY));
    let up = fer_rt::thread::Workers::start(&video::POOL, aux).started;
    fer_rt::thread::set_helper_priority(None);
    println!("[fer] nucleos: {} auxiliar(es) de quadro pedidas, {} criadas (threads do kernel)", aux, up);
    let mut thumb_next = 0u64;
    let mut scanner = media::Scanner::new();
    let mut playback = media::Playback::new();
    let mut video = video::VideoPlay::new();
    // C3.190: o video aberto saiu da tela (minimizado, outro app na frente): so muda o registro
    let mut video_hidden = false;
    // C22.9: vídeo preso ao vblank. `vpace` existe enquanto um vídeo toca no plano direto da tela; `video_vsync=0` em
    // /config/video.cfg desliga (volta à escolha a cada volta, como antes). `vpace_saved` = o ritmo do = o vídeo inteiro (vai para /downloads/video-ritmo.txt quando ele para)
    let vsync_video_cfg = !touch::load_text(fer_rt::paths::VIDEO).is_some_and(|t| t.lines().any(|l| l.trim() == "video_vsync=0"))
        && !compteste::cmdline_has("fer.video_vsync=0");
    let mut vpace: Option<fer_core::vpace::VPace> = None;
    let mut vpace_saved = true;
    let mut vdiag_ms = 0u64;
    // C22.9: relógio do vídeo filtrado (contínuo pelo tempo do sistema, puxado devagar para o do áudio)
    let mut vclock = fer_core::vpace::SmoothClock::default();
    // C22.9: estimativa (µs) de um desenho inteiro da interface + cópia, com o vídeo preso ao vblank (máximo que decai)
    let mut ui_est_us: u64 = 6_000;
    let mut vdiag_pick: Option<(f64, f64, f64)> = None;
    // a linha de 2 s com os relógios da escolha só no teste do ritmo (fer.test.video.ritmo=1)
    let vdiag_on = compteste::cmdline_has("fer.test.video.ritmo=1");
    let mut vidlib = vidlib::VidLib::new();
    let mut jobs = jobs::Jobs::new();
    // C3.159: inventario inicial dos pacotes instalados em /apps, sem executa-los.
    // O relatorio fica disponivel em /downloads/apps.txt para diagnostico enquanto
    // a tela grafica de gerenciamento e integrada ao shell.
    let mut app_manager = fer_rt::app::AppManager::new();
    let mut discovered_apps: Vec<fer_rt::app::AppInfo> = Vec::new();
    let mut app_report = alloc::format!("Fer — aplicativos instalados em /apps\n");
    match app_manager.discover() {
        Ok(apps) => {
            discovered_apps = apps;
            shell.set_installed_apps(discovered_apps.iter().map(|app| fer_core::shell::InstalledApp {
                path: app.path.clone(), name: app.name.clone(), icon: app.icon.clone(), version: app.version.clone(),
                running: app.state == fer_rt::app::AppState::Running,
                runtime_title: app_manager.title_for_path(&app.path),
            }).collect());
            println!("[apps] {} pacote(s) .fer encontrado(s) em /apps", discovered_apps.len());
            for app in &discovered_apps {
                let state = match app.state { fer_rt::app::AppState::Running => "Em execucao", fer_rt::app::AppState::Installed => "Instalado" };
                println!("[apps] {} {} v{} — {} ({})", app.icon, app.name, app.version, state, app.path);
                app_report.push_str(&alloc::format!("{}\t{}\tv{}\t{}\t{}\n", app.icon, app.name, app.version, state, app.path));
            }
        }
        Err(e) => {
            shell.set_installed_apps(Vec::new());
            println!("[apps] nao foi possivel listar /apps: {:?}", e);
            app_report.push_str(&alloc::format!("ERRO: {:?}\n", e));
        }
    }
    touch::save_text("/downloads/apps.txt", &app_report);
    // duas filas de drivers: essenciais (já validados no aparelho: só registrados) e experimentais (com quarentena)
    let mut drivers = drivercore::Registry::new();
    for n in ["tela", "toque", "som"] { drivers.register(n, drivercore::Tier::Essential); }
    for n in ["usb", "wifi"] { drivers.register(n, drivercore::Tier::Experimental); }
    let mut job_worst = 0u64;
    let mut drv_save = 0u64;
    let mut drv_runs = 0usize;
    let mut usb_started = false;
    let mut usb_next = 0u64;
    let mut fs_pending: Vec<(u32, alloc::string::String)> = Vec::new();
    let mut eject_pending: Vec<alloc::string::String> = Vec::new();
    let mut scan_note = alloc::string::String::new();
    let mut scan_busy = false;
    shell.set_display(denv, dcfg);
    if let Some(c) = load_lock_cfg() { shell.set_lock_cfg(c); let _ = shell.take_lock_change(); }
    // C25: modo de energia, economia automática e o painel com a tela apagada
    if let Some(c) = prefs::load_cfg(fer_rt::paths::ENERGIA, 128).and_then(|t| fer_core::shell::PowerCfg::parse(&t)) { shell.set_power_cfg(c); let _ = shell.take_power_change(); }
    // C25: a dica de energia que o kernel conhece (u32::MAX = ainda não mandada) e a última leitura de energia
    let mut power_hint_sent = u32::MAX;
    let mut tela_em_uso_ate = 0u64;
    let mut energy_prev: Option<sys::Energy> = None;
    // C22.4: teste de persistência (fer.test.persist=1): conta o que voltou do disco
    let mut persist_test = prefs::PersistTest::start(&shell, sys::time_ms());
    // C22.6: Wi-Fi ligado/desligado e a rede guardada (antes: todo boot começava desligado e sem rede)
    let mut wifi_auto = fer_core::wifi_auto::AutoWifi::new(prefs::load_cfg(fer_core::wifi_auto::CFG_FILE, 512).and_then(|t| fer_core::wifi_auto::WifiCfg::parse(&t)));
    println!("[fer] wi-fi guardado: {}{}", if wifi_auto.cfg.on { "ligado" } else { "desligado" }, if wifi_auto.cfg.has_net() { alloc::format!(", rede {}", wifi_auto.cfg.ssid) } else { alloc::string::String::new() });
    // C22.5: teste do tempo para o vídeo começar (fer.test.video=1)
    let mut video_test = videoteste::VideoTest::start(sys::time_ms());
    let mut comp_test = compteste::CompTest::start(sys::time_ms());
    {
        let lib: Vec<fer_core::shell::MusicTrack> = music_data::TRACKS.iter().filter_map(|&(a, al, t, d)| {
            fer_core::shell::analyze_wav(d).map(|(secs, peaks)| fer_core::shell::MusicTrack { artist: a.into(), album: al.into(), title: t.into(), secs, peaks, path: String::new() })
        }).collect();
        println!("[fer] musica: {} faixas na biblioteca (o som toca pelo driver HDA se ele iniciar)", lib.len());
        shell.set_music_library(lib);
    }
    // C3.152: restaura a sessao mantendo a tela de bloqueio ativa.
    if let Some((bytes, truncated)) = read_file(DESKTOP_SESSION_FILE, 4096) {
        if !truncated {
            if let Ok(snapshot) = core::str::from_utf8(&bytes) {
                if shell.restore_desktop_session(snapshot) {
                    println!("[fer] sessao do desktop restaurada: {} app(s)", shell.windows_open());
                }
            }
        } else {
            println!("[fer] sessao do desktop ignorada: arquivo excede o limite");
        }
    }
    let mut was_off = false;
    // Toque (Surface Go 1): procura o painel ELAN nos controladores I2C do chipset e grava /downloads/touch-diagnostico.txt.
    let tp = touch::init();
    // C22: teste de auto-recuperacao do toque/sensores em processo proprio
    if servicos::crash_test_list().contains("input") { touch::arm_crash_test(sys::time_ms() + 10_000); }
    // Video Intel (HD 615): so le e descreve o que o firmware deixou; grava /downloads/gpu-diagnostico.txt
    let mut gp = gpu::probe(&fb);
    // Primeiro ajuste de brilho por hardware (so existe com video.cfg brilho=1); falhou -> volta ao escurecimento por software.
    // C16: o cartao que ligava/desligava isto saiu de Configuracoes; vale o que esta em /config/video.cfg (brilho=1).
    let mut hw_ok = false;
    if let Some(h) = gp.hw.as_mut() { hw_ok = h.set_brightness(shell.brightness()); }
    // C3.173: troca de resolucao aguardando confirmacao: ate quando e para qual modo voltar.
    let mut mode_deadline: Option<(u64, Option<usize>)> = None;
    // O usuario ja tocou depois de uma troca de modo (confirma a resolucao nova).
    let mut tap_seen = false;
    // C3.120 (boot rapido): ACPI, Wi-Fi e audio sao so diagnosticos de leitura; rodam DEPOIS do primeiro quadro (ver
    // `late_stage` no laco). Ate la as Configuracoes mostram que a verificacao esta pendente.
    let pending = || (String::from("verificando (depois do primeiro quadro)"), Vec::<String>::new());
    let upd_cfg = instalador::config();
    shell.installer_configure(instalador::BUILD_ID, env!("CARGO_PKG_VERSION"), &upd_cfg.servers, instalador::public_key());
    shell.installer_set_auto(upd_cfg.auto, upd_cfg.every_min);
    println!("[instalador] atualizacao automatica: {} (a cada {} min); servidores: {}", if upd_cfg.auto { "ligada" } else { "desligada" }, upd_cfg.every_min, upd_cfg.servers.trim());
    println!("[instalador] build {}", if instalador::BUILD_ID.is_empty() { "(sem id)" } else { instalador::BUILD_ID });
    shell.set_system_info(SysInfo { version: env!("CARGO_PKG_VERSION").into(), caps: sys::caps() as u32, touch: tp.summary.clone(), touch_log: tp.log.clone(), gpu: gp.summary.clone(), gpu_log: gp.log.clone(), wifi: pending().0, wifi_log: pending().1, audio: pending().0, audio_log: pending().1, storage: storage_text.clone() });
    let mut touch = tp.touch;
    // C3.182: rotacao automatica (acelerometro pelo Intel ISH) e a animacao das trocas de rotacao
    let mut rotsens = rotacao::Rotacao::init(&mut shell);
    shell.set_rotation_animation(true);
    // C3.184: o navegador roda num processo proprio se o pacote existe (processo=0 em /config/navegador.cfg volta ao de
    // dentro da interface)
    let web_off = touch::load_text(fer_rt::paths::NAVEGADOR).is_some_and(|c| c.lines().any(|l| l.trim() == "processo=0"));
    // o modulo `web` do GRUB nao da para conferir sem lancar: liga, e se nem ele nem o pacote existirem a primeira
    // abertura volta ao navegador de dentro da interface
    shell.set_web_app_available(!web_off);
    let files_off = touch::load_text(fer_rt::paths::ARQUIVOS).is_some_and(|c| c.lines().any(|l| l.trim() == "processo=0"));
    shell.set_files_app_available(!files_off);
    println!("[arquivos] {}", if files_off { "dentro da interface (processo=0 em /config/arquivos.cfg)" } else { "em processo proprio (modulo files ou /apps/files-app.fer)" });
    let mut files_host = fileshost::FilesHost::new();
    let mut media_hosts = [fileshost::FilesHost::for_app(fileshost::Who::Media(MEDIA_APPS[0].0)), fileshost::FilesHost::for_app(fileshost::Who::Media(MEDIA_APPS[1].0))];
    // C3.191: o que a interface ainda deve a cada app separado (fila cheia no kernel nao e app morto)
    let (mut web_out, mut files_out, mut media_out) = (AppOutbox::new(), AppOutbox::new(), [AppOutbox::new(), AppOutbox::new()]);
    for (app, _, _, cfg, tag) in MEDIA_APPS {
        let off = touch::load_text(cfg).is_some_and(|c| c.lines().any(|l| l.trim() == "processo=0"));
        shell.remote_set_available(app, !off);
        println!("[{}] {}", tag, if off { alloc::format!("dentro da interface (processo=0 em {})", cfg) } else { "em processo proprio".into() });
    }
    let mut wifi_diag = WifiDiag { queue: Default::default(), running: None, missing: false };
    println!("[navegador] {}", if web_off { "dentro da interface (processo=0 em /config/navegador.cfg)" } else { "em processo proprio (modulo web ou /apps/web-app.fer)" });
    let mut ranim: Option<fer_core::rotanim::RotAnim> = None;
    let mut ranim_step = 1usize;
    let mut touch_down = false;
    // C3.80: evita transacoes I2C vazias a cada volta quando o painel esta ocioso.
    let mut next_touch_poll_ms = sys::time_ms();
    // toque sempre funcional: se o barramento I2C morrer (ou o painel nem tiver sido achado na partida) tenta de novo sozinho, com espera crescente
    let mut touch_dead = false;
    let mut touch_retry = 0u64;
    let mut touch_t0 = 0u64;
    // C22.7: o input-svc acorda a interface quando o dedo encosta (sinal leve; os relatórios vão pelo anel)
    // C27: a campainha chega pela VOLTA da interface, onde ela dorme (`ipc::wait`); antes era uma porta do Kernel Kit
    let wake_port = Some(());
    println!("[fer] rodovias: a interface dorme na propria volta (campainha do toque e do botao, respostas)");
    let mut wake_stats: (u32, u32, u64, u64) = (0, 0, 0, 0);
    let mut last_input_ms = 0u64;
    let mut touch_attempts = 0u32;
    let mut touch_recoveries = 0u32;
    let mut touch_log: Vec<alloc::string::String> = Vec::new();
    let mut silence = touch::Silence::new(sys::time_ms());
    let mut tlog: Vec<String> = Vec::new();
    let mut n_move = 0u32;
    let mut was_down = false;
    let mut mouse_btn = 0u8;
    let mut mouse_btn_prev = 0u8;
    make_default_folders();
    // C3.120: os relatorios de auditoria do mapa de memoria/EFI (texto + 2 arquivos) sobem depois do primeiro quadro.
    let mut boot_map: Vec<fer_core::shell::BootMapRegion> = Vec::new();
    let (mut last_rep_ms, mut last_rep_n, mut last_ptr) = (sys::time_ms(), 0u32, (0.0f32, 0.0f32));
    let mut evlog: Vec<String> = Vec::new();
    // C22.2: quando gravar o registro do toque (0 = nada pendente)
    let mut tlog_save_at = 0u64;
    evlog.push(alloc::format!("{:>4}s inicio: toque {}", sys::time_ms() / 1000, tp.summary));
    // hora: o RTC e lido uma vez e avancado pelo relogio do kernel (resolucao de 10 ms)
    let wall0 = sys::wall_time();
    let mono0 = sys::time_ms();
    match wall0 {
        Some(t) => { shell.set_unix_time(t); println!("[fer] relogio (RTC) {}", shell.civil().hhmm()); }
        None => println!("[fer] RTC indisponivel; relogio em 00:00"),
    }

    // C3.120: o `net-svc` (processo separado) e lancado depois do primeiro quadro; pedidos do navegador esperam na fila.
    let mut net: Option<Net> = None;
    // C3.184: endpoint da rede passado ao navegador em processo proprio
    let mut web_net_ep = 0u32;
    let mut late_stage = 0u8;
    let last = sys::time_ms();
    let mut last_session_save = last;
    let mut last_session_snapshot = shell.desktop_session_snapshot();
    let mut console_at = 0u64;
    let mut last_screen = shell.screen();
    let mut frames = 0u32;
    let (mut last_rot, mut last_pct) = (shell.rotation(), 100u32);
    let mut last_state: (fer_core::shell::Screen, Option<fer_core::icons::AppId>, usize) = (fer_core::shell::Screen::Lock, None, usize::MAX);
    let mut first = true;
    // O heap do Fer (32 MiB) fica a ~2 MiB do limite ao girar a tela; o modo incremental reteria +4 MiB e,
    // alem disso, nao venceu em nenhuma medicao (QEMU/TCG). Fica desligado ate haver ganho medido em hardware real.
    // Por linhas: so escreve no framebuffer as linhas que mudaram e guarda ~6 KiB (o incremental antigo retinha 4 MiB e estourava o heap)
    let mut presenter = RowPresenter::new();
    // C22.10: o Compasso, relógio de quadros único da interface (docs/STATUS-C22.10.md): um quadro por varredura, começado
    // o mais tarde possível para ficar pronto no vblank alvo, animação calculada para o instante em que aparece, cadência
    // estável quando não cabe e a regra do feixe na cópia. `compasso=0` em /config/video.cfg ou `fer.compasso=0` na linha
    // do kernel volta ao laço da C22.9 (desenha a cada volta; o Compasso só mede).
    let compasso_on = !compteste::cmdline_has("fer.compasso=0") && video_cfg_get("compasso").as_deref() != Some("0");
    let mut compasso = {
        let (period, geo) = match gp.hw.as_mut() {
            Some(hw) => (hw.frame_period_us(), hw.v_timing().map(|(a, t)| fer_core::compasso::Varredura { ativas: a, total: t })),
            None => (16_667, None),
        };
        println!("[fer] Compasso {}: periodo {} us, varredura {}", if compasso_on { "ligado" } else { "so medindo (compasso=0)" }, period,
            geo.map_or(alloc::string::String::from("desconhecida (grade pelo relogio)"), |g| alloc::format!("{} de {} linhas", g.ativas, g.total)));
        Compasso::new(period, geo)
    };
    // quando a decisão do quadro agendado foi tomada (µs) e se chegou entrada desde o último quadro
    let mut plano_em = 0u64;
    let mut input_since_frame = false;
    // C3.192: a interface esta pronta por tras; a animacao faz a ultima batida, chega a 100% e apaga. So entao a interface
    // toca no framebuffer (troca de modo, medida de escrita, 1o quadro).
    BOOT_READY.store(true, core::sync::atomic::Ordering::Release);
    println!("[fer] boot: interface pronta em {} ms; esperando a animacao terminar", sys::time_ms().saturating_sub(t_boot));
    if let Some(t) = boot_thread { let _ = t.join(); }
    // toques e teclas durante a animacao nao viram cliques na interface
    { let mut junk = [Event::Key { code: 0, pressed: false }; 32]; let mut n = 0; while sys::input_poll(&mut junk) > 0 && n < 64 { n += 1; } }
    // SEGURANCA: o kernel mapeou exatamente `pitch * height` bytes em `fb.addr` (RW, nao executavel).
    let mut dst: &mut [u32] = unsafe { core::slice::from_raw_parts_mut(fb.addr as *mut u32, pitch_px * h) };
    // C3.120 (boot rapido): a velocidade de escrita no framebuffer e do hardware, nao muda de uma partida para outra.
    // Mede so na primeira partida (sem o relatorio) ou se `video.cfg` pedir `medir_escrita=1`.
    if touch::load_text("/downloads/video-escrita.txt").is_none() || touch::load_text(VIDEO_FILE).is_some_and(|c| c.lines().any(|l| l.trim() == "medir_escrita=1")) {
        fb_write_bench(dst);
    } else {
        println!("[video] escrita no framebuffer: ja medida (/downloads/video-escrita.txt); pulada no boot");
    }
    // C3.173: modos do driver Intel (Configuracoes -> Tela -> Resolucao) e as operacoes pedidas em video.cfg na partida:
    // `modeset=1` reinicializa a saida eDP pelo driver do Fer (modeset completo com treinamento do enlace) e `modo=LxA`
    // volta a resolucao confirmada antes. Cada uma tem um marcador: se a partida anterior travou nela, e pulada.
    if let Some(hw) = gp.hw.as_mut() {
        if video_cfg_get("modeset").as_deref() == Some("1") {
            if touch::load_text(gpu::MODESET_MARK).is_some_and(|t| t.starts_with("(aplicando")) {
                println!("[video] modeset na partida: PULADO (a partida anterior travou nele; apague {} para tentar de novo)", gpu::MODESET_MARK);
            } else {
                let (ok, msg) = hw.full_modeset(None);
                println!("[video] modeset na partida: {} — {}", if ok { "ok" } else { "falhou" }, msg);
            }
        }
        if let Some(want) = video_cfg_get("modo") {
            let size = want.split_once('x').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)));
            match size.and_then(|(mw, mh)| hw.mode_index(mw, mh)) {
                _ if touch::load_text(gpu::MODE_MARK).is_some_and(|t| t.starts_with("(aplicando")) => println!("[video] modo {} na partida: PULADO (a partida anterior travou ao aplicar)", want),
                Some(i) if Some(i) != hw.mode_active() => {
                    touch::save_text(gpu::MODE_MARK, "(aplicando a resolucao salva — se este texto nao mudar, a partida travou)\n");
                    match apply_mode(hw, i, &fb, &mut w, &mut h, &mut pitch_px, &mut dst, &mut denv, &mut dcfg, &mut shell, &mut presenter) {
                        Ok(()) => println!("[video] modo {} restaurado na partida", want),
                        Err(e) => println!("[video] modo {} na partida falhou: {}", want, e),
                    }
                    touch::save_text(gpu::MODE_MARK, "ok\n");
                }
                Some(_) => {}
                None => println!("[video] modo salvo {} nao existe neste painel; ignorado", want),
            }
        }
        shell.set_display_modes(hw.shell_modes(), hw.mode_active(), hw.display_info());
        hw.save_report();
        println!("[video] driver: {} modo(s); {}", hw.shell_modes().len(), hw.display_info());
    }
    // C3.121: retangulo fisico do plano de video no ultimo quadro apresentado (None = video pelo canvas ou sem video)
    let mut last_plane_phys: Option<(usize, usize, usize, usize)> = None;
    // C3.176: App Server dono da tela. Com ele aberto, a interface vai para uma area (camada de baixo) e ele compoe a
    // tela; `dono=gui` em /config/tela.cfg mantem a GUI dona da tela (o App Server fica numa janela, como na C3.175)
    let desk_enabled = !touch::load_text(fer_rt::paths::TELA).is_some_and(|c| c.lines().any(|l| l.trim() == "dono=gui"));
    let mut desk: Option<desk::DeskClient> = None;
    // C22.8: o display-svc nasce no boot (módulo `display`) e fica dono da tela; sem janela de aplicativo ele avisa pelo
    // mapa e a interface apresenta direto na tela (sem cópia extra). `desk_direct` = o último estado visto.
    // C22.9: `None` = ainda não visto (o primeiro estado sempre é registrado: se uma janela abriu antes da primeira
    // olhada, antes o "janela aberta" igualava o valor inicial e não era registrado)
    let mut desk_direct: Option<bool> = None;
    // `fer.compositor=0` na linha do kernel: nao inicia o compositor (a interface fica dona da tela, como antes)
    let mut display_spawned = compteste::cmdline_has("fer.compositor=0");
    if display_spawned { println!("[fer] compositor desligado (fer.compositor=0): a interface fica dona da tela"); }
    let (mut desk_next_try, mut desk_refusals) = (0u64, 0u32);
    // C3.123: ritmo do laço: em interação, trabalho de fundo pesado espera (com teto); mede a latência entrada -> tela
    let mut pacer = fer_core::pacer::Pacer::new();
    let mut pacer_at = 0u64;
    let mut pacer_log: Vec<String> = Vec::new();
    let mut scratch = Scratch::default();
    let (mut pres_ms, mut pres_px) = (0u64, 0u64);
    let (mut render_ms, mut perf_saved) = (0u64, false);
    let mut evs = [Event::Key { code: 0, pressed: false }; 32];
    // Monitor: janela de ~0,5 s com tempos em ciclos de TSC (o relogio do kernel so tem 10 ms de resolucao)
    let (mut acc, mut hist, mut win_ms0, mut win_tsc0) = (Acc::default(), Vec::<f32>::new(), sys::time_ms(), tsc());
    let (mut cal_ms0, mut cal_tsc0) = (sys::time_ms(), tsc());
    let (mut prev_polls, mut prev_empty) = (0u32, 0u32);
    // C22.9: ciclos de TSC por ms (recalibrado a cada janela do Monitor), o retrato anterior do processador e os quadros
    // parciais já contados
    let mut tsc_khz = 1_600_000f32;
    let mut cpu_prev = sys::cpu_stats();
    let mut idle_prev = sys::cpu_idle();
    // C22.9: tempo de processador de cada processo na janela anterior (pid -> µs) e quando foi lido
    let mut proc_prev: alloc::collections::BTreeMap<u32, u64> = alloc::collections::BTreeMap::new();
    let mut proc_prev_us = fer_rt::kernel_kit::system_time();
    let mut partial_prev = 0u64;
    let mut perf_file_at = 0u64;
    // C22.9: quadros pedidos pelos números novos do próprio Monitor (contados na janela seguinte)
    let mut why_monitor = 0u32;
    loop {
        // ---- C3.176: entregar/retomar a tela (App Server) ----
        {
            let now_d = sys::time_ms();
            let geom: desk::Geometry = (w, h, pitch_px, (dst.as_ptr() as usize).wrapping_sub(fb.addr as usize));
            let fits = shell.rotation() % 4 == 0 && { let c = shell.canvas(); (c.w, c.h) == (w, h) };
            let bright_u = (((if hw_ok { 1.0 } else { shell.brightness() }) as f32).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
            let lost = match desk.as_mut() { Some(d) => !fits || d.geom != geom || !d.alive(now_d), None => false };
            if lost {
                println!("[fer] a tela volta para a GUI (App Server fechou, ou a tela mudou de tamanho/rotacao)");
                desk = None;
                presenter.invalidate();
                shell.request_redraw();
                desk_next_try = now_d + 1000;
            } else if let Some(d) = desk.as_mut() {
                d.set_format((fb.red_pos, fb.green_pos, fb.blue_pos, bright_u));
            } else if desk_enabled && fits && now_d >= desk_next_try {
                desk_next_try = now_d + 500;
                if !display_spawned && fer_rt::kernel_kit::Port::find(fer_window::proto::SERVER_PORT).is_err() {
                    display_spawned = true;
                    match sys::spawn(PROG_DISPLAY, DISPLAY_CAPS, fer_rt::app_protocol::TO_PARENT) {
                        Ok((pid, _)) => println!("[fer] display-svc (compositor) iniciado: pid {}; fica dono da tela, a interface escreve direto enquanto nao houver janelas", pid),
                        Err(e) => println!("[fer] display-svc indisponivel (modulo 'display' ausente?): {:?}; a interface segue dona da tela", e),
                    }
                }
                if fer_rt::kernel_kit::Port::find(fer_window::proto::SERVER_PORT).is_ok() {
                    match desk::DeskClient::attach(geom, (fb.red_pos, fb.green_pos, fb.blue_pos, bright_u)) {
                        Ok(d) => {
                            println!("[fer] App Server e o dono da tela ({}x{}); a interface e a camada de baixo, o video vai direto (overlay)", w, h);
                            desk = Some(d);
                            desk_refusals = 0;
                            presenter.invalidate();
                            shell.request_redraw();
                            // se ele chegou a aparecer como janela da GUI, a janela sai (agora ele e a tela)
                            let pids: Vec<u32> = app_manager.running().iter().map(|p| p.pid).filter(|&p| app_manager.title_for_pid(p) == Some("App Server")).collect();
                            for p in pids { shell.remove_external_app_surface(p); }
                        }
                        Err(e) => {
                            desk_refusals += 1;
                            if desk_refusals <= 3 { println!("[fer] App Server nao aceitou a tela: {}", e); }
                            desk_next_try = now_d + if desk_refusals > 3 { 30_000 } else { 3_000 };
                        }
                    }
                }
            }
        }
        let t_loop = tsc();
        // C22.10: a fase da varredura a cada volta, sem girar: a linha do feixe (exata) ou o contador de quadros
        {
            let now_c = fer_rt::kernel_kit::system_time();
            if let Some(hw) = gp.hw.as_mut() {
                match hw.beam() {
                    Some((line, count)) => compasso.ver_feixe(now_c, line, Some(count)),
                    None => if hw.vblank_ok() { let c = hw.frame_count(); compasso.ver_contador(now_c, c); },
                }
            }
            shell.set_clock_lead(compasso.adiantamento(now_c));
        }
        // C22.9: a volta do vblank vem PRIMEIRO: o laço acorda 1,6 ms antes do vblank e vai direto à borda, escolhe o
        // quadro e o copia; o toque, a rede, a interface vêm depois. (No meio do laço, o trabalho antes da parte do vídeo
        // fazia a volta chegar depois da borda.)
        let mut vturn_done = false;
        let mut ui_budget_defer = false;
        if let Some(r) = last_plane_phys.filter(|_| !shell.screen_off() && !jobs.busy() && video.active()) {
            if let Some(vp) = vpace.as_mut().filter(|v| v.locked) {
                let now = fer_rt::kernel_kit::system_time();
                if vp.due(now) {
                    let tv = tsc();
                    let edge = vblank_edge(vp, gp.hw.as_mut(), now);
                    let src = som.lock().audio_clock_now(); // só o do áudio (o do player já é o tempo do sistema)
                    let smooth = src.map(|a| vclock.update(a, fer_rt::kernel_kit::system_time()));
                    video.set_pick(video::Pick { now: true, smooth, bias: vp.bias(), defer_io: true });
                    video.service(&mut shell, &mut usb, false);
                    vdiag_pick = video.picked.map(|p| (p.0, p.1, vp.bias()));
                    if let Some((pts, tp)) = video.picked { vp.note_pick(pts, tp, edge); }
                    if video.plane_pending() {
                        let tb = tsc();
                        let bright = if hw_ok { 1.0 } else { shell.brightness() };
                        if !try_overlay(&mut video, gp.hw.as_mut(), r, bright, false) {
                            video.blit_plane(dst, pitch_px, r, plane_format(&fb, bright), false);
                            unsafe { core::arch::x86_64::_mm_sfence(); }
                        }
                        vp.note_blit(tsc().wrapping_sub(tb) as f32 / tsc_khz);
                    }
                    // C22.9: os blocos do pendrive leem só até sobrar o tempo do desenho pendente antes da próxima borda
                    video.set_io_deadline(io_deadline(vp, shell.needs_redraw(), ui_est_us));
                    video.late_work(&mut usb);
                    acc.video += tsc().wrapping_sub(tv);
                    vturn_done = true;
                }
            }
        }
        let mut mark = tsc();
        macro_rules! lap { () => {{ let n = tsc(); let d = n.wrapping_sub(mark); mark = n; d }}; }
        let pm_touch = PartMark::new(shell.needs_redraw());
        // ---- recuperação do toque ----
        // C22.6: a procura vai sem parar a interface (antes: até 5,5 s muda a cada tentativa sem painel)
        let touch_result = if (touch_dead || touch.is_none()) && touch::retry_pending() { touch::retry_poll() }
            else if (touch_dead || touch.is_none()) && sys::time_ms() >= touch_retry {
                touch_attempts += 1;
                touch_t0 = sys::time_ms();
                if touch::retry_begin(touch.is_some()) { None } else {
                    // o serviço não está de pé: o caminho antigo (recria o input-svc e procura)
                    let mut lg: Vec<alloc::string::String> = Vec::new();
                    let ok = match touch.as_mut() {
                        Some(t) => t.recover(&mut lg),
                        None => { let p = touch::init(); lg.push(alloc::format!("nova procura do painel: {}", p.summary)); touch = p.touch; touch.is_some() }
                    };
                    Some((ok, lg, None))
                }
            } else { None };
        if let Some((ok, mut lg, found)) = touch_result {
            if found.is_some() { touch = found; }
            let ms = sys::time_ms().saturating_sub(touch_t0);
            lg.push(alloc::format!("tentativa {} em {} ms: {}", touch_attempts, ms, if ok { "TOQUE VOLTOU" } else { "ainda sem toque" }));
            for l in lg.iter().rev().take(6).rev() { println!("[toque] {}", l); }
            touch_log.extend(lg.into_iter().filter(|l| l.contains("tentativa") || l.contains("nova procura") || l.contains("TELA DE TOQUE") || l.contains("falhou") || l.contains("nenhum")));
            while touch_log.len() > 40 { touch_log.remove(0); }
            touch::save_text("/downloads/toque-recuperacao.txt", &alloc::format!("Recuperacao automatica do toque: {} tentativas, {} recuperacoes\n{}\n", touch_attempts, touch_recoveries, touch_log.join("\n")));
            if ok {
                touch_dead = false; touch_recoveries += 1; touch_attempts = 0; touch_down = false; was_down = false;
                if let Some(t) = touch.as_mut() { t.force_up(); }
                next_touch_poll_ms = sys::time_ms();
                shell.button_state(0);
                note(&mut evlog, alloc::format!("toque recuperado automaticamente ({} vez(es))", touch_recoveries));
            } else if touch_attempts >= 3 && touch_log.iter().rev().take(4).any(|l| l.contains("nenhum controlador I2C")) {
                // C27.3: o aparelho nem tem o controlador I2C do painel (o QEMU, um PC sem tela de toque): procurar a cada 15 s
                // para sempre só gastava disco e processador (cada procura regrava os diagnósticos). Procura de novo ao
                // acordar a tela ou num botão, como antes
                touch_retry = u64::MAX;
                println!("[toque] sem controlador I2C neste aparelho: novas procuras so ao acordar a tela");
            } else {
                // espera crescente: 0,5 s, 1 s, 2 s, 4 s, 8 s ... no máximo 15 s
                touch_retry = sys::time_ms() + (500u64 << touch_attempts.min(5)).min(15_000);
            }
        }
        if sys::time_ms() >= next_touch_poll_ms {
            if let Some(t) = touch.as_mut().filter(|_| !touch_dead) {
                let tp0 = tsc();
                // C22.7: **coalescência por quadro**: a cada volta da tela, TUDO o que o input-svc deixou no anel (os
                // movimentos seguidos já chegam juntados no mais novo; toca/solta na ordem). Antes era um relatório por
                // consulta, uma consulta a cada 8–20 ms: um toque rápido (toca, move, solta) levava 3 consultas.
                for _ in 0..32 {
                let polled = t.poll();
                acc.polls += 1; acc.poll_ticks += tsc().wrapping_sub(tp0);
                if matches!(polled, Ok(None)) { break; }
                let failed = polled.is_err();
                match polled {
                    Ok(Some(p)) => {
                        let (x, y) = touch::to_screen(p, (w, h), shell.physical_size(), shell.rotation());
                        // registro dos ultimos eventos (para diagnostico do arrastar); regravado a cada "dedo levantado"
                        if tlog.len() >= 300 { tlog.remove(0); }
                        tlog.push(alloc::format!("{} ms: {} painel({},{}) tela({:.0},{:.0}) rot {}", sys::time_ms(), if p.down { "toca " } else { "solta" }, p.x, p.y, x, y, shell.rotation()));
                        silence.report(sys::time_ms());
                        // C22.2: o registro vai para o disco DEPOIS de soltar (com o dedo parado), nunca no meio do arrasto:
                        // gravar arquivo a cada 40 relatórios parava o laço no meio do "arrastar para desbloquear"
                        if !p.down { tlog_save_at = sys::time_ms() + 800; }
                        pacer.note_input(sys::time_ms());
                        input_since_frame = true;
                        // C3.176: numa janela do App Server (dono da tela), o toque e dele
                        if !desk.as_mut().is_some_and(|d| d.route_pointer(x, y, p.down as u8)) {
                            shell.pointer_move(x, y);
                            shell.button_state(p.down as u8);
                            forward_app_pointer(&mut app_manager, &mut shell);
                        }
                        touch_down = p.down;
                        last_ptr = (x, y);
                        if p.down && !was_down { tap_seen = true; }
                        else if p.down { n_move += 1; }
                        if p.down != was_down || n_move % 8 == 1 { note(&mut evlog, alloc::format!("toque {} painel({},{}) tela({:.0},{:.0})", if p.down { "TOCA/ARRASTA" } else { "SOLTA" }, p.x, p.y, x, y)); }
                        was_down = p.down;
                    }
                    Ok(None) => {}
                    Err(()) => {
                        println!("[toque] barramento I2C parou de responder; tentando recuperar sozinho");
                        note(&mut evlog, "ERRO: barramento I2C parou de responder; recuperando".into());
                        drivers.report("toque", sys::time_ms(), 0, false, "barramento I2C parou");
                        touch_dead = true; touch_retry = sys::time_ms() + 300; touch_attempts = 0; touch_down = false; was_down = false;
                        shell.button_state(0);
                    }
                }
                if failed { break; }
                }
                last_input_ms = last_input_ms.max(if touch_down { sys::time_ms() } else { 0 });
            }
            // C22.7: a cada volta (a volta já espera o quadro/o sono); ler o anel é memória compartilhada, sem syscall por relatório
            next_touch_poll_ms = sys::time_ms();
        }
        // C24: com painel de toque, "Nunca apagar" vira 10 min (o toque mudo tem saída: apagar e acordar pelo botão)
        shell.set_touch_guard(touch.is_some());
        // toque MUDO (sem erro, so leituras vazias): outra entrada depois do ultimo toque prova que o painel travou -> reabre
        if touch.is_some() && !touch_dead {
            if let Some(sil) = silence.check(sys::time_ms(), shell.idle_seconds(), touch_down) {
                let m = alloc::format!("reabertura preventiva #{}: painel calado ha {:.0} s mas houve outra entrada ha {:.0} s", silence.rearms, sil, shell.idle_seconds());
                println!("[toque] {}", m);
                touch_log.push(m.clone()); note(&mut evlog, m);
                touch_dead = true; touch_retry = sys::time_ms(); touch_attempts = 0; touch_down = false; was_down = false;
                shell.button_state(0);
            }
        }
        // C22.7: com vídeo tocando, o registro do toque espera (gravar no disco no meio do vídeo dava um soluço)
        if tlog_save_at != 0 && !touch_down && sys::time_ms() >= tlog_save_at && shell.video_clock().is_none() {
            tlog_save_at = 0;
            if let Some(t) = touch.as_ref() {
                let (po, em, er, re) = t.stats();
                let mut txt = alloc::format!("leituras {} vazias {} erros {} relatorios {}\ntela {}x{}\n", po, em, er, re, w, h);
                for l in &tlog { txt.push_str(l); txt.push('\n'); }
                touch::save_text("/downloads/toque-eventos.txt", &txt);
            }
        }
        pm_touch.end(&mut acc, P_TOUCH, shell.needs_redraw());
        acc.touch += lap!();
        // C3.182: sensor de rotacao (consulta a campainha do ISH; a partida do firmware corre aos poucos aqui)
        rotsens.poll(&mut shell, sys::time_ms());
        // O painel nao manda "levantou" (visto no teste real: 'soltos 0' com dezenas de movimentos): sem relatorios por 120 ms = soltou.
        if let Some(t) = touch.as_mut() {
            let rn = t.stats().3;
            if rn != last_rep_n { last_rep_n = rn; last_rep_ms = sys::time_ms(); }
            // C22.2: quem solta por tempo é o input-svc (120 ms, lá onde o painel é lido); aqui fica só a rede de
            // segurança, se o serviço sumir com o dedo na tela
            if touch_down && sys::time_ms().saturating_sub(last_rep_ms) > 600 && !t.pending() {
                if !desk.as_mut().is_some_and(|d| d.route_pointer(last_ptr.0, last_ptr.1, 0)) {
                    shell.pointer_move(last_ptr.0, last_ptr.1);
                    shell.button_state(0);
                    forward_app_pointer(&mut app_manager, &mut shell);
                }
                t.force_up();
                touch_down = false; was_down = false;
                note(&mut evlog, alloc::format!("toque SOLTA por tempo (600 ms sem relatorios: rede de seguranca) tela({:.0},{:.0})", last_ptr.0, last_ptr.1));
                if touch::test_mode() { println!("[toque] teste: a interface soltou por tempo (nao devia)"); }
            }
        }
        // (C3.103) o monitor do sistema não aparece mais na tela de bloqueio; o diagnóstico continua nos arquivos de /downloads
        acc.update += lap!();
        let pm_input = PartMark::new(shell.needs_redraw());
        let n = sys::input_poll(&mut evs);
        if n > 0 { pacer.note_input(sys::time_ms()); last_input_ms = sys::time_ms(); input_since_frame = true; }
        for e in &evs[..n] {
            match *e {
                Event::Key { code, pressed } => {
                    if pressed { tap_seen = true; note(&mut evlog, alloc::format!("tecla {:#x}", code)); }
                    // C3.176: com o foco numa janela do App Server, a tecla e dela
                    // C17: a tecla Windows/Super e da interface (volta ao inicio), nunca do app da frente
                    // C18: Scroll Lock = pulso (nao faz nada; so prova que o laco da interface esta lendo a entrada)
                    if code == 0x46 { if pressed { println!("[fer] vivo em {} ms", sys::time_ms()); } }
                    else if matches!(code, 0x15B | 0x15C) { shell.raw_key(code, pressed); }
                    else if !desk.as_mut().is_some_and(|d| d.route_key(code, pressed)) { forward_app_key(&app_manager, code, pressed); shell.raw_key(code, pressed) }
                }
                Event::Mouse { dx, dy, buttons } => {
                    if buttons & 1 != 0 && mouse_btn & 1 == 0 { tap_seen = true; }
                    if buttons != mouse_btn { note(&mut evlog, alloc::format!("mouse botoes {:#x}", buttons)); mouse_btn = buttons; }
                    shell.pointer_move_rel(dx as f32, dy as f32);
                    let (mx, my) = shell.pointer();
                    if buttons & 1 != 0 && mouse_btn_prev & 1 == 0 { println!("[fer] toque do mouse em ({}, {})", mx as i32, my as i32); }
                    mouse_btn_prev = buttons;
                    if !desk.as_mut().is_some_and(|d| d.route_pointer(mx, my, buttons)) {
                        shell.button_state(buttons);
                        forward_app_pointer(&mut app_manager, &mut shell);
                    }
                }
            }
        }
        // C18: o que nao coube na porta do App Server vai agora (sem esperar)
        if let Some(d) = desk.as_mut() { d.flush(); }
        pm_input.end(&mut acc, P_INPUT, shell.needs_redraw());
        acc.input += lap!();
        let now = sys::time_ms();
        let pm = PartMark::new(shell.needs_redraw());
        if let Some(n) = net.as_mut() { stall::timed!(stalls, "rede: mensagens", n.poll(&mut shell, now, &mut wifi_auto)); }
        pm.end(&mut acc, P_NET, shell.needs_redraw());
        // C17: Instalador (disco e midia) e a confirmacao do boot de um sistema instalado
        let pm = PartMark::new(shell.needs_redraw());
        if shell.installer_busy() || shell.foreground() == Some(fer_core::icons::AppId::Installer) {
            let mut host = instalador::Host { usb: &mut usb, media: &mut install_media };
            stall::timed!(stalls, "instalador", shell.installer_tick(&mut host));
            let lines = shell.take_installer_log();
            for l in &lines { println!("[instalador] {}", l); }
            // C22.8: o log da atualização também fica em /downloads/atualizacao.txt (no aparelho não há serial: é por
            // ele que se vê por que um download falhou)
            if !lines.is_empty() { atualizacao_log(&lines); }
        }
        pm.end(&mut acc, P_INST, shell.needs_redraw());
        let pm = PartMark::new(shell.needs_redraw());
        // C3.161: garante drenagem do IPC mesmo sem net-svc ativo.
        ipc::pump();
        // Mensagens de controle de filhos .fer chegam pela fila IPC autenticada.
        // C3.189: quadros dos apps separados juntados por volta (0 navegador, 1 Arquivos, 2 Imagens, 3 Videos)
        let mut app_frames: [Option<PendingFrame>; 4] = [None; 4];
        while let Some(msg) = ipc::next_app() {
            let endpoint = u32::from_le_bytes([msg[0], msg[1], msg[2], msg[3]]);
            let kind = u16::from_le_bytes([msg[4], msg[5]]);
            let len = (msg[6] as usize).min(64);
            if let Some(proc) = app_manager.process_for_endpoint(endpoint) {
                // C3.184: quadro, pulso, teclado e pedidos do navegador em processo proprio
                if shell.web_pid() == Some(proc.pid) && fer_core::webproto::FromApp::is_web_kind(kind) {
                    match fer_core::webproto::FromApp::decode(kind, &msg[8..8 + len]) {
                        Some(fer_core::webproto::FromApp::Frame { w, h, stride, y0, y1 }) => merge_frame(&mut app_frames[0], proc.pid, (w as usize, h as usize, stride as usize, y0 as usize, y1 as usize)),
                        Some(m) => shell.web_event(m),
                        None => println!("[navegador] mensagem invalida do processo (tipo {:#x})", kind),
                    }
                    continue;
                }
                // C3.186: o diagnostico do Wi-Fi terminou
                if wifi_diag.pid() == Some(proc.pid) {
                    if kind == WIFIDIAG_K_DONE { wifi_diag.done(&mut app_manager, &mut shell, proc.pid); }
                    continue;
                }
                // C3.187: Imagens e Vídeos em processo proprio (quadro, pulso, teclado, caixa de correio)
                if let Some(k) = MEDIA_APPS.iter().position(|m| shell.remote_pid(m.0) == Some(proc.pid)) {
                    if fer_core::webproto::FromApp::is_web_kind(kind) {
                        let who = fileshost::Who::Media(MEDIA_APPS[k].0);
                        match fer_core::webproto::FromApp::decode(kind, &msg[8..8 + len]) {
                            Some(fer_core::webproto::FromApp::Frame { w, h, stride, y0, y1 }) => { let _ = who; merge_frame(&mut app_frames[2 + k], proc.pid, (w as usize, h as usize, stride as usize, y0 as usize, y1 as usize)) }
                            Some(fer_core::webproto::FromApp::FsCall(seq)) => media_hosts[k].call(seq),
                            Some(m) => shell.remote_event(MEDIA_APPS[k].0, m),
                            None => println!("[{}] mensagem invalida do processo (tipo {:#x})", MEDIA_APPS[k].4, kind),
                        }
                        continue;
                    }
                }
                // C3.185: quadro, pulso, teclado e pedidos de pendrive do Arquivos em processo proprio
                if shell.files_pid() == Some(proc.pid) && fer_core::webproto::FromApp::is_web_kind(kind) {
                    match fer_core::webproto::FromApp::decode(kind, &msg[8..8 + len]) {
                        Some(fer_core::webproto::FromApp::Frame { w, h, stride, y0, y1 }) => merge_frame(&mut app_frames[1], proc.pid, (w as usize, h as usize, stride as usize, y0 as usize, y1 as usize)),
                        Some(fer_core::webproto::FromApp::FsCall(seq)) => files_host.call(seq),
                        Some(m) => shell.files_event(m),
                        None => println!("[arquivos] mensagem invalida do processo (tipo {:#x})", kind),
                    }
                    continue;
                }
                // o navegador e o Arquivos separados aparecem nas janelas deles, nao como janela flutuante
                let is_web = shell.web_pid() == Some(proc.pid) || shell.files_pid() == Some(proc.pid) || MEDIA_APPS.iter().any(|m| shell.remote_pid(m.0) == Some(proc.pid));
                if let Some(event) = fer_rt::app_protocol::decode(kind, &msg[8..8 + len]) {
                    match event {
                        fer_rt::app_protocol::AppMessage::Hello => println!("[apps] PID {} registrou protocolo FerApp v1", proc.pid),
                        fer_rt::app_protocol::AppMessage::Title(title) => {
                            match app_manager.set_title(proc.pid, &title) {
                                Ok(()) => {
                                    println!("[apps] PID {} atualizou titulo: {}", proc.pid, title);
                                    if !is_web && app_manager.surface_for_pid(proc.pid).is_some() { let _ = refresh_app_surface(&app_manager, &mut shell, proc.pid); }
                                    if let Ok(updated) = app_manager.discover() {
                                        discovered_apps = updated;
                                        shell.set_installed_apps(discovered_apps.iter().map(|app| fer_core::shell::InstalledApp {
                                            path: app.path.clone(), name: app.name.clone(), icon: app.icon.clone(), version: app.version.clone(),
                                            running: app.state == fer_rt::app::AppState::Running,
                                            runtime_title: app_manager.title_for_path(&app.path),
                                        }).collect());
                                    }
                                }
                                Err(e) => println!("[apps] titulo recusado para PID {}: {:?}", proc.pid, e),
                            }
                        },
                        fer_rt::app_protocol::AppMessage::CloseRequest => {
                            match app_manager.terminate(proc.pid, 0) {
                                Ok(()) => {
                                    println!("[apps] PID {} solicitou encerramento", proc.pid);
                                    shell.remove_external_app_surface(proc.pid);
                                    if bank_owner == Some(proc.pid) { som.lock().bank_sound(0, 0.0, fer_rt::app_protocol::SOUND_STOP_ALL); bank_owner = None; }
                                    // C3.188: esquece o processo e devolve a superficie dele
                                    let va = app_manager.surface_for_pid(proc.pid).map(|s| s.va);
                                    app_manager.forget(proc.pid);
                                    if let Some(va) = va { release_surface(proc.pid, va); }
                                    shell.notify("Aplicativo solicitou encerramento".into());
                                    if let Ok(updated) = app_manager.discover() {
                                        discovered_apps = updated;
                                        shell.set_installed_apps(discovered_apps.iter().map(|app| fer_core::shell::InstalledApp {
                                            path: app.path.clone(), name: app.name.clone(), icon: app.icon.clone(), version: app.version.clone(),
                                            running: app.state == fer_rt::app::AppState::Running,
                                            runtime_title: app_manager.title_for_path(&app.path),
                                        }).collect());
                                    }
                                }
                                Err(e) => println!("[apps] nao foi possivel encerrar PID {}: {:?}", proc.pid, e),
                            }
                        }
                        fer_rt::app_protocol::AppMessage::Surface { va, width, height } => {
                            let bytes = width as usize * height as usize * 4;
                            // C30: superfície nova (o app mudou de tamanho): a antiga volta para o kernel
                            let had_surface = app_manager.surface_for_pid(proc.pid).is_some();
                            let old_va = app_manager.surface_for_pid(proc.pid).map(|s| s.va).filter(|&o| o != va);
                            let valid = sys::app_surface_validate(proc.pid, va, bytes);
                            match valid.and_then(|_| app_manager.set_surface(proc.pid, va, width, height).map_err(|e| match e { fer_rt::app::LaunchError::Kernel(v) => v, _ => -22 })) {
                                Ok(()) => {
                                    println!("[apps] PID {} registrou superfície {}x{} em {:#x}", proc.pid, width, height, va);
                                    // o navegador separado aparece na janela "Navegador", nao como janela flutuante
                                    if !is_web {
                                        let _ = refresh_app_surface(&app_manager, &mut shell, proc.pid);
                                        if let Some(o) = old_va { release_surface(proc.pid, o); }
                                        // C30: pediu tela cheia antes de ter janela: vale agora
                                        if want_fullscreen.contains(&proc.pid) { want_fullscreen.retain(|&p| p != proc.pid); shell.set_external_app_fullscreen(proc.pid, true); }
                                        if !had_surface { send_app_resize(&app_manager, &shell, proc.pid); }
                                    }
                                }
                                Err(e) => println!("[apps] superfície recusada para PID {}: {}", proc.pid, e),
                            }
                        }
                        // C30: janela/tela cheia, banco de sons e sons dos apps .fer (jogos)
                        fer_rt::app_protocol::AppMessage::Window { fullscreen } if !is_web => {
                            if shell.set_external_app_fullscreen(proc.pid, fullscreen) { send_app_resize(&app_manager, &shell, proc.pid); }
                            else { want_fullscreen.retain(|&p| p != proc.pid); if fullscreen { want_fullscreen.push(proc.pid); } }
                            println!("[apps] PID {} pediu {}", proc.pid, if fullscreen { "tela cheia" } else { "janela" });
                        }
                        fer_rt::app_protocol::AppMessage::SoundBank { area } if !is_web => {
                            let ok = som.lock().load_bank(area);
                            println!("[apps] PID {} entregou o banco de sons (area {}): {}", proc.pid, area, if ok { "aceito" } else { "recusado" });
                            if ok { bank_owner = Some(proc.pid); }
                        }
                        fer_rt::app_protocol::AppMessage::Sound { slot, gain, op } if !is_web => {
                            if bank_owner == Some(proc.pid) { som.lock().bank_sound(slot, gain as f32 / 255.0, op); }
                        }
                        fer_rt::app_protocol::AppMessage::Window { .. } | fer_rt::app_protocol::AppMessage::SoundBank { .. } | fer_rt::app_protocol::AppMessage::Sound { .. } => {}
                        fer_rt::app_protocol::AppMessage::SurfacePresent if is_web => {}
                        fer_rt::app_protocol::AppMessage::SurfacePresent => {
                            let _ = app_manager.activate_surface(proc.pid);
                            if let Err(e) = refresh_app_surface(&app_manager, &mut shell, proc.pid) { println!("[apps] quadro recusado para PID {}: {}", proc.pid, e); }
                            else { let _ = shell.activate_external_app_surface(proc.pid); }
                        }
                    }
                } else { println!("[apps] mensagem IPC invalida do endpoint {} (tipo {})", endpoint, kind); }
            } else { println!("[apps] mensagem ignorada de endpoint nao registrado: {}", endpoint); }
        }
        // C30: Super tirou um app da tela cheia: ele recebe o tamanho da janela; dono do banco de sons que morreu: silêncio
        for pid in shell.take_external_mode_changes() { send_app_resize(&app_manager, &shell, pid); }
        if let Some(pid) = bank_owner { if !sys::proc_alive_cached(pid) { som.lock().bank_sound(0, 0.0, fer_rt::app_protocol::SOUND_STOP_ALL); bank_owner = None; shell.remove_external_app_surface(pid); } }
        // C3.189: uma copia por app por volta
        if let Some(p) = app_frames[0].take() { web_frame(&app_manager, &mut shell, p.pid, p.f); }
        if let Some(p) = app_frames[1].take() { fileshost::frame(&app_manager, &mut shell, p.pid, p.f); }
        for k in 0..MEDIA_APPS.len() { if let Some(p) = app_frames[2 + k].take() { fileshost::frame_for(fileshost::Who::Media(MEDIA_APPS[k].0), &app_manager, &mut shell, p.pid, p.f); } }
        pm.end(&mut acc, P_APPS, shell.needs_redraw());
        // C22.10: o Compasso decide se ESTA volta desenha e para qual vblank; a animação anda até o instante em que o
        // quadro aparece (passos de varredura exatos). Sem quadro, anda até agora, em µs (antes: ms da volta)
        let now_us = fer_rt::kernel_kit::system_time();
        // o quadro agendado desta volta
        let mut plano: Option<Plano> = None;
        let pelo_compasso = compasso_on && ranim.is_none() && !shell.screen_off() && !vpace.as_ref().is_some_and(|v| v.locked);
        if pelo_compasso && (shell.needs_redraw() || shell.is_animating()) {
            let pl = planejar_quadro(&mut compasso, &shell, now_us, input_since_frame, touch_down);
            if now_us + 300 >= pl.inicio { plano = Some(pl); plano_em = now_us; }
        }
        let dt = compasso.passo_animacao(now_us, plano.map(|p| p.alvo));
        // C24 (N2½): o `requestAnimationFrame` das páginas roda só na volta que desenha, com a hora do quadro
        shell.set_frame_planned(!pelo_compasso || plano.is_some());
        let pm = PartMark::new(shell.needs_redraw());
        // C25: o `update` limita cada passo a 0,1 s (animação sem saltos); com a tela apagada a volta dura 250 ms, então o
        // tempo vai em pedaços, senão o relógio da interface (atraso do bloqueio, testador da bateria) andaria mais devagar
        stall::timed!(stalls, "interface: animacao", if shell.screen_off() { let mut left = dt; for _ in 0..50 { let st = left.min(0.1); shell.update(st); left -= st; if left <= 1e-4 { break; } } } else { shell.update(dt) });
        shell.set_clock_lead(compasso.adiantamento(now_us));
        pm.end(&mut acc, P_UI, shell.needs_redraw());
        // C3.184: navegador em processo proprio (so depois que a rede subiu: as permissoes de envio do processo sao
        // fixadas quando ele nasce, e ele precisa falar com o net-svc)
        if late_stage >= 3 && shell.take_web_launch() {
            let net_ep = net.as_ref().and_then(|n| n.ep);
            // C3.185: bit 0 = "pode falar com o pai": o kernel liga o filho ao endpoint de verdade da interface (o numero
            // fixo 2 nao e o dela, e pedir um destino que a interface nao alcanca da EPERM, o Kernel(-1) da C3.184)
            let mask = 1u32 | net_ep.map_or(0, |e| 1u32 << e);
            // C22.8: o navegador nao alcanca /config; as opcoes dele vao para /cache antes de ele nascer
            let opts = touch::load_text(fer_rt::paths::NAVEGADOR).unwrap_or_default();
            touch::save_text("/cache/navegador.cfg", &opts);
            // modulo `web` do GRUB primeiro; senao o pacote em /apps
            let r = app_manager.launch(PROG_WEB, WEB_CAPS, mask).or_else(|e| if sys::stat(WEB_APP).is_ok() { app_manager.launch_file(WEB_APP, WEB_CAPS, mask) } else { Err(e) });
            match r {
                Ok(p) => { println!("[navegador] processo proprio: PID {} (endpoint {}), rede {:?}", p.pid, p.endpoint, net_ep); shell.web_app_started(p.pid); web_net_ep = net_ep.unwrap_or(0); }
                Err(fer_rt::app::LaunchError::Kernel(-2)) => {
                    // nem o modulo nem o pacote: o navegador de sempre, dentro da interface
                    println!("[navegador] sem o modulo web e sem {}: navegador dentro da interface", WEB_APP);
                    shell.set_web_app_available(false);
                }
                Err(e) => { println!("[navegador] nao abriu: {:?}", e); shell.web_app_failed(alloc::format!("O processo do navegador não abriu ({:?})", e)); }
            }
        }
        if let Some(pid) = shell.take_web_kill() { println!("[navegador] encerrando o processo {}", pid); end_child(&mut app_manager, pid, 0); }
        // C3.185: Arquivos em processo proprio (nao fala com a rede: pode abrir desde o comeco)
        if shell.take_files_launch() {
            // bit 0 = "pode falar com o pai" (o endpoint fixo 2 nao e o da interface: dava Kernel(-1))
            let mask = 1u32;
            let r = app_manager.launch(PROG_FILES, FILES_CAPS, mask).or_else(|e| if sys::stat(FILES_APP).is_ok() { app_manager.launch_file(FILES_APP, FILES_CAPS, mask) } else { Err(e) });
            files_host.reset();
            match r {
                Ok(p) => { println!("[arquivos] processo proprio: PID {} (endpoint {})", p.pid, p.endpoint); shell.files_app_started(p.pid); }
                Err(fer_rt::app::LaunchError::Kernel(-2)) => {
                    println!("[arquivos] sem o modulo files e sem {}: Arquivos dentro da interface", FILES_APP);
                    shell.set_files_app_available(false);
                    // a janela ja aberta passa a ser o Arquivos de dentro
                    shell.files_reopen_inside();
                }
                Err(e) => { println!("[arquivos] nao abriu: {:?}", e); shell.files_app_failed(alloc::format!("O processo do Arquivos não abriu ({:?})", e)); }
            }
        }
        if let Some(pid) = shell.take_files_kill() { println!("[arquivos] encerrando o processo {}", pid); end_child(&mut app_manager, pid, 0); files_host.reset(); }
        // C3.187: Imagens e Vídeos em processo proprio
        for (k, (app, prog, file, _, tag)) in MEDIA_APPS.into_iter().enumerate() {
            if shell.take_remote_launch(app) {
                let mask = fer_rt::app_protocol::TO_PARENT;
                let r = app_manager.launch(prog, MEDIA_CAPS, mask).or_else(|e| if sys::stat(file).is_ok() { app_manager.launch_file(file, MEDIA_CAPS, mask) } else { Err(e) });
                media_hosts[k].reset();
                match r {
                    Ok(p) => { println!("[{}] processo proprio: PID {} (endpoint {})", tag, p.pid, p.endpoint); shell.remote_started(app, p.pid); }
                    Err(fer_rt::app::LaunchError::Kernel(-2)) => {
                        println!("[{}] sem o modulo e sem {}: dentro da interface", tag, file);
                        shell.remote_set_available(app, false);
                        shell.remote_reopen_inside(app);
                    }
                    Err(e) => { println!("[{}] nao abriu: {:?}", tag, e); shell.remote_failed(app, alloc::format!("O processo não abriu ({:?})", e)); }
                }
            }
            if let Some(pid) = shell.take_remote_kill(app) { println!("[{}] encerrando o processo {}", tag, pid); end_child(&mut app_manager, pid, 0); media_hosts[k].reset(); }
            if let Some(pid) = shell.remote_pid(app) {
                media_hosts[k].serve(&app_manager, &mut shell, pid, drivers.allowed("usb", sys::time_ms()), &mut eject_pending);
                let msgs = shell.take_remote_messages(app);
                if let Err(e) = media_out[k].deliver(&app_manager, pid, msgs) {
                    println!("[{}] o processo {} nao recebe mais mensagens ({:?}): parou", tag, pid, e);
                    let why = if touch::load_text("/downloads/panico.txt").is_some() { "O processo parou (o motivo pode estar em /downloads/panico.txt)" } else { "O processo parou" };
                    shell.remote_failed(app, why.into());
                    end_child(&mut app_manager, pid, 1);
                    media_hosts[k].reset();
                }
            }
        }
        if let Some(pid) = shell.files_pid() {
            files_host.serve(&app_manager, &mut shell, pid, drivers.allowed("usb", sys::time_ms()), &mut eject_pending);
            let msgs = shell.take_files_messages();
            if let Err(e) = files_out.deliver(&app_manager, pid, msgs) {
                println!("[arquivos] o processo {} nao recebe mais mensagens ({:?}): parou", pid, e);
                let why = if touch::load_text("/downloads/panico.txt").is_some() { "O processo do Arquivos parou (o motivo pode estar em /downloads/panico.txt)" } else { "O processo do Arquivos parou" };
                shell.files_app_failed(why.into());
                end_child(&mut app_manager, pid, 1);
                files_host.reset();
            }
        }
        if let Some(pid) = shell.web_pid() {
            // a configuracao leva o endpoint da rede (o shell nao o conhece)
            let msgs: Vec<(u16, Vec<u8>)> = shell.take_web_messages().into_iter().map(|(k, p)| match fer_core::webproto::ToApp::decode(k, &p) {
                Some(fer_core::webproto::ToApp::Config { w, h, u_milli, unix, tz_min, .. }) => fer_core::webproto::ToApp::Config { w, h, u_milli, net_ep: web_net_ep, unix, tz_min }.encode(),
                _ => (k, p),
            }).collect();
            if let Err(e) = web_out.deliver(&app_manager, pid, msgs) {
                println!("[navegador] o processo {} nao recebe mais mensagens ({:?}): parou", pid, e);
                // C22.8: o navegador (sandbox) deixa o pânico e o console em /cache; vão para /downloads, onde a pessoa vê
                let panic_cached = copy_web_reports();
                let why = if panic_cached || touch::load_text("/downloads/panico.txt").is_some() { "O processo do navegador parou (o motivo pode estar em /downloads/panico.txt)" } else { "O processo do navegador parou" };
                shell.web_app_failed(why.into());
                end_child(&mut app_manager, pid, 1);
            }
        }
        // C3.160: o app Instalador agora funciona como Gerenciador gráfico de pacotes .fer.
        // A execução continua no kernel, em processo/CR3 independente; o shell só encaminha o pedido.
        if let Some(path) = shell.take_app_launch_request() {
            // C30: GRID8 vem com o sistema (módulo `grid8`); um /apps/grid8.fer instalado por cima tem preferência.
            // Já aberto: a janela dele vem para a frente (um jogo só por vez).
            let grid8_req = path == GRID8_APP && !discovered_apps.iter().any(|a| a.path == path);
            if path == GRID8_APP && grid8_pid.is_some_and(sys::proc_alive) {
                let pid = grid8_pid.unwrap_or(0);
                if !shell.activate_external_app_surface(pid) { println!("[apps] GRID8 ja aberto (PID {}) e ainda sem janela", pid); }
            } else if grid8_req {
                match app_manager.launch(PROG_GRID8, GRID8_CAPS, fer_rt::app_protocol::TO_PARENT) {
                    Ok(proc) => { grid8_pid = Some(proc.pid); println!("[apps] GRID8 iniciado do modulo: PID {} (processo isolado)", proc.pid); }
                    Err(err) => { println!("[apps] GRID8 indisponivel: {:?}", err); shell.notify("O GRID8 não veio nesta instalação (falta o módulo grid8)".into()); }
                }
            } else if let Some(app) = discovered_apps.iter().find(|app| app.path == path).cloned() {
                // C3.176: so o App Server recebe a tela (CAP_FB): ele a compoe com as janelas dos aplicativos; se o kernel
                // recusar, ele abre como qualquer aplicativo (janela da GUI)
                let is_server = app.path.ends_with("/app-server.fer");
                let launched = if is_server { app_manager.launch_discovered(&app, (1 << 1) | (1 << 10) | fer_rt::abi::CAP_FB as u32, fer_rt::app_protocol::TO_PARENT).ok() } else { None };
                if is_server { println!("[apps] App Server {}", if launched.is_some() { "aberto com acesso a tela" } else { "sem acesso a tela (abre como janela)" }); }
                // C30: CAP_SANDBOX (bit 13): o app grava só em /cache (configurações, recordes)
                match launched.map(Ok).unwrap_or_else(|| app_manager.launch_discovered(&app, (1 << 1) | (1 << 10) | (1 << 13), fer_rt::app_protocol::TO_PARENT)) {
                    Ok(proc) => { if path == GRID8_APP { grid8_pid = Some(proc.pid); } println!("[apps] iniciado {}: PID {} (processo isolado)", path, proc.pid) }
                    Err(err) => { println!("[apps] falha ao iniciar {}: {:?}", path, err); shell.notify(alloc::format!("Não foi possível abrir {}: {:?}", app.name, err)); }
                }
                if let Ok(updated) = app_manager.discover() {
                    discovered_apps = updated;
                    shell.set_installed_apps(discovered_apps.iter().map(|app| fer_core::shell::InstalledApp {
                        path: app.path.clone(), name: app.name.clone(), icon: app.icon.clone(), version: app.version.clone(),
                        running: app.state == fer_rt::app::AppState::Running,
                runtime_title: app_manager.title_for_path(&app.path),
                    }).collect());
                }
            }
        }
        // Snapshot curto, gravado no máximo uma vez por segundo e somente quando mudou.
        if now.saturating_sub(last_session_save) >= 1000 {
            last_session_save = now;
            let snapshot = shell.desktop_session_snapshot();
            if snapshot != last_session_snapshot {
                touch::save_text(DESKTOP_SESSION_FILE, &snapshot);
                last_session_snapshot = snapshot;
            }
        }
        // console JavaScript: no máximo uma gravação a cada 2 s
        if now.saturating_sub(console_at) >= 2000 { console_at = now; save_js_console(&mut shell); }
        if let Some(t0) = wall0 { shell.set_unix_time(t0 + now.saturating_sub(mono0) / 1000); }

        if shell.screen() != last_screen {
            last_screen = shell.screen();
            println!("[fer] tela: {}", if last_screen == Screen::Home { "home" } else { "bloqueio" });
            note(&mut evlog, alloc::format!("tela: {}", if last_screen == Screen::Home { "HOME (desbloqueou)" } else { "bloqueio" }));
        }
        // C3.173: troca de resolucao pelo driver (sem modeset). Troca dentro do vblank; sem toque em 10 s, volta ao modo anterior.
        if let Some(i) = shell.take_mode_request() {
            match gp.hw.as_mut() {
                None => shell.video_result("Vídeo Intel indisponível: nada foi alterado".into()),
                Some(hw) => {
                    let prev = hw.mode_active();
                    match apply_mode(hw, i, &fb, &mut w, &mut h, &mut pitch_px, &mut dst, &mut denv, &mut dcfg, &mut shell, &mut presenter) {
                        Ok(()) => {
                            mode_deadline = Some((sys::time_ms() + 10_000, prev));
                            tap_seen = false;
                            println!("[fer] resolucao {}x{}: aplicada pelo driver; aguardando toque por 10 s", w, h);
                            note(&mut evlog, alloc::format!("resolucao {}x{} (driver)", w, h));
                        }
                        Err(e) => { println!("[fer] resolucao: recusada ({})", e); shell.video_result(alloc::format!("Resolução recusada: {}", e)); }
                    }
                }
            }
        }
        if let Some((dl, prev)) = mode_deadline {
            let now = sys::time_ms();
            if tap_seen {
                mode_deadline = None;
                let size = alloc::format!("{}x{}", w, h);
                // o buffer do firmware nao precisa ser salvo: e o que a partida ja mostra
                let fwm = gp.hw.as_ref().and_then(|hw| hw.firmware_mode());
                let cur = gp.hw.as_ref().and_then(|hw| hw.mode_active());
                video_cfg_set(&[("modo", if cur.is_some() && cur != fwm { Some(size.as_str()) } else { None })]);
                if let Some(hw) = gp.hw.as_ref() { hw.save_report(); }
                println!("[fer] resolucao {}: confirmada pelo toque (salva em video.cfg)", size);
                shell.video_result(alloc::format!("Resolução {} × {} mantida", w, h));
            } else if now >= dl {
                mode_deadline = None;
                if let Some(hw) = gp.hw.as_mut() {
                    let back = prev.or(hw.firmware_mode());
                    let ok = back.is_some_and(|b| apply_mode(hw, b, &fb, &mut w, &mut h, &mut pitch_px, &mut dst, &mut denv, &mut dcfg, &mut shell, &mut presenter).is_ok());
                    if !ok { hw.mode_to_firmware(); fb_geometry_reset(&fb, &mut w, &mut h, &mut pitch_px, &mut dst, &mut denv, &mut dcfg, &mut shell, &mut presenter); shell.set_display_mode_active(hw.mode_active()); }
                    shell.video_result(alloc::format!("Sem toque em 10 s: voltou a {} × {}", w, h));
                }
                println!("[fer] resolucao: sem confirmacao, revertida para {}x{}", w, h);
            } else if (dl - now) % 1000 < 40 || shell.needs_redraw() {
                shell.video_result(alloc::format!("Resolução {} × {}: toque na tela em {} s para manter", w, h, (dl - now) / 1000 + 1));
            }
        }
        // C3.173: modeset completo pedido em Configuracoes (a tela apaga ~1 s; volta ao firmware se falhar)
        if shell.take_modeset_request() {
            match gp.hw.as_mut() {
                None => shell.video_result("Vídeo Intel indisponível: nada foi alterado".into()),
                Some(hw) => {
                    let (ok, msg) = hw.full_modeset(None);
                    println!("[video] modeset: {} — {}", if ok { "ok" } else { "falhou" }, msg);
                    note(&mut evlog, alloc::format!("modeset {}", if ok { "ok" } else { "falhou" }));
                    presenter.invalidate();
                    shell.set_display_modes(hw.shell_modes(), hw.mode_active(), hw.display_info());
                    shell.video_result(if ok { "Saída eDP reinicializada pelo driver do Fer".into() } else { alloc::format!("Modeset: {}", msg) });
                }
            }
        }
        if let Some(c) = shell.take_lock_change() {
            prefs::save_cfg(SLEEP_FILE, &c.to_text());
            println!("[fer] tela de bloqueio: {}", c.to_text().trim());
        }
        // C25: escolhas de energia (o painel desligado com a tela apagada é a linha `painel_desligar=1` do video.cfg, que
        // o driver de vídeo lê na hora de apagar)
        if let Some(c) = shell.take_power_change() {
            prefs::save_cfg(fer_rt::paths::ENERGIA, &c.to_text());
            let old = prefs::load_cfg(fer_rt::paths::VIDEO, 2048).unwrap_or_default();
            let mut out: alloc::string::String = old.lines().filter(|l| !l.trim().starts_with("painel_desligar=")).map(|l| alloc::format!("{}\n", l)).collect();
            if c.panel_sleep { out.push_str("painel_desligar=1\n"); }
            if out != old { prefs::save_cfg(fer_rt::paths::VIDEO, &out); }
            println!("[fer] energia: {}", c.to_text().trim());
        }
        if let Some(r) = shell.take_battery_report() { touch::save_text("/downloads/teste-bateria.txt", &r); }
        // C25: a dica de energia vai ao kernel quando muda (tela apagada, bateria, modo): ele ajusta o EPP do processador
        // e a grade de acordadas, e os serviços passam a dormir mais com a tela apagada
        // C27.6: com o dedo na tela ou algo se mexendo (e por mais 0,4 s), o processador não desce abaixo da frequência garantida
        if touch_down || shell.is_animating() { tela_em_uso_ate = sys::time_ms() + 400; }
        let em_uso = !shell.screen_off() && sys::time_ms() < tela_em_uso_ate;
        let hint = shell.power_hint() | if em_uso { fer_rt::abi::energia::H_ACTIVE } else { 0 };
        if hint != power_hint_sent {
            let r = sys::set_power_hint(hint);
            if r < 0 { println!("[fer] dica de energia recusada (errno {})", -r); }
            power_hint_sent = hint;
        }
        // C26: sono profundo: ao entrar, o rádio Wi-Fi (sem mudar a escolha da pessoa) e o painel com a varredura desligam;
        // ao acordar, a reconexão automática religa o Wi-Fi e o `lights(true)` religa o painel
        while let Some(ev) = shell.take_sleep_event() {
            match ev {
                fer_core::shell::SleepEvent::Enter { wifi, panel } => {
                    println!("[energia] sono profundo: tela bloqueada e apagada, nada tocando");
                    note(&mut evlog, "SONO profundo".into());
                    if wifi {
                        if let Some(n) = net.as_mut() {
                            if wifi_auto.sleep().is_some() { n.send(&mut shell, pw::K_WIFI, &pw::cmd(pw::OP_DISABLE)); println!("[energia] sono: radio Wi-Fi desligado (volta ao acordar)"); }
                        }
                    }
                    if panel { if let Some(m) = gp.hw.as_mut().and_then(|h| h.deep_panel_off()) { println!("[video] {}", m); } }
                }
                fer_core::shell::SleepEvent::Exit => {
                    if wifi_auto.sleeping() { println!("[energia] acordou: religando o Wi-Fi e voltando para a rede guardada"); }
                    wifi_auto.wake();
                    note(&mut evlog, "ACORDOU do sono profundo".into());
                }
            }
        }
        if let Some(l) = shell.take_sleep_log() {
            // o registro dos sonos fica nas últimas ~1,8 KiB
            let mut t = touch::load_text("/downloads/sono.txt").unwrap_or_default();
            t.push_str(&l);
            if t.len() > 1800 { let mut k = t.len() - 1800; while !t.is_char_boundary(k) { k += 1; } t = alloc::string::String::from(&t[k..]); }
            touch::save_text("/downloads/sono.txt", &t);
        }
        // Tela apagada (inatividade ou botão de energia/bloqueio): preto e sem desenhar e, desde a C3.127, a LUZ DE FUNDO
        // apagada de verdade (o LED do painel não fica aceso no escuro). Ao acordar, a luz volta antes do 1º quadro.
        if shell.screen_off() && !was_off {
            was_off = true;
            dst.fill(0);
            presenter.invalidate();
            let log = gp.hw.as_mut().map(|h| h.lights(false)).unwrap_or_default();
            for l in &log { println!("[video] luz de fundo: {}", l); }
            let dark = gp.hw.as_ref().is_some_and(|h| h.dark());
            println!("[fer] tela: apagada ({})", if dark { "luz de fundo apagada" } else { "só por software: nenhum controle da luz respondeu" });
            note(&mut evlog, "tela APAGADA (luz de fundo)".into());
            // C24: no escuro ninguém está tocando: o painel é reaberto já, para estar novo quando a pessoa acordar pelo
            // botão (o painel do Surface às vezes fica mudo sem dar erro; reabrir é o reset do I2C-HID)
            if touch.is_some() && !touch_dead && silence.on_blank(sys::time_ms()) {
                let m = alloc::format!("reabertura ao apagar #{}: painel calado ha {:.0} s", silence.blank_rearms, silence.silent_s(sys::time_ms()));
                println!("[toque] {}", m);
                touch_log.push(m.clone()); note(&mut evlog, m);
                touch_dead = true; touch_retry = sys::time_ms(); touch_attempts = 0; touch_down = false; was_down = false;
            }
        } else if !shell.screen_off() && was_off {
            was_off = false;
            for l in gp.hw.as_mut().map(|h| h.lights(true)).unwrap_or_default() { println!("[video] luz de fundo: {}", l); }
            // C26: o painel religou mal depois do sono: o sono passa a só apagar a luz de fundo
            if gp.hw.as_mut().is_some_and(|h| h.take_panel_failed()) && shell.power_cfg().deep_panel { shell.panel_wake_failed(); }
            presenter.invalidate();
            dst.fill(0);
            println!("[fer] tela: acordou");
            note(&mut evlog, "tela ACORDOU".into());
            // C27.3: sem painel e com a busca parada (aparelho sem controlador I2C), acordar a tela procura de novo
            if touch.is_none() && touch_retry == u64::MAX { touch_retry = sys::time_ms(); touch_attempts = 0; }
            if touch.is_some() && !touch_dead && silence.on_wake(sys::time_ms()) {
                let m = alloc::format!("reabertura ao acordar #{}: painel calado ha {:.0} s", silence.wake_rearms, silence.silent_s(sys::time_ms()));
                println!("[toque] {}", m);
                touch_log.push(m.clone()); note(&mut evlog, m);
                touch_dead = true; touch_retry = sys::time_ms(); touch_attempts = 0; touch_down = false; was_down = false;
            }
        }
        // C32: o estilo mudou (Configurações → Estilo): os apps separados recebem pelo `EV_STYLE` no próximo pulso; a
        // gravação vai junto com brilho e volume (`Prefs::da`)
        if let Some(st) = shell.take_style_change() { println!("[fer] estilo: {}", fer_core::theme::key(st)); }
        if let Some(i) = shell.take_wallpaper_change() {
            // C22.4: a foto também vai para o disco (antes só o índice de um predefinido era gravado); a imagem primeiro,
            // o índice "foto" depois: se a energia cair no meio, o boot seguinte não aponta para uma foto que não existe
            // (gravação de uma foto anterior ainda em andamento: abandonada, o índice continua no arquivo antigo)
            wall_writer = None;
            if i < fer_core::wallpaper::COUNT {
                let saved = prefs::save_cfg(WALL_FILE, &alloc::format!("{}\n", i));
                println!("[fer] papel de parede: {} ({}){}", i, fer_core::wallpaper::name(i), if saved { ", gravado no disco" } else { ", NAO gravado" });
            } else {
                wall_writer = shell.wallpaper_image().and_then(|img| prefs::WallWriter::start(img, denv.panel, wall_cur));
                println!("[fer] papel de parede: {} (foto){}", i, if wall_writer.is_some() { ", gravando no disco" } else { ", NAO gravado" });
            }
        }
        // C22.4: a foto vai em pedaços de 64 KiB por volta, e nunca com o dedo na tela (o toque não espera o disco)
        if !touch_down {
            if let Some(ok) = wall_writer.as_mut().and_then(|ww| ww.step(64 << 10)) {
                let tag = wall_writer.take().map_or('a', |ww| ww.tag);
                if ok && prefs::save_cfg(WALL_FILE, &alloc::format!("{} {}\n", fer_core::wallpaper::COUNT, tag)) {
                    wall_cur = Some(tag);
                    println!("[fer] papel de parede: {} (foto), gravado no disco", fer_core::wallpaper::COUNT);
                }
            }
        }
        if let Some(req) = shell.take_display_request() {
            let (nw, nh) = display::choose(&req, &denv);
            dcfg = req;
            shell.set_resolution(nw, nh);
            shell.set_display(denv, dcfg);
            // as barras pretas precisam ser repintadas: o proximo quadro e completo
            dst.fill(0);
            presenter.invalidate(); // o RowPresenter so escreve linhas mudadas: sem isso a tela limpa fica em faixas
            save_display_cfg(&dcfg);
            let (hl, hp) = fer_rt::rt::heap_stats();
            println!("[fer] resolucao: interna {}x{} ({}) heap {} KiB, pico {} KiB", nw, nh, display::describe((nw, nh), &denv, shell.rotation()), hl / 1024, hp / 1024);
            note(&mut evlog, alloc::format!("resolucao {}x{}", nw, nh));
        }
        // C3.182: a rotacao mudou (sensor, painel ou ajustes): a imagem de antes gira ate a posicao nova com a nova por cima
        if let Some((old_cv, old_rot)) = shell.take_rotation_snapshot() {
            let new_rot = shell.rotation();
            let free = { let (live, _) = fer_rt::rt::heap_stats(); (fer_rt::rt::heap_size() as u64).saturating_sub(live as u64) };
            if !shell.screen_off() && free > 48 << 20 && old_cv.w * old_cv.h > 1 {
                let fmt = Fmt { red: fb.red_pos, green: fb.green_pos, blue: fb.blue_pos };
                let bright = if hw_ok { 1.0 } else { shell.brightness() };
                let smooth = dcfg.smooth.unwrap_or(w * h <= 1_300_000);
                let old_px = phys_frame(&old_cv, old_rot, w, h, fmt, bright, smooth, &mut scratch);
                drop(old_cv);
                shell.render();
                let new_px = phys_frame(shell.canvas(), new_rot, w, h, fmt, bright, smooth, &mut scratch);
                // o plano de video por hardware ficaria por cima da animacao
                if let Some(hh) = gp.hw.as_mut() { if hh.overlay_active() { hh.overlay_hide(); video.overlay_shown(false); } }
                ranim = fer_core::rotanim::RotAnim::new(old_px, new_px, w, h, old_rot, new_rot, sys::time_ms());
                ranim_step = 1;
                if ranim.is_some() { println!("[fer] rotacao: animando de {} para {} graus", old_rot as u32 * 90, new_rot as u32 * 90); }
            }
        }
        if let Some(on) = shell.take_auto_rotation_change() {
            rotacao::cfg_set("auto", if on { "1" } else { "0" });
            println!("[fer] rotacao automatica: {}", if on { "ligada" } else { "travada" });
        }
        if shell.rotation() != last_rot {
            last_rot = shell.rotation();
            { let (hl, hp) = fer_rt::rt::heap_stats(); println!("[fer] rotacao: {} graus (heap {} KiB, pico {} KiB)", last_rot as u32 * 90, hl / 1024, hp / 1024); }
        }
        // C17: estado visivel em uma linha (tela, app na frente, pagina das Configuracoes) a cada mudanca; e o que o
        // `make test-gui` confere, em vez de mensagens de versoes antigas
        let st = (shell.screen(), shell.foreground(), shell.settings_page());
        if st != last_state {
            last_state = st;
            if st.1 == Some(fer_core::icons::AppId::Settings) { println!("[fer] estado: tela {:?}, app {:?}, pagina {}", st.0, st.1, st.2); }
            else { println!("[fer] estado: tela {:?}, app {:?}", st.0, st.1); }
        }
        // C22.4: brilho e volume vão para o disco quando param de mudar
        prefs_saver.tick(prefs::Prefs::da(&shell), sys::time_ms());
        if let Some(t) = video_test.as_mut() { t.tick(&mut shell, &mut usb, sys::time_ms()); }
        if let Some(t) = comp_test.as_mut() { t.tick(desk.as_ref().map(|d| (d.direct(), d.frames_damaged, d.damage_px, d.rect_frames)), &mut shell, sys::time_ms()); }
        if persist_test.as_mut().is_some_and(|t| t.tick(&mut shell, sys::time_ms())) {
            prefs_saver.flush(prefs::Prefs::da(&shell));
            if let Some(mut ww) = wall_writer.take() {
                if ww.finish() && prefs::save_cfg(WALL_FILE, &alloc::format!("{} {}\n", fer_core::wallpaper::COUNT, ww.tag)) { println!("[fer] papel de parede: {} (foto), gravado no disco", fer_core::wallpaper::COUNT); }
            }
            prefs::flush_disks("reiniciar");
            let _ = sys::power(fer_rt::abi::POWER_REBOOT);
        }
        let pct = (shell.brightness() * 100.0 + 0.5) as u32;
        if pct != last_pct {
            last_pct = pct;
            println!("[fer] brilho: {}%", pct);
            if hw_ok {
                if let Some(h) = gp.hw.as_mut() { hw_ok = h.set_brightness(shell.brightness()); }
            }
        }
        // C3.121: o plano de video (YUV direto no framebuffer) so existe sem rotacao; girado, o video vai em RGB pelo canvas
        // C3.176: com o App Server dono da tela, o video so vai direto se nenhuma janela o cobre
        // C22.8: modo direto do compositor (sem janelas de aplicativo): a interface escreve na tela; com janela, na camada
        if let Some(d) = desk.as_mut() {
            d.refresh();
            let dir = d.direct();
            if Some(dir) != desk_direct {
                desk_direct = Some(dir);
                presenter.invalidate();
                presenter.track_cols = !dir;
                shell.request_redraw();
                println!("[fer] compositor: {}", if dir { "sem janelas, interface direto na tela" } else { "janela aberta, interface na camada (dano por retangulo)" });
            }
        } else if desk_direct.is_some() { desk_direct = None; presenter.track_cols = false; }
        shell.set_video_overlay(shell.rotation() % 4 == 0 && !desk.as_ref().is_some_and(|d| d.overlay_covered()));
        if ranim.is_some() {
            // C3.182: quadro da animacao de rotacao (direto no framebuffer, ou na camada do App Server)
            let now_a = sys::time_ms();
            let a = ranim.as_ref().unwrap();
            if let Some(hh) = gp.hw.as_mut() { hh.wait_vsync(); }
            let t0 = sys::time_ms();
            match desk.as_mut().filter(|d| !d.direct()) {
                Some(d) => {
                    let (lp, ln) = d.layer();
                    // SEGURANCA: a area da camada tem `ln` pixels (passo da tela x altura) e vive enquanto `d` vive
                    let layer = unsafe { core::slice::from_raw_parts_mut(lp, ln) };
                    a.draw(now_a, layer, pitch_px, ranim_step);
                    d.damage(0, h);
                }
                None => a.draw(now_a, dst, pitch_px, ranim_step),
            }
            unsafe { core::arch::x86_64::_mm_sfence(); }
            let dt = sys::time_ms().saturating_sub(t0);
            // quadro pesado demais para este processador: o resto da animacao em blocos de 2x2 (some no movimento)
            if dt > 16 && ranim_step == 1 { ranim_step = 2; println!("[fer] rotacao: quadro da animacao em {} ms; passando para 2x2", dt); }
            if a.done(now_a) { ranim = None; presenter.invalidate(); shell.request_redraw(); }
        } else if shell.needs_redraw() && !shell.screen_off() && {
            // C22.9: preso ao vblank, o desenho só começa se couber antes do acordar da próxima borda (logo depois da
            // volta do vblank sempre começa: é quando sobra mais tempo); senão espera aquela volta
            let now_r = fer_rt::kernel_kit::system_time();
            // C22.9 (rodada 4): `ui_gate` desenha logo depois de QUALQUER borda atendida e nunca adia mais de 4 vezes
            // seguidas (a regra anterior, "só depois da volta do plano", deixava o vídeo sem começar: o plano nasce de um
            // desenho; no aparelho, "quadros na tela: 0" e 1548 adiados)
            match vpace.as_mut().filter(|vp| vp.locked) {
                Some(vp) => match vp.ui_gate(now_r, if shell.needs_full_redraw() { ui_est_us } else { 2_000 }) {
                    fer_core::vpace::UiGate::Draw => true,
                    fer_core::vpace::UiGate::AtEdge => false,
                    fer_core::vpace::UiGate::Later => { ui_budget_defer = true; false }
                },
                // C22.10: o Compasso agendou esta volta; ou o pedido veio depois do plano (rotação, resolução, mensagens):
                // agenda agora e desenha se já for a hora
                None => !compasso_on || plano.is_some() || {
                    let n = fer_rt::kernel_kit::system_time();
                    let pl = planejar_quadro(&mut compasso, &shell, n, input_since_frame, touch_down);
                    if n + 300 >= pl.inicio { plano = Some(pl); plano_em = n; true } else { false }
                },
            }
        } {
            // C22.9: na volta do vblank do vídeo, o desenho da interface espera: a borda e a cópia do quadro vêm
            // primeiro, e a próxima volta (logo depois, sem dormir) desenha
            // C3.189: o trabalho do laco antes do desenho conta como "Atualizacao"; "Desenho" passa a ser so o desenho
            acc.update += lap!();
            let t = sys::time_ms();
            let (rot, bright) = (shell.rotation(), if hw_ok { 1.0 } else { shell.brightness() });
            let t_r = sys::time_ms();
            let t_ui = tsc();
            let t_ui_us = fer_rt::kernel_kit::system_time();
            let ui_full = shell.needs_full_redraw();
            shell.render();
            // C3.121: algo cobriu o video (menu, cortina, animacao...): o quadro atual vai em RGB e o shell redesenha ANTES
            // de apresentar, para o buraco do plano nunca aparecer na tela
            if shell.take_video_wants_rgb() && video.provide_rgb(&mut shell) { shell.render(); }
            let t_drawn_us = fer_rt::kernel_kit::system_time();
            let cv = shell.canvas();
            // C3.180: o registro de travadas diz em que tela o desenho demorou (o Monitor mostrava 137-170 ms sem dizer onde)
            let render_what: alloc::string::String = match shell.foreground() { Some(a) => alloc::format!("shell.render ({:?})", a), None => "shell.render (inicio/bloqueio)".into() };
            stalls.note(&render_what, t_r);
            acc.render += lap!(); acc.frames += 1;
            render_ms += sys::time_ms() - t;
            let fmt = Fmt { red: fb.red_pos, green: fb.green_pos, blue: fb.blue_pos };
            let one_to_one = (cv.w, cv.h) == if rot % 2 == 1 { (h, w) } else { (w, h) };
            // C22.10: regra do feixe (Compasso): a cópia direto na tela só espera se o feixe for cruzar as linhas que ela
            // escreve, e só até ele sair delas (no quadro inteiro, até o vblank). Sem feixe confiável: o vsync opt-in de
            // antes (a cópia começa junto com o vblank)
            let mut espera_feixe = 0u64;
            let direct_screen = desk.as_ref().map_or(true, |d| d.direct());
            // (com o vídeo preso ao vblank, o ritmo é o da C22.9: o desenho da interface já foi encaixado entre as bordas)
            let beam_avail = compasso_on && direct_screen && !vpace.as_ref().is_some_and(|v| v.locked) && gp.hw.as_mut().is_some_and(|hh| hh.beam().is_some());
            match gp.hw.as_mut() {
                Some(hh) if beam_avail => {
                    let (y0, y1) = match shell.last_damage().filter(|_| rot % 4 == 0 && one_to_one) { Some(d) => (d.1.max(0) as u32, d.3.max(0) as u32), None => (0, h as u32) };
                    let escrita = compasso.prever_copia((y1.saturating_sub(y0) as usize * w) as f32 / 1e6);
                    espera_feixe = esperar_feixe(&mut compasso, hh, y0, y1, escrita, plano.filter(|p| !p.imediato).map(|p| p.alvo));
                }
                Some(hh) => hh.wait_vsync(),
                None => {}
            }
            let tp = sys::time_ms();
            // C3.121: retangulo FISICO do plano de video; a interface nao escreve ali (o video vem direto do YUV)
            let plane_phys = shell.video_plane().and_then(|r| if one_to_one { Some(r) } else { display::map_rect(r, cv.w, cv.h, w, h) });
            if last_plane_phys.is_some() && plane_phys != last_plane_phys { presenter.invalidate(); } // saiu/mudou: repinta a area antiga
            let px = if one_to_one {
                match desk.as_mut().filter(|d| !d.direct()) {
                    // C3.176: a interface vai para a camada (area) e o App Server compoe; o buraco do video e anunciado
                    // ANTES das linhas mudadas, para o servidor nunca pintar a camada por cima do video
                    Some(d) => {
                        d.set_overlay(plane_phys);
                        let (lp, ln) = d.layer();
                        // SEGURANCA: a area da camada tem `ln` pixels (passo da tela x altura) e vive enquanto `d` vive
                        let layer = unsafe { core::slice::from_raw_parts_mut(lp, ln) };
                        presenter.set_damage_rects(shell.last_damage_rects());
                        let n = presenter.present_hole(cv, layer, pitch_px, fmt, rot, bright, sys::time_ms, plane_phys);
                        // C22.8: dano por retangulo (o servidor copia so o que mudou), ou ao menos a faixa de linhas
                        match (presenter.last_rect(), presenter.last_rows()) {
                            (Some((x0, y0, x1, y1)), _) => d.damage_rect(x0, y0, x1, y1),
                            (None, Some((a, z))) => d.damage(a, z),
                            _ => {}
                        }
                        n
                    }
                    None => { presenter.set_damage_rects(shell.last_damage_rects()); presenter.present_hole(cv, dst, pitch_px, fmt, rot, bright, sys::time_ms, plane_phys) }
                }
            } else {
                let smooth = dcfg.smooth.unwrap_or(w * h <= 1_300_000);
                presenter.invalidate(); // o caminho escalonado nao atualiza os hashes por linha
                display::present_scaled_hole(cv, dst, pitch_px, fmt, rot, bright, w, h, smooth, &mut scratch, plane_phys)
            };
            if let Some(r) = plane_phys {
                // quadro inteiro (ou escalonado, ou o plano mudou de lugar): o retangulo precisa do video de novo
                let force = plane_phys != last_plane_phys || !one_to_one || presenter.last_was_full();
                // C3.177: plano de video por hardware, se der; senao, o plano por software de sempre
                if !try_overlay(&mut video, gp.hw.as_mut(), r, if hw_ok { 1.0 } else { shell.brightness() }, force) {
                    video.blit_plane(dst, pitch_px, r, plane_format(&fb, bright), force);
                }
            }
            last_plane_phys = plane_phys;
            unsafe { core::arch::x86_64::_mm_sfence(); } // descarrega os buffers write-combining do framebuffer
            // C22.10: o Compasso aprende o custo (pela área e pelas passadas) e mede o quadro
            {
                let t_end_us = fer_rt::kernel_kit::system_time();
                let rects = shell.last_damage_rects();
                let (mpx, passes) = if rects.is_empty() { ((w * h) as f32 / 1e6, 1) } else { (rects.iter().map(|r| ((r.2 - r.0) * (r.3 - r.1)) as f32).sum::<f32>() / 1e6, rects.len() as u32) };
                let (pl, t0) = match plano.take() {
                    Some(p) => (p, plano_em.min(t_ui_us)),
                    None => (Plano { inicio: t_ui_us, alvo: compasso.proximo_vblank(t_end_us), previsto: compasso.prever(mpx, passes), imediato: true, continuo: false }, t_ui_us),
                };
                compasso.quadro_feito(&pl, &Medida { inicio: t0, fim_desenho: t_drawn_us, fim_copia: t_end_us, mpx, passadas: passes, mpx_copiados: px as f32 / 1e6, espera_feixe });
                let (pa, pb) = compasso.custos_dano();
                shell.set_damage_costs(pa, pb);
                input_since_frame = false;
            }
            // C22.9: quanto custou o desenho com o vídeo preso ao vblank (o inteiro vira a estimativa do próximo)
            if let Some(vp) = vpace.as_mut().filter(|vp| vp.locked) {
                let ms = tsc().wrapping_sub(t_ui) as f32 / tsc_khz;
                vp.note_ui(ms);
                if ui_full { let us = (ms * 1000.0) as u64; ui_est_us = us.max(ui_est_us - ui_est_us / 16).clamp(1_000, 14_000); }
            }
            pacer.presented(sys::time_ms());
            // C27.6: a espera do feixe (até uma varredura inteira, ~17 ms, com 2 quadros por segundo) entrava como "Cópia" e como
            // trabalho da volta: no Surface Go o Monitor mostrava 8 a 21 ms onde a cópia leva 3
            { let w = (espera_feixe as f32 * tsc_khz / 1000.0) as u64; acc.feixe += w; acc.feixe_volta += w; }
            acc.present += lap!();
            pres_ms += sys::time_ms() - tp;
            pres_px += px as u64;
            frames += 1;
            if frames == 300 && !perf_saved {
                perf_saved = true;
                touch::save_text("/downloads/desempenho.txt", &alloc::format!(
                    "Fer {}: {} quadros; desenho {} ms/quadro; copia para a tela {} ms/quadro ({} px/quadro)\n",
                    env!("CARGO_PKG_VERSION"), frames, render_ms / frames as u64, pres_ms / frames as u64, pres_px / frames as u64));
            }
            if first {
                first = false;
                let (live, peak) = fer_rt::rt::heap_stats();
                println!("[fer] primeiro quadro em {} ms (desde o inicio {} ms); heap {} KiB (pico {} KiB)",
                    sys::time_ms() - t, sys::time_ms() - t_boot, live / 1024, peak / 1024);
            } else if frames % 600 == 0 {
                let [(fm, fn_), (im, in_)] = presenter.stats();
                println!("[fer] {} quadros; ultimo em {} ms; present: {} ms no total, {} px/quadro; modo {} (completo {} ms/{} quadros, incremental {} ms/{})",
                    frames, sys::time_ms() - t, pres_ms, pres_px / frames as u64, if presenter.incremental() { "incremental" } else { "completo" }, fm, fn_, im, in_);
            }
        }
        // C22.10: quadro agendado que não precisou desenhar (a animação andou sem mudar nada): o próximo vai para o vblank
        // seguinte, e o laço dorme até lá em vez de girar
        if let Some(pl) = plano.take() { compasso.quadro_vazio(&pl); }
        // C3.120 (boot rapido): o que nao e preciso para o primeiro quadro sobe depois dele, uma etapa por volta do laco
        // (a interface ja aparece e responde entre uma etapa e outra). Sem quadro (tela apagada), sobe apos 2 s mesmo assim.
        if late_stage < 3 && (!first || sys::time_ms().saturating_sub(t_boot) > 2000) {
            let t_late = sys::time_ms();
            match late_stage {
                0 => {
                    // C21: o diagnostico ACPI (somente leitura) roda no acpi-svc, nao aqui
                    // C3.186: a sondagem do Wi-Fi (e as etapas opcionais por .cfg) roda no processo wifi-diag, nao aqui
                    wifi_diag.want(WIFI_DIAG_PROBE);
                    let wf = (alloc::string::String::from("Wi-Fi: lendo o chip em processo próprio (wifi-diag)…"), alloc::vec![alloc::string::String::from("A sondagem do chip roda no processo wifi-diag; o resultado aparece aqui quando ele terminar.")]);
                    // Audio Intel HD Audio: estagio 1 (somente leitura); grava /downloads/audio-diagnostico.txt
                    let au = audio::probe();
                    shell.set_system_info(SysInfo { version: env!("CARGO_PKG_VERSION").into(), caps: sys::caps() as u32, touch: tp.summary.clone(), touch_log: tp.log.clone(), gpu: gp.summary.clone(), gpu_log: gp.log.clone(), wifi: wf.0.clone(), wifi_log: wf.1.clone(), audio: au.summary.clone(), audio_log: au.log.clone(), storage: storage_text.clone() });
                }
                1 => boot_map = boot_reports(),
                _ => { let n = Net::start(&mut shell); if let Some(pid) = n.pid { net_sup.started(pid); } net = Some(n); }
            }
            println!("[fer] boot tardio: etapa {} ({}) em {} ms; {} ms desde o inicio", late_stage, ["diagnosticos ACPI/Wi-Fi/audio", "relatorios do mapa de memoria", "net-svc"][late_stage as usize], sys::time_ms() - t_late, sys::time_ms() - t_boot);
            late_stage += 1;
        }
        let pm_files = PartMark::new(shell.needs_redraw());
        let was_busy = shell.fs_busy();
        if was_busy && !jobs.busy() {
            let t0 = sys::time_ms();
            if pacer.may_run(fer_core::pacer::Task::FsWork, t0, touch_down) {
                shell.fs_work(&mut GuiVfs { usb: &mut usb }, 64 * 1024);
                pacer.ran(fer_core::pacer::Task::FsWork, sys::time_ms(), sys::time_ms().saturating_sub(t0));
                if !shell.fs_busy() { usb.sync(); }
            }
        }
        while let Some((tab, path)) = shell.take_fs_request() {
            // pastas de pendrive vão para a tarefa de USB (abaixo); as do sistema são instantâneas
            if usb::is_usb_path(&path) { fs_pending.push((tab, path)); continue; }
            let r = list_dir(&path);
            println!("[fer] arquivos: {} -> {}", path, match &r { Ok(v) => alloc::format!("{} entradas", v.len()), Err(e) => alloc::format!("erro {}", e) });
            if path.starts_with("/downloads") { if let Ok(v) = &r { for e in v { println!("[fer] arquivos:   {} ({} bytes)", e.name, e.size); } } }
            shell.fs_listing(tab, &path, r);
        }
        if let Some(p) = shell.take_create_request() {
            let fd = sys::open(&p, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE);
            let r = if fd < 0 { Err(-fd) } else { sys::close(fd as u64); Ok(()) };
            println!("[fer] criar arquivo: {} -> {}", p, match &r { Ok(()) => alloc::string::String::from("ok"), Err(e) => alloc::format!("erro {}", e) });
            shell.file_created(&p, r);
        }
        // C21: o acpi-svc sobe cedo (ele mesmo espera os mesmos 2,5 s / 4 s de antes para ligar a bateria e os botoes);
        // a interface nunca para para o motor AML
        if !bateria_auto {
            bateria_auto = true;
            acpi.start();
            if crash_test.contains("acpi") { acpi.arm_crash_test(sys::time_ms() + 8_000); }
        }
        if !som_auto && bateria_auto && sys::time_ms() > 3500 {
            som_auto = true;
            let m = stall::timed!(stalls, "som.start (driver HDA)", som.lock().start());
            println!("[fer] {}", m);
            // C22: o driver de som e a thread de tempo real vivem no audio-svc (processo proprio)
            if crash_test.contains("audio") { som.lock().crash_at = sys::time_ms() + 8_000; som.lock().selftest = true; }
        }
        // ---- tarefas de USB em segundo plano (uma por vez; enquanto uma roda, o laço NÃO toca em `usb` nem em `scanner`) ----
        let poll_t0 = sys::time_ms();
        let polled = stall::timed!(stalls, "usb: fatia", jobs.poll());
        if jobs.busy() || polled.is_some() { job_worst = job_worst.max(sys::time_ms().saturating_sub(poll_t0)); }
        if let Some((tag, out, ms, slices)) = polled {
            let (what, ok) = match (&tag, &out) {
                (jobs::Tag::List { path, .. }, jobs::Out::List(r)) => (alloc::format!("listar {}", path), !matches!(r, Err(5))),
                (jobs::Tag::Photo { rq }, jobs::Out::Photo(r)) => (alloc::format!("imagem {}", rq.path), r.is_ok() || !r.as_ref().err().is_some_and(|e| e.contains("ler"))),
                (jobs::Tag::Tags { path }, _) => (alloc::format!("musica {}", path), true),
                (jobs::Tag::Thumb { path, .. }, _) => (alloc::format!("miniatura {}", path), true),
                (jobs::Tag::Start, _) => ("iniciar".into(), true),
                (jobs::Tag::Update, _) => ("detectar".into(), true),
                (jobs::Tag::Scan, _) => ("varredura".into(), true),
                (jobs::Tag::Load { path }, _) => (alloc::format!("carregar musica {}", path), true), // erro de leitura NÃO é travada do driver (o tempo já conta como lento)
                (jobs::Tag::Eject { name }, _) => (alloc::format!("ejetar {}", name), true),
                _ => ("tarefa".into(), true),
            };
            drv_runs += 1;
            let took = if matches!(tag, jobs::Tag::Photo { .. } | jobs::Tag::Thumb { .. }) { 0 } else { job_worst }; // decodificar é CPU, não culpa do USB
            if let Some(ev) = drivers.report("usb", sys::time_ms(), took, ok, &what) { drv_event(&mut shell, ev); drv_save = 0; }
            job_worst = 0;
            match (tag, out) {
                (jobs::Tag::Start, jobs::Out::Text(m)) => {
                    println!("[fer] {}", m);
                    // C22: teste de auto-recuperação do driver USB em processo próprio
                    if crash_test.contains("usb") { usb.crash_at = sys::time_ms() + 6_000; }
                }
                (jobs::Tag::Update, jobs::Out::Bool(true)) => { let v = usb.volume_names(); shell.set_usb_drives(v.clone()); scanner.volumes(&v, &mut shell); }
                (jobs::Tag::List { tab, path }, jobs::Out::List(r)) => {
                    println!("[fer] arquivos: {} -> {} ({} ms, {} fatias)", path, match &r { Ok(v) => alloc::format!("{} entradas", v.len()), Err(e) => alloc::format!("erro {}", e) }, ms, slices);
                    shell.fs_listing(tab, &path, r);
                }
                (jobs::Tag::Tags { path }, jobs::Out::Tags(r)) => {
                    println!("[fer] musica: abrir {} -> {}", path, match &r { Some(t) => alloc::format!("'{}' de '{}' ({:.0} s)", t.title, t.artist, t.secs), None => "nao abriu".into() });
                    shell.music_opened(&path, r.ok_or_else(|| alloc::string::String::from("o arquivo não é um MP3, AAC (M4A), WAV, FLAC, Ogg Vorbis ou Opus que eu entenda (ou não deu para ler)")));
                }
                (jobs::Tag::Photo { rq }, jobs::Out::Photo(r)) => {
                    println!("[fer] imagem: {} -> {} ({} ms)", rq.path, match &r { Ok(d) => alloc::format!("{}x{} (original {}x{})", d.w, d.h, d.orig_w, d.orig_h), Err(e) => e.clone() }, ms);
                    shell.set_photo(&rq.path, r);
                }
                (jobs::Tag::Thumb { path, size }, jobs::Out::Thumb(r)) => {
                    shell.set_thumb(&path, size, r);
                    thumb_next = sys::time_ms() + 3 * ms.max(10);
                }
                (jobs::Tag::Scan, _) => { scanner.deliver(&mut shell); }
                (jobs::Tag::Load { path }, jobs::Out::Chunk(c)) => {
                    println!("[fer] musica: leitura de {} em {}: {} bytes, {} ({} ms)", path, c.off, c.data.len(), match c.err { Some(e) => alloc::format!("erro {}", e), None => "ok".into() }, ms);
                    playback.load_done(c, usb.diag_tail(), &mut som.lock(), &mut shell);
                }
                (jobs::Tag::FilesFs { seq, open, host, gen }, jobs::Out::FilesFs(r, d)) => {
                    // a resposta volta ao atendente que pediu (Arquivos, Imagens ou Vídeos)
                    if host == 0 {
                        let pid = shell.files_pid();
                        files_host.finish(&app_manager, &mut shell, pid, gen, seq, open, r, &d);
                    } else if let Some(k) = (host as usize).checked_sub(1).filter(|k| *k < MEDIA_APPS.len()) {
                        let pid = shell.remote_pid(MEDIA_APPS[k].0);
                        media_hosts[k].finish(&app_manager, &mut shell, pid, gen, seq, open, r, &d);
                    }
                }
                (jobs::Tag::Eject { name }, jobs::Out::Eject(r)) => {
                    println!("[fer] ejetar {}: {:?}", name, r);
                    if r.is_ok() {
                        let v = usb.volume_names();
                        shell.set_usb_drives(v.clone());
                        scanner.volumes(&v, &mut shell);
                        playback.forget_under(&alloc::format!("/usb/{}", name), &mut som.lock(), &mut shell);
                    }
                    shell.eject_done(r);
                }
                _ => {}
            }
            scan_busy = scanner.busy();
            scan_note = scanner.note();
        }
        // travada em andamento (uma fatia que nunca volta é o pior caso): conta já, sem esperar a tarefa terminar
        if jobs.busy() && !jobs.cpu_bound() && job_worst >= drivercore::SLOW_MS {
            if let Some(ev) = drivers.report("usb", sys::time_ms(), job_worst, true, "fatia longa") { drv_event(&mut shell, ev); drv_save = 0; }
            job_worst = 0;
        }
        for (what, ms) in stalls.take_events() {
            let d = if what.starts_with("som") || what.starts_with("musica") { "som" } else { continue };
            drivers.report(d, sys::time_ms(), ms, true, &what);
        }
        for ev in drivers.tick(sys::time_ms()) { if let drivercore::Event::Released { name } = ev { println!("[drivers] {} saiu da quarentena (periodo de prova)", name); } }
        let usb_ok = drivers.allowed("usb", sys::time_ms());
        if !usb_ok {
            // quarentena: quem pede recebe erro na hora, em vez de congelar a tela
            for (tab, path) in core::mem::take(&mut fs_pending) { shell.fs_listing(tab, &path, Err(5)); }
        }
        while let Some(n) = shell.take_eject_request() { eject_pending.push(n); }
        if !jobs.busy() {
            // C3.185: o que o Arquivos separado deixou aberto num pendrive (o processo sumiu)
            for h in files_host.take_orphans() { usb.u_close(h); }
            for mh in media_hosts.iter_mut() { for h in mh.take_orphans() { usb.u_close(h); } }
        }
        // C3.187: pedido de pendrive do Imagens ou do Vídeos (o Arquivos tem a vez abaixo)
        if !jobs.busy() {
            if let Some(mh) = media_hosts.iter_mut().find(|h| h.ready.is_some()) {
                let (seq, op, cap) = mh.ready.take().unwrap();
                let open = matches!(op, fer_core::filesproto::Op::OpenRead(_) | fer_core::filesproto::Op::OpenWrite(_));
                let up = jobs::Ptr(&mut usb as *mut usb::Usb);
                let (host, gen) = (mh.who.id(), mh.gen);
                jobs.start(jobs::Tag::FilesFs { seq, open, host, gen }, move || { let (r, d) = fileshost::run_usb(unsafe { &mut *up.0 }, op, cap); jobs::Out::FilesFs(r, d) });
            }
        }
        if !jobs.busy() && files_host.ready.is_some() {
            // C3.185: pedido de pendrive do Arquivos separado (ele espera a resposta): primeiro da fila
            let (seq, op, cap) = files_host.ready.take().unwrap();
            let open = matches!(op, fer_core::filesproto::Op::OpenRead(_) | fer_core::filesproto::Op::OpenWrite(_));
            let up = jobs::Ptr(&mut usb as *mut usb::Usb);
            let (host, gen) = (0u8, files_host.gen);
            jobs.start(jobs::Tag::FilesFs { seq, open, host, gen }, move || { let (r, d) = fileshost::run_usb(unsafe { &mut *up.0 }, op, cap); jobs::Out::FilesFs(r, d) });
        }
        if !jobs.busy() {
            let up = jobs::Ptr(&mut usb as *mut usb::Usb);
            let now = sys::time_ms();
            if let Some(name) = eject_pending.pop() {
                let prefix = alloc::format!("/usb/{}", name);
                if shell.fs_busy() || files_host.copying() { shell.eject_done(Err("há uma cópia de arquivos em andamento; espere terminar".into())); }
                else if !usb_ok { shell.eject_done(Err("o driver USB está em quarentena; tente de novo em instantes".into())); }
                else {
                    // para o que dependia do pendrive antes de mexer nele
                    playback.forget_under(&prefix, &mut som.lock(), &mut shell);
                    fs_pending.retain(|(_, p)| !p.starts_with(&prefix));
                    let n2 = name.clone();
                    jobs.start(jobs::Tag::Eject { name }, move || jobs::Out::Eject(unsafe { &mut *up.0 }.eject(&n2)));
                }
            } else if !fs_pending.is_empty() {
                let (tab, path) = fs_pending.remove(0);
                let p2 = path.clone();
                jobs.start(jobs::Tag::List { tab, path }, move || jobs::Out::List(list_any(unsafe { &mut *up.0 }, &p2)));
            } else if let Some(p) = shell.take_music_open_request() {
                som.lock().quiesce_now();
                let p2 = p.clone();
                if usb::is_usb_path(&p) && !usb_ok { shell.music_opened(&p, Err(alloc::format!("o driver USB está em quarentena por {} s (travou várias vezes)", drivers.quarantine_left_s("usb", now)))); } else { jobs.start(jobs::Tag::Tags { path: p }, move || jobs::Out::Tags(media::read_tags(unsafe { &mut *up.0 }, &p2, 0))); }
            } else if let Some(rq) = shell.take_photo_request() {
                som.lock().quiesce_now();
                let r2 = rq.clone();
                if usb::is_usb_path(&rq.path) && !usb_ok { let m = alloc::format!("o driver USB está em quarentena por {} s (travou várias vezes)", drivers.quarantine_left_s("usb", now)); shell.set_photo(&rq.path, Err(m)); }
                else { jobs.start(jobs::Tag::Photo { rq }, move || jobs::Out::Photo(media::load_photo(unsafe { &mut *up.0 }, &r2))); }
            } else if let Some((p, off, left)) = if usb_ok { playback.load_request(now) } else { None } {
                // copia o MP3/WAV do pendrive para a RAM aos poucos, em tarefa de USB (a tela não congela se o pendrive demorar)
                let p2 = p.clone();
                jobs.start(jobs::Tag::Load { path: p }, move || jobs::Out::Chunk(media::read_chunk(unsafe { &mut *up.0 }, &p2, off, left)));
            } else if !usb_ok && !usb_started {
                // nada a fazer
            } else if !usb_started && som_auto && now > 5000 {
                usb_started = true;
                jobs.start(jobs::Tag::Start, move || jobs::Out::Text(unsafe { &mut *up.0 }.start()));
            } else if usb_started && usb_ok && now >= usb_next {
                usb_next = now + 200;
                jobs.start(jobs::Tag::Update, move || jobs::Out::Bool(unsafe { &mut *up.0 }.update(sys::time_ms())));
            } else if !touch_down && now >= thumb_next {
                if let Some((p, sz)) = shell.take_thumb_request() {
                    let p2 = p.clone();
                    if usb::is_usb_path(&p) && !usb_ok { shell.set_thumb(&p, sz, None); } else { jobs.start(jobs::Tag::Thumb { path: p, size: sz }, move || jobs::Out::Thumb(media::make_thumb(unsafe { &mut *up.0 }, &p2, sz))); }
                }
            } else if usb_ok && !playback.loading() && !playback.pending(&shell) && scanner.can_step(&shell) {
                let sp = jobs::Ptr(&mut scanner as *mut media::Scanner);
                jobs.start(jobs::Tag::Scan, move || { unsafe { &mut *sp.0 }.work(unsafe { &mut *up.0 }); jobs::Out::Unit });
            }
        }
        if drv_save == 0 || (sys::time_ms().saturating_sub(drv_save) > 20_000 && drv_runs > 0) {
            drv_save = sys::time_ms().max(1);
            drv_runs = 0;
            touch::save_text("/downloads/drivers.txt", &drivers.report_text(sys::time_ms()));
        }
        pm_files.end(&mut acc, P_FILES, shell.needs_redraw());
        let pm_sound = PartMark::new(shell.needs_redraw());
        for s in shell.take_sounds() { som.lock().play(s); }
        if let Some(p) = shell.take_peaks_request() { playback.want_peaks(p); }
        if let Some((p, pk)) = stall::timed!(stalls, "musica: decodificar", playback.pump(if jobs.busy() { None } else { Some(&mut usb) }, &mut som.lock(), &mut shell)) { shell.music_set_peaks(&p, pk); }
        pm_sound.end(&mut acc, P_SOUND, shell.needs_redraw());
        // vídeo (H.264 em MP4) do player do navegador: decodifica até o instante do relógio (o do som, se houver)
        // C3.108: medido à parte (o Monitor mostra a linha "Vídeo" e o vídeo não conta como "sistema pesado": ele usa
        // de propósito o tempo que sobra, dentro do orçamento de cada volta)
        // C22.9: a volta do vblank. Com o vídeo tocando no plano direto da tela, o quadro só troca logo depois da borda do
        // vblank (o contador de quadros 0x70040 anda no começo dele): a volta espera a borda girando (no máximo a janela
        // de 2 ms; o sono do fim da volta acorda 1,6 ms antes), escolhe o quadro pelo relógio fino do áudio e o copia
        // em seguida, de cima para baixo, à frente do feixe. As outras voltas não trocam o quadro.
        let vplay = video.active() && shell.video_clock().is_some() && last_plane_phys.is_some() && !shell.screen_off();
        if vplay && vpace.is_none() {
            let (period, hwv) = gp.hw.as_ref().map_or((16_667, false), |h| (h.frame_period_us(), h.vblank_ok()));
            vclock.reset();
            let mut v = fer_core::vpace::VPace::new(period, hwv);
            v.locked = vsync_video_cfg;
            vpace = Some(v);
            vpace_saved = false;
            if vsync_video_cfg { println!("[fer] video C22.9: preso ao vblank ({}; periodo {} us)", if hwv { "contador de quadros do painel" } else { "sem contador: grade pelo relogio" }, period); }
            else { println!("[fer] video C22.9: solto (video_vsync=0): o quadro troca a cada volta, como antes; so medido"); }
        }
        if !vplay {
            if let Some(mut v) = vpace.take() {
                v.take_window();
                let t = &v.total;
                println!("[fer] video C22.9: ritmo do video: {} quadros, cadencia regular {:.1}%, {} atrasados, {} bordas perdidas, copia {:.1} ms (pior {:.1}); {} sonos, {} acordaram depois da borda (pior +{:.1} ms); interface {} desenhos (pior {:.1} ms), {} adiados",
                    t.frames, t.regular_pct(), t.late_frames, t.late_edges, t.blit_ms / t.frames.max(1) as f32, t.blit_max_ms, t.sleeps, t.wake_late, t.wake_late_max_us as f32 / 1000.0, t.ui_draws, t.ui_max_ms, t.ui_deferred);
                // o arquivo só com o vídeo parado (nada de gravar no disco com ele tocando)
                if !vpace_saved {
                    vpace_saved = true;
                    let mode = if !v.locked { "solto (video_vsync=0): troca a cada volta, como antes" } else if v.hw { "preso ao vblank pelo contador do painel" } else { "grade de 60 Hz pelo relogio (sem contador)" };
                    let mut txt = alloc::format!("Fer {} - ritmo do ultimo video (C22.9)\n", env!("CARGO_PKG_VERSION"));
                    txt.push_str(&alloc::format!("modo: {}\nperiodo da varredura: {} us\nquadros na tela: {}\n", mode, v.period_us, t.frames));
                    txt.push_str(&alloc::format!("cadencia regular: {:.2}% ({} quebras: varreduras diferentes do que o tempo dos quadros pede, ou quadros pulados)\n", t.regular_pct(), t.irregular));
                    txt.push_str(&alloc::format!("quadros que chegaram atrasados do decodificador: {}\nbordas do vblank perdidas (a volta chegou tarde): {}\n", t.late_frames, t.late_edges));
                    txt.push_str(&alloc::format!("espera media pela borda: {:.2} ms\ncopia do quadro: {:.2} ms em media, pior {:.2} ms\n", t.spin_us as f32 / 1000.0 / t.edges.max(1) as f32, t.blit_ms / t.frames.max(1) as f32, t.blit_max_ms));
                    txt.push_str(&alloc::format!("deslocamento de fase final: {:+.1} ms\nsonos ate a borda: {}, acordaram depois da borda: {} (pior atraso +{:.1} ms)\n", v.bias() * 1e3, t.sleeps, t.wake_late, t.wake_late_max_us as f32 / 1000.0));
                    txt.push_str(&alloc::format!("desenhos da interface durante o video: {} (media {:.2} ms, pior {:.2} ms); adiados para nao cruzar a borda: {}\n",
                        t.ui_draws, t.ui_ms / t.ui_draws.max(1) as f32, t.ui_max_ms, t.ui_deferred));
                    touch::save_text("/downloads/video-ritmo.txt", &txt);
                }
            }
        }
        let mut vedge = 0u64;
        let mut vpick = video::Pick::default();
        if vturn_done {
            // a volta do vblank já escolheu e copiou o quadro no começo do laço: aqui só mensagens e decodificação
            vpick = video::Pick { now: false, smooth: None, bias: 0.0, defer_io: false };
        } else if let Some(vp) = vpace.as_mut().filter(|v| !v.locked) {
            // modo antigo: escolhe a cada volta e copia na hora; a "borda" é o agora (só para medir a cadência)
            vedge = fer_rt::kernel_kit::system_time();
            let _ = vp;
        } else if let Some(vp) = vpace.as_mut() {
            let now = fer_rt::kernel_kit::system_time();
            if vp.due(now) {
                vedge = vblank_edge(vp, gp.hw.as_mut(), now);
                let src = som.lock().audio_clock_now(); // só o do áudio (o do player já é o tempo do sistema)
                let smooth = src.map(|a| vclock.update(a, fer_rt::kernel_kit::system_time()));
                vpick = video::Pick { now: true, smooth, bias: vp.bias(), defer_io: true };
            } else {
                vpick = video::Pick { now: false, smooth: None, bias: 0.0, defer_io: false };
            }
        }
        video.set_pick(vpick);
        video.set_io_deadline(vpace.as_ref().filter(|v| v.locked).and_then(|vp| io_deadline(vp, shell.needs_redraw(), ui_est_us)));
        if !jobs.busy() {
            let tv = tsc();
            let t0 = sys::time_ms();
            // C3.123: em interação, um quadro que costuma passar de ~8 ms espera (no máximo 100 ms seguidos)
            let decode = pacer.may_run(fer_core::pacer::Task::VideoDecode, t0, touch_down);
            stall::timed!(stalls, "video: decodificar", video.service(&mut shell, &mut usb, decode));
            if shell.video_hidden() != video_hidden {
                video_hidden = !video_hidden;
                println!("[fer] video C3.190: {}", if video_hidden { "fora da tela: imagem e decodificacao pausadas (o som continua)" } else { "na tela de novo" });
            }
            if decode && video.active() { pacer.ran(fer_core::pacer::Task::VideoDecode, sys::time_ms(), sys::time_ms().saturating_sub(t0)); }
            acc.video += tsc().wrapping_sub(tv);
        }
        if let (Some(vp), Some((pts, tp))) = (vpace.as_mut(), video.picked) { vp.note_pick(pts, tp, vedge); vdiag_pick = Some((pts, tp, vp.bias())); }
        // C22.9: a cada 2 s, os relógios da escolha (serial): o do shell, o fino do áudio, o usado e o último quadro
        if let Some((p, t, b)) = vdiag_pick.filter(|_| vdiag_on && vpace.is_some() && sys::time_ms().saturating_sub(vdiag_ms) >= 2000) {
            vdiag_ms = sys::time_ms();
            let base = shell.video_clock().unwrap_or(-1.0) as f64;
            println!("[fer] video C22.9: relogio do shell {:.3} s, escolha {:.3} s ({:+.1} ms, fase {:+.1} ms), quadro pts {:.3} ({:+.1} ms vencido), fila {}; relogio filtrado: {} ressincronizacoes, maior desvio {:.1} ms",
                base, t, (t - base) * 1e3, b * 1e3, p, (t - p) * 1e3, video.ready_len(), vclock.resyncs, vclock.worst_err * 1e3);
        }
        // C3.121: quadro novo no plano: do YUV direto para o retangulo do framebuffer, numa passada. Nao redesenha a
        // interface, nao passa pelo canvas, nao compara linhas: so os pixels do video sao escritos.
        if let Some(r) = last_plane_phys.filter(|_| video.plane_pending() && !shell.screen_off()) {
            let tv = tsc();
            let bright = if hw_ok { 1.0 } else { shell.brightness() };
            // C3.177: com o plano por hardware, um quadro novo e uma escrita (troca no vblank): sem espera, sem pixels
            if !try_overlay(&mut video, gp.hw.as_mut(), r, bright, false) {
                // C22.9: preso ao vblank, a volta já está na borda (nada de esperar outra)
                if !vpace.as_ref().is_some_and(|v| v.locked) { if let Some(h) = gp.hw.as_mut() { h.wait_vsync(); } }
                video.blit_plane(dst, pitch_px, r, plane_format(&fb, bright), false);
                unsafe { core::arch::x86_64::_mm_sfence(); }
            }
            if let Some(vp) = vpace.as_mut() { vp.note_blit(tsc().wrapping_sub(tv) as f32 / tsc_khz); }
            acc.video += tsc().wrapping_sub(tv);
        }
        // C22.9: o que esperou a cópia (blocos do pendrive pedidos pelo motor)
        if vpick.defer_io {
            if let Some(vp) = vpace.as_ref() { video.set_io_deadline(io_deadline(vp, shell.needs_redraw(), ui_est_us)); }
            video.late_work(&mut usb);
        }
        // C3.177: o video saiu da tela (coberto, fechado, girado): o plano por hardware desliga e devolve a DDB ao plano 1
        if last_plane_phys.is_none() || !video.active() {
            if let Some(h) = gp.hw.as_mut() { if h.overlay_active() { h.overlay_hide(); video.overlay_shown(false); presenter.invalidate(); shell.request_redraw(); } }
        }
        // app Vídeos: varredura e capas (um passo por volta, nunca com vídeo tocando)
        let pm = PartMark::new(shell.needs_redraw());
        if !jobs.busy() {
            let t0 = sys::time_ms();
            if pacer.may_run(fer_core::pacer::Task::Library, t0, touch_down) {
                stall::timed!(stalls, "videos: biblioteca", vidlib.service(&mut shell, &mut usb, usb_ok));
                pacer.ran(fer_core::pacer::Task::Library, sys::time_ms(), sys::time_ms().saturating_sub(t0));
            }
        }
        pm.end(&mut acc, P_VIDLIB, shell.needs_redraw());
        let pm_sound = PartMark::new(shell.needs_redraw());
        // C3.123: a cada 5 s, quanto tempo a tela levou para responder à entrada (e quanto trabalho de fundo esperou)
        if sys::time_ms().saturating_sub(pacer_at) >= 5000 {
            pacer_at = sys::time_ms();
            if let Some(r) = pacer.take_report() {
                let line = alloc::format!("{:>7.1} s  entradas {:>3}  latencia entrada->tela media {:>5.1} ms  pior {:>4} ms  acima de 50 ms {:>3}  adiado: video {} biblioteca {} arquivos {}",
                    pacer_at as f32 / 1000.0, r.samples, r.avg_ms, r.max_ms, r.over_50ms, r.deferred[0], r.deferred[1], r.deferred[2]);
                println!("[fer] responsividade C3.123: {}", line.trim_start());
                if pacer_log.len() >= 60 { pacer_log.remove(0); }
                pacer_log.push(line);
                let mut t = String::from("Responsividade da interface (C3.123): latencia do toque/mouse/tecla ate o quadro na tela, a cada 5 s.\nquando     \n");
                for l in &pacer_log { t.push_str(l); t.push('\n'); }
                touch::save_text("/downloads/responsividade.txt", &t);
            }
        }
        // o relógio do app só anda quando a faixa realmente sai pelo som; faixa que falhou não fica "tocando" calada
        shell.music_hold(playback.holding(&shell));
        if playback.failed(&shell) && shell.music_playing() { shell.music_stop(); }
        stall::timed!(stalls, "som.update", som.lock().update(shell.music_track(), shell.music_pos(), shell.music_playing(), shell.volume(), shell.envolvente()));
        // C3.125: relógio mestre = o áudio que saiu pelo HDA (música e vídeo com som seguem este, não o relógio da tela)
        if let Some(t) = som.lock().audio_clock() { shell.music_audio_clock(t); }
        pm_sound.end(&mut acc, P_SOUND, shell.needs_redraw());
        shell.set_music_note(&if !playback.status.is_empty() { playback.status.clone() } else if scan_busy { scan_note.clone() } else if som_auto && !som.lock().sound_ready() { "Sem driver de som: a reprodução é silenciosa".into() } else { String::new() });
        let pm = PartMark::new(shell.needs_redraw());
        {
            let mut pressed: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
            stall::timed!(stalls, "acpi-svc: mensagens", acpi.poll(&mut shell, sys::time_ms(), &mut pressed));
            stalls.flush();
            media::flush_log();
            for b in pressed { shell.hw_button(b); }
            shell.set_battery(acpi.battery.map(|(pct, charging)| fer_core::shell::BatteryInfo { pct, charging }));
            // C25: o detalhe para Configurações → Bateria e o testador do Monitor
            shell.set_battery_detail(acpi.detail.map(|d| fer_core::shell::BatteryDetail { pct: d.pct, state: d.state, ac: d.ac, critical: d.critical, count: d.count,
                minutes: d.minutes, volt_mv: d.volt_mv, power_mw: d.power_mw, remaining_mwh: d.remaining_mwh, full_mwh: d.full_mwh, design_mwh: d.design_mwh,
                design_mv: d.design_mv, cycles: d.cycles }));
            if let Some(n) = acpi.names.take() { shell.set_battery_names(&n); }
        }
        pm.end(&mut acc, P_ACPI, shell.needs_redraw());
        let pm_svc = PartMark::new(shell.needs_redraw());
        // C21: vigia dos serviços (rede e mídia; bateria/botões no `acpi.poll`): quem caiu é recriado sozinho
        let now_s = sys::time_ms();
        if now_s >= sup_next {
            sup_next = now_s + 100;
            if let Some(n) = net.as_mut() {
                if let Some(pid) = n.pid {
                    if !sys::proc_alive(pid) {
                        n.pid = None;
                        n.ep = None;
                        n.outbox.clear();
                        shell.net_lost();
                        let v = net_sup.died(now_s);
                        servicos::report(&mut shell, "net-svc (rede e Wi-Fi)", v, now_s);
                        // o navegador em processo próprio só pode falar com o endpoint antigo: fecha com aviso
                        if let Some(wp) = shell.web_pid() {
                            shell.web_app_failed("A rede foi reiniciada; abra o navegador de novo".into());
                            end_child(&mut app_manager, wp, 1);
                        }
                    }
                }
            }
            if net.as_ref().is_some_and(|n| n.pid.is_none()) && net_sup.due(now_s) {
                let n = Net::start(&mut shell);
                match n.pid {
                    Some(pid) => { net_sup.started(pid); web_net_ep = n.ep.unwrap_or(0); println!("[supervisor] net-svc recriado em {} ms depois da queda ({}a vez)", now_s.saturating_sub(net_sup.fell_at), net_sup.restarts); }
                    None => { let v = net_sup.died(now_s); servicos::report(&mut shell, "net-svc", v, now_s); }
                }
                net = Some(n);
            }
            if let Some(v) = video.supervise(now_s) { servicos::report(&mut shell, "media-svc (vídeo)", v, now_s); }
            video.supervise_due(now_s);
            // teste de auto-recuperação (`fer.test.crash=net,media`)
            if let Some(pid) = net.as_ref().and_then(|n| n.pid) {
                if crash_net_at == 1 { crash_net_at = now_s + 6_000; }
                if crash_net_at > 1 && now_s >= crash_net_at { crash_net_at = 0; println!("[supervisor] teste: derrubando o net-svc de proposito"); let _ = sys::terminate(pid, 99); }
            }
            if crash_media_at == 1 && video.crash_test() { crash_media_at = 0; println!("[supervisor] teste: derrubei o media-svc de proposito"); }
        }
        // C3.186: os diagnosticos do chip Wi-Fi (cartoes de Ajustes) rodam no processo wifi-diag; o numero de cada um e a
        // posicao nesta lista + 1 (0 e a sondagem da partida)
        let asked = [
            shell.take_wifi_step2(),
            shell.take_wifi_ce_preflight(),
            shell.take_wifi_rom_reset(),
            shell.take_wifi_rom_diag(),
            shell.take_wifi_c345_diag(),
            shell.take_wifi_c346_profile(),
            shell.take_wifi_c347_dma_plan(),
            shell.take_wifi_c348_dma_alloc(),
            shell.take_wifi_c349_dma_prepare(),
            shell.take_wifi_c350_cache_test(),
            shell.take_wifi_c351_sync_test(),
            shell.take_wifi_c352_bmi_preflight(),
            shell.take_wifi_c353_dmar_audit(),
            shell.take_wifi_c356_dmar_scopes(),
            shell.take_wifi_c357_pci_topology(),
            shell.take_wifi_c359_dmar_path(),
            shell.take_wifi_c360_dmar_units(),
            shell.take_wifi_c361_iommu_preflight(),
            shell.take_wifi_c363_iommu_tables(),
            shell.take_wifi_c364_iommu_audit(),
            shell.take_wifi_c366_rmrr_detail(),
            shell.take_wifi_c367_scope_correlation(),
            shell.take_wifi_c368_dma_policy(),
            shell.take_wifi_c369_context_plan(),
            shell.take_wifi_c370_pci_policy_audit(),
            shell.take_wifi_c371_global_pci_audit(),
            shell.take_wifi_c385_vtd_dma_audit(),
            shell.take_wifi_c386_pci_isolation_audit(),
            shell.take_wifi_c387_dmar_scope_classification(),
            shell.take_wifi_c388_dma_isolation_eligibility(),
            shell.take_wifi_c389_root_context_plan(),
            shell.take_wifi_c354_full_safe_suite(),
        ];
        for (i, on) in asked.iter().enumerate() {
            if !on { continue; }
            if shell.wifi_info().on() {
                shell.notify("Desligue o Wi-Fi antes dos diagnósticos: com ele ligado, o chip é do serviço de rede".into());
            } else {
                println!("[fer] diagnostico do Wi-Fi {} pedido pelo usuario (vai para o wifi-diag)", i + 1);
                wifi_diag.want(i as u8 + 1);
                shell.notify("Diagnóstico do Wi-Fi rodando em processo próprio; o resultado aparece aqui quando terminar".into());
            }
        }
        wifi_diag.step(&mut app_manager, &mut shell);
        if let Some(p) = shell.take_text_request() {
            let r = read_file(&p, fer_core::shell::MAX_TEXT).ok_or(-2i64);
            println!("[fer] texto: {} -> {}", p, match &r { Ok((b, cut)) => alloc::format!("{} bytes{}", b.len(), if *cut { " (cortado)" } else { "" }), Err(e) => alloc::format!("erro {}", e) });
            shell.set_text(&p, r);
        }
        if let Some(a) = shell.take_power_action() {
            // C22.4: o que ainda esperava para ir ao disco vai agora (o kernel descarrega o disco antes de desligar)
            prefs_saver.flush(prefs::Prefs::da(&shell));
            if let Some(mut ww) = wall_writer.take() {
                if ww.finish() && prefs::save_cfg(WALL_FILE, &alloc::format!("{} {}\n", fer_core::wallpaper::COUNT, ww.tag)) { println!("[fer] papel de parede: {} (foto), gravado no disco", fer_core::wallpaper::COUNT); }
            }
            prefs::flush_disks(if a == PowerAction::Shutdown { "desligar" } else { "reiniciar" });
            println!("[fer] pedindo ao kernel para {}", if a == PowerAction::Shutdown { "desligar" } else { "reiniciar" });
            // C3.125: para desligar, o motor AML avalia o `\_S5_` e roda o `\_PTS(5)`; o kernel escreve o S5 nos registradores ACPI
            let s5 = if a == PowerAction::Shutdown { acpi.prepare_s5() } else { None };
            println!("[fer] S5 pelo AML: {:?}", s5);
            let r = sys::power_s5(if a == PowerAction::Shutdown { fer_rt::abi::POWER_OFF } else { fer_rt::abi::POWER_REBOOT }, s5);
            println!("[fer] power falhou (errno {}): sem CAP_POWER?", r);
            shell.lock_now();
        }
        pm_svc.end(&mut acc, P_SVC, shell.needs_redraw());
        // C27.3: `lap!` avança a marca. Antes somava sem avançar: o mesmo trecho ia para "Atualização" e de novo para
        // "Espera", e o "trabalho por volta" do Monitor saía 0 quando esse trecho era o mais pesado
        acc.update += lap!();
        // dedo na tela ou animando: nao dorme (o Monitor mostrou o sono de 8-12 ms arredondado a 10-20 ms como 70% da volta).
        // C3.130: o relogio do kernel e de 1 ms, entao o sono pedido e o sono dado. Video tocando: 3 ms (o quadro da hora sai
        // no maximo 3 ms atrasado; antes o `sleep_ms(1)` virava 10..20 ms e derrubava o 1080p para ~20 qps). Parado com
        // toque ativo: 8 ms (~100 leituras/s; com 1 ms a leitura I2C de ~1,7 ms comeria o processador).
        let video_playing = shell.video_clock().is_some();
        // C22.1: com toque e sem dedo na tela, 16 ms (60 Hz): o input-svc lê o painel e guarda tudo no anel, então
        // acordar a cada 8 ms só gastava bateria e esquentava o tablet; tocando, continua 0
        // C27.6: com o vídeo tocando ATRÁS de outra janela não há quadro para mostrar: 16 ms, como com música (eram 3 ms:
        // ~300 voltas por segundo e um quarto de um núcleo só para o som, que tem mais de 1 s pronto)
        // C22.7: com a porta de acordar, parado e sem ninguém digitando há 2 s, 33 ms: o input-svc acorda a interface na
        // hora em que o dedo encosta (campainha; C27: pela volta da interface), então o primeiro toque não espera o fim do sono
        let quiet = wake_port.is_some() && sys::time_ms().saturating_sub(last_input_ms) > 2000;
        // C25: tela apagada sem música, vídeo nem trabalho de fundo: 250 ms (o botão liga/desliga e o toque acordam a
        // interface na hora pela campainha na volta dela, C27); antes eram 30 ms a noite inteira
        // C26: a música, o vídeo e o trabalho de fundo seguram o sono profundo; nele a volta dura 1 s (o botão
        // liga/desliga e o toque acordam a interface na hora pela porta)
        let bg_busy = som.lock().busy() || video_playing || jobs.busy();
        shell.set_background_busy(bg_busy);
        let off_wait = if bg_busy { 30 } else if wake_port.is_some() { if shell.deep_sleeping() { 1000 } else { 250 } } else { 100 };
        let wait: u64 = if shell.screen_off() { off_wait } else if jobs.busy() { 2 } else if touch_down || shell.is_animating() || ranim.is_some() { 0 } else if video_playing && !shell.video_hidden() { 3 } else if touch.is_some() { if quiet { 33 } else { 16 } } else if som.lock().busy() { 8 } else if shell.is_ambient() { 60 } else { 25 };
        // C22.9: a espera vai até o PRAZO da volta, não é um sono fixo depois do trabalho: uma volta que já trabalhou 30 ms
        // dorme só o que falta para os 33 (antes dormia 33 a mais, e o Monitor mostrava "descanso" com a interface lenta)
        let worked_ms = (tsc().wrapping_sub(t_loop) as f32 / tsc_khz) as u64;
        let wait = if wait > 3 { wait.saturating_sub(worked_ms).max(1) } else { wait };
        // C22.9: vídeo preso ao vblank: dorme até 1,6 ms antes do próximo vblank (em µs), em vez de acordar a cada 3 ms
        // C22.10: com quadro pendente, dorme até o início planejado do próximo: um quadro por varredura (antes, animando, o
        // laço não dormia e desenhava várias vezes por varredura). Com o dedo na tela, no máximo 2 ms (a leitura do toque)
        let frame_wait_us: Option<u64> = if compasso_on && ranim.is_none() && !jobs.busy() && !shell.screen_off() && !vpace.as_ref().is_some_and(|v| v.locked) && (shell.needs_redraw() || shell.is_animating()) {
            let n = fer_rt::kernel_kit::system_time();
            let pl = planejar_quadro(&mut compasso, &shell, n, input_since_frame, touch_down);
            let fw = pl.inicio.saturating_sub(n);
            Some(if touch_down { fw.min(2_000) } else { fw })
        } else { None };
        let wait_us = match vpace.as_ref() {
            // com desenho pendente (adiado na volta do vblank), não dorme: a próxima volta desenha
            // adiado por não caber: dorme até a borda, mas se uma borda acabou de ser atendida nesta volta (a do meio
            // do laço), volta já para desenhar no melhor momento
            Some(v) if v.locked && video_playing && wait == 3 && shell.needs_redraw() && (!ui_budget_defer || v.just_after_edge(fer_rt::kernel_kit::system_time())) => 0,
            Some(vp) if vp.locked && video_playing && wait == 3 => vp.sleep_us(fer_rt::kernel_kit::system_time()),
            _ => match frame_wait_us { Some(f) if wait == 0 => f, Some(f) => f.min(wait * 1000), None => wait * 1000 },
        };
        let wait = wait_us.div_ceil(1000);
        let vwake_want = (vpace.as_ref().is_some_and(|v| v.locked) && video_playing && wait_us > 0).then(|| fer_rt::kernel_kit::system_time() + wait_us);
        if wait_us > 0 {
            // C27: dorme na própria volta. A campainha do toque e do botão, as respostas dos serviços e (com a tela
            // acesa) os eventos acordam na hora; o progresso de download espera o fim do prazo
            let t0w = sys::time_ms();
            let woke = ipc::wait(wait_us, shell.screen_off());
            let took = sys::time_ms().saturating_sub(t0w);
            if woke { wake_stats.0 += 1; }
            // passou do prazo (o defeito da tentativa da C22.3): conta e mostra no serial
            if took > wait + 4 { wake_stats.1 += 1; wake_stats.2 = wake_stats.2.max(took - wait); }
        }
        if let (Some(want), Some(vp)) = (vwake_want, vpace.as_mut()) { vp.note_wake(want, fer_rt::kernel_kit::system_time()); }
        if sys::time_ms().saturating_sub(wake_stats.3) >= 30_000 {
            let r = ipc::stats();
            if wake_stats.0 > 0 || wake_stats.1 > 0 { println!("[fer] sono: {} acordadas pela volta, {} sonos alem do prazo (pior +{} ms) em 30 s; rodovias desde o boot: ida {}, volta {} ({} respostas, {} campainhas)", wake_stats.0, wake_stats.1, wake_stats.2, r.ida, r.volta, r.respostas, r.campainhas); }
            wake_stats = (0, 0, 0, sys::time_ms());
        }
        // Ultima medicao do ciclo: nao atualiza `mark`, que nao sera lido novamente nesta iteracao.
        let slept = tsc().wrapping_sub(mark);
        acc.sleep += slept;
        // C22.3: a volta conta só o TRABALHO (sem o sono): antes o Monitor mostrava "15,8 ms por volta" com a interface
        // parada, que era só ela dormindo 16 ms esperando o próximo evento
        let cyc = tsc().wrapping_sub(t_loop).saturating_sub(slept).saturating_sub(core::mem::take(&mut acc.feixe_volta));
        acc.loops += 1; acc.cycle += cyc; acc.cycle_max = acc.cycle_max.max(cyc);
        // entrega ao Monitor a cada ~0,5 s
        let nowm = sys::time_ms();
        if nowm.saturating_sub(win_ms0) >= 500 {
            let dm = (nowm - cal_ms0).max(1);
            let khz = if dm >= 100 { tsc().wrapping_sub(cal_tsc0) / dm } else { 1_600_000 }.max(100_000) as f32; // ciclos por ms
            tsc_khz = khz;
            let ms = |t: u64| t as f32 / khz;
            let secs = (nowm - win_ms0) as f32 / 1000.0;
            let lp = acc.loops.max(1) as f32;
            let fr = acc.frames.max(1) as f32;
            let (polls, empty, errs, _) = touch.as_ref().map_or((0, 0, 0, 0), |t| t.stats());
            let (dp, de) = (polls.saturating_sub(prev_polls), empty.saturating_sub(prev_empty));
            prev_polls = polls; prev_empty = empty;
            let (live, peak) = fer_rt::rt::heap_stats();
            hist.push(ms(acc.cycle_max));
            // C22.9: a atualização por parte, quem pediu os quadros e o processador
            let mut parts: Vec<(alloc::string::String, f32)> = (P_NET..PARTS.len()).map(|i| (PARTS[i].into(), ms(acc.parts[i]) / lp)).collect();
            let known: u64 = acc.parts[P_NET..].iter().sum();
            parts.push(("outros".into(), ms(acc.update.saturating_sub(acc.video).saturating_sub(known)) / lp));
            parts.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(core::cmp::Ordering::Equal));
            let mut why: Vec<(alloc::string::String, f32)> = (0..PARTS.len()).filter(|&i| acc.why[i] > 0).map(|i| (PARTS[i].into(), acc.why[i] as f32 / secs)).collect();
            if why_monitor > 0 { why.push(("Monitor (números novos)".into(), why_monitor as f32 / secs)); }
            why.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(core::cmp::Ordering::Equal));
            let partial_per_s = (shell.frames_partial - partial_prev) as f32 / secs;
            partial_prev = shell.frames_partial;
            // C22.9: o ritmo do vídeo nesta janela
            // C22.9: quem gastou o processador nesta janela (% de um núcleo)
            let procs_line = {
                let now_us = fer_rt::kernel_kit::system_time();
                let dt = now_us.saturating_sub(proc_prev_us).max(1) as f32;
                proc_prev_us = now_us;
                let mut cur = alloc::collections::BTreeMap::new();
                let mut rows: Vec<(f32, alloc::string::String)> = Vec::new();
                for (pid, name, us) in sys::proc_cpu() {
                    let d = proc_prev.get(&pid).map_or(0, |&p| us.saturating_sub(p));
                    cur.insert(pid, us);
                    if d > 0 { rows.push((100.0 * d as f32 / dt, name)); }
                }
                proc_prev = cur;
                rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(core::cmp::Ordering::Equal));
                let top: Vec<alloc::string::String> = rows.iter().filter(|r| r.0 >= 0.5).take(6).map(|(p, n)| alloc::format!("{} {:.0}", n, p)).collect();
                if top.is_empty() { alloc::string::String::new() } else { alloc::format!("Processos (% de um núcleo): {}", top.join(" · ")) }
            };
            let vline = match vpace.as_mut() { Some(vp) => { let w = vp.take_window(); fer_core::vpace::monitor_line(&w, secs, Some(vp)) } None => alloc::string::String::new() };
            let cpu_now = sys::cpu_stats();
            // C22.9: o repouso (MWAIT C6 ou hlt) e quanto o pacote ficou nos estados fundos (é o que esfria o tablet)
            let idle_now = sys::cpu_idle();
            let idle_line = match (idle_prev.as_ref(), idle_now.as_ref()) { (Some(a), Some(b)) => sys::cpu_idle_text(a, b), _ => alloc::string::String::new() };
            idle_prev = idle_now;
            // C25: energia do processador (RAPL) e acordadas por segundo, para o Monitor e o testador da bateria
            let energy_now = sys::energy();
            let er = match (energy_prev.as_ref(), energy_now.as_ref()) { (Some(a), Some(b)) => sys::energy_rates(a, b, khz as u64), _ => None };
            let epp = energy_now.map_or(0, |e| e.epp);
            let rapl = energy_now.is_some_and(|e| e.rapl);
            energy_prev = energy_now;
            let (pkg_mw, cores_mw, gfx_mw, wakes_per_s) = er.unwrap_or((0, 0, 0, 0.0));
            if er.is_some() { shell.set_energy(fer_core::shell::EnergySample { rapl, pkg_mw, cores_mw, gfx_mw, wakes_per_s, epp }); }
            let (mut cpu_cores, mut cpu_busy) = (Vec::new(), 0.0f32);
            if let (Some(a), Some(b)) = (cpu_prev, cpu_now) {
                let dt = b.tsc.wrapping_sub(a.tsc).max(1) as f32;
                for i in 0..(b.cpus as usize).min(8) { cpu_cores.push((100.0 * (1.0 - b.idle[i].wrapping_sub(a.idle[i]) as f32 / dt)).clamp(0.0, 100.0)); }
                if !cpu_cores.is_empty() { cpu_busy = cpu_cores.iter().sum::<f32>() / cpu_cores.len() as f32; }
            }
            let c = cpu_now.unwrap_or_default();
            cpu_prev = cpu_now;
            // IA32_THERM_STATUS: bit 31 = leitura valida, 22:16 = graus abaixo do limite; bit 0 = segurado pela
            // temperatura agora, bit 10 = segurado pelo limite de energia agora (o mesmo no do pacote)
            let headroom = (c.therm & sys::THERM_READING_VALID != 0).then_some(((c.therm >> 16) & 0x7F) as u32);
            let lim = sys::THERM_NOW | sys::THERM_POWER_LIMIT_NOW;
            let throttled = c.therm & lim != 0 || c.pkg_therm & lim != 0;
            let cpu_mode = match c.mode { 1 => "HWP", 2 => "nominal", _ => if c.flags & sys::CPU_F_OFF != 0 { "desligado (fer.cpufreq=0)" } else if c.flags & sys::CPU_F_INTEL != 0 { "nenhum" } else { "" } }.into();
            let pd = fer_core::shell::PerfData {
                boot_map: boot_map.clone(),
                uptime_s: (nowm / 1000) as u32,
                loops_per_s: acc.loops as f32 / secs, fps: acc.frames as f32 / secs,
                cycle_ms: ms(acc.cycle) / lp, cycle_max_ms: ms(acc.cycle_max),
                touch_ms: ms(acc.touch) / lp, input_ms: ms(acc.input) / lp, update_ms: ms(acc.update.saturating_sub(acc.video)) / lp, video_ms: ms(acc.video) / lp, sleep_ms: ms(acc.sleep) / lp,
                render_ms: ms(acc.render) / fr, present_ms: ms(acc.present.saturating_sub(acc.feixe)) / fr,
                touch_polls_per_s: dp as f32 / secs, i2c_read_ms: ms(acc.poll_ticks) / acc.polls.max(1) as f32,
                empty_pct: if dp > 0 { 100.0 * de as f32 / dp as f32 } else { 0.0 }, i2c_errors: errs, touch_active: touch.is_some() && !touch_dead,
                heap_kib: (live / 1024) as u32, heap_peak_kib: (peak / 1024) as u32, heap_limit_kib: (fer_rt::rt::heap_size() / 1024) as u32,
                hist: { if hist.len() > 120 { let k = hist.len() - 120; hist.drain(..k); } hist.clone() },
                update_parts: parts, redraw_why: why, partial_per_s,
                cpu_mhz: c.cur_mhz, cpu_base_mhz: c.base_mhz, cpu_busy_pct: cpu_busy, cpu_cores, cpu_headroom_c: headroom, cpu_throttled: throttled, cpu_mode,
                cpu_smp: if cpu_now.is_some() {
                    let mut t = sys::smp_text(c.smp, c.cpus);
                    let l = sys::lapic_text(c.lapic_notes, c.lapic_base);
                    if !l.is_empty() { t.push_str(" ("); t.push_str(&l); t.push(')'); }
                    t
                } else { alloc::string::String::new() },
                cpu_smp_ok: c.smp & 0xFF == 1 && c.cpus >= (c.smp >> 8) & 0xFF,
                video_line: vline,
                frame_line: compasso.linha_monitor(secs),
                procs_line,
                audio_line: som.lock().monitor_line(),
                idle_line,
                pkg_mw, cores_mw, gfx_mw, wakes_per_s, epp,
                bat: Default::default(),
            };
            // C22.9: o mesmo que o Monitor mostra, em texto, a cada 10 s (para mandar o arquivo em vez de fotos)
            if nowm.saturating_sub(perf_file_at) >= 10_000 {
                perf_file_at = nowm;
                let mut t = alloc::format!("Fer {} — desempenho aos {} s ({:.0} voltas/s, {:.0} quadros/s; volta media {:.1} ms, pior {:.0} ms)\n", env!("CARGO_PKG_VERSION"), nowm / 1000, pd.loops_per_s, pd.fps, pd.cycle_ms, pd.cycle_max_ms);
                t.push_str(&alloc::format!("desenho {:.1} ms/quadro, copia {:.1} ms/quadro, atualizacao {:.1} ms/volta, video {:.1}, toque {:.1}, entrada {:.1}, espera {:.1}\n", pd.render_ms, pd.present_ms, pd.update_ms, pd.video_ms, pd.touch_ms, pd.input_ms, pd.sleep_ms));
                for (_, l) in fer_core::shell::perf_extra_lines(&pd) { t.push_str(&l); t.push('\n'); }
                for (_, l) in fer_core::shell::perf_advise(&pd) { t.push_str("- "); t.push_str(&l); t.push('\n'); }
                touch::save_text("/downloads/desempenho-agora.txt", &t);
            }
            // teste do toque: onde vai o tempo do laço (para separar desenho, toque, serviços)
            if touch::test_mode() && (touch_down || was_down) {
                println!("[perf] laco: {:.0} voltas/s {:.0} quadros/s | volta media {:.1} ms maior {:.0} ms | toque {:.1} entrada {:.1} atualizar {:.1} dormir {:.1} | desenho {:.1} entrega {:.1} ms/quadro",
                    pd.loops_per_s, pd.fps, pd.cycle_ms, pd.cycle_max_ms, pd.touch_ms, pd.input_ms, pd.update_ms, pd.sleep_ms, pd.render_ms, pd.present_ms);
            }
            let d0 = shell.needs_redraw();
            shell.set_perf(pd);
            why_monitor = (!d0 && shell.needs_redraw()) as u32;
            acc = Acc::default();
            win_ms0 = nowm; let _ = win_tsc0; win_tsc0 = tsc();
            if nowm - cal_ms0 > 4000 { cal_ms0 = nowm; cal_tsc0 = tsc(); }
        }
    }
}
