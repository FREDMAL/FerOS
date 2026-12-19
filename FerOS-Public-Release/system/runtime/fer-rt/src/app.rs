//! C3.159: catalogo VFS e gerenciador de processos de aplicativos do Fer.
//!
//! Cada processo filho possui espaco de enderecos, PID e endpoint IPC proprios.
//! O runtime pode iniciar programas do catalogo ou pacotes `.fer` carregados do VFS.
//! Cada filho tem PID, CR3, descritores e endpoint IPC proprios; capabilities nunca escalam.
use crate::sys;
use alloc::string::String;
use alloc::vec::Vec;
use crate::abi::O_READ;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppProcess {
    /// ID do catalogo (0 quando iniciado por caminho `.fer`).
    pub program: u32,
    pub from_file: bool,
    pub pid: u32,
    /// Endpoint IPC escolhido pelo kernel; zero quando o app nao pediu CAP_IPC.
    pub endpoint: u32,
    pub capabilities: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchError { Kernel(i64), MissingSpawnCapability }

/// Registro local dos processos iniciados por este runtime. Nao substitui a tabela
/// de processos do kernel: e apenas a visao do processo-pai.
pub struct AppManager {
    running: Vec<AppProcess>,
    running_files: Vec<(u32, String)>,
    /// Titulos publicados pelo proprio processo via FerApp IPC.
    running_titles: Vec<(u32, String)>,
    running_surfaces: Vec<AppSurface>,
}

/// Estado apresentado pelo catalogo. `Running` significa iniciado por este
/// AppManager; o runtime ainda nao possui uma syscall global de enumeracao de PIDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppState { Installed, Running }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppSurface { pub pid: u32, pub va: u64, pub width: u32, pub height: u32 }

/// Entrada descoberta em `/apps`. Metadados opcionais ficam em `<arquivo>.manifest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub path: String,
    pub name: String,
    pub icon: String,
    pub version: String,
    pub state: AppState,
}

impl AppManager {
    pub const fn new() -> Self { Self { running: Vec::new(), running_files: Vec::new(), running_titles: Vec::new(), running_surfaces: Vec::new() } }
    pub fn running(&self) -> &[AppProcess] { &self.running }

    /// Inicia um programa registrado no catalogo do kernel. O kernel aplica a
    /// politica CAP_SPAWN e impede qualquer elevacao de capabilities.
    pub fn launch(&mut self, program: u32, capabilities: u32, send_mask: u32) -> Result<AppProcess, LaunchError> {
        if sys::caps() & (1 << 4) == 0 { return Err(LaunchError::MissingSpawnCapability); }
        let (endpoint, pid) = sys::spawn(program, capabilities, send_mask).map_err(LaunchError::Kernel)?;
        // C3.185.1: "eu sou o seu pai": o app aprende o endpoint de verdade da interface
        if endpoint != 0 { let _ = crate::rodovia::mandar(endpoint, crate::app_protocol::KIND_PARENT, &[crate::app_protocol::VERSION]); }
        let process = AppProcess { program, from_file: false, pid, endpoint, capabilities };
        self.running.push(process);
        Ok(process)
    }


    /// Abre um pacote `.fer` no VFS, le seus bytes no espaco do pai e pede ao kernel
    /// para criar um processo com CR3 proprio. A imagem nunca e executada no processo-pai.
    pub fn launch_file(&mut self, path: &str, capabilities: u32, send_mask: u32) -> Result<AppProcess, LaunchError> {
        let have = sys::caps();
        if have & (1 << 4) == 0 { return Err(LaunchError::MissingSpawnCapability); }
        if have & 1 == 0 { return Err(LaunchError::Kernel(-13)); }
        if !path.starts_with('/') || !path.ends_with(".fer") { return Err(LaunchError::Kernel(-22)); }
        const MAX_FER_BYTES: usize = 96 * 1024 * 1024 + 4096;
        let fd = sys::open(path, O_READ);
        if fd < 0 { return Err(LaunchError::Kernel(fd)); }
        let loaded = (|| -> Result<Vec<u8>, i64> {
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = sys::read(fd as u64, &mut chunk);
                if n < 0 { return Err(n); }
                if n == 0 { break; }
                let n = n as usize;
                if n > chunk.len() || bytes.len().saturating_add(n) > MAX_FER_BYTES { return Err(-27); }
                bytes.try_reserve(n).map_err(|_| -12i64)?;
                bytes.extend_from_slice(&chunk[..n]);
            }
            if bytes.len() < 32 || bytes.get(..8) != Some(&b"FERAPP1\0"[..]) { return Err(-22); }
            Ok(bytes)
        })();
        let _ = sys::close(fd as u64);
        let bytes = loaded.map_err(LaunchError::Kernel)?;
        let (endpoint, pid) = sys::spawn_image(&bytes, capabilities, send_mask).map_err(LaunchError::Kernel)?;
        if endpoint != 0 { let _ = crate::rodovia::mandar(endpoint, crate::app_protocol::KIND_PARENT, &[crate::app_protocol::VERSION]); }
        let process = AppProcess { program: 0, from_file: true, pid, endpoint, capabilities };
        self.running.push(process);
        self.running_files.push((pid, String::from(path)));
        Ok(process)
    }

    /// Varre `/apps` via SYS_READDIR e retorna somente arquivos `.fer`.
    /// Cada pacote pode ter um sidecar `arquivo.fer.manifest` com `name=`,
    /// `icon=` e `version=`. Sem sidecar, usa o nome do arquivo, icone generico
    /// e versao `—`; nunca tenta inferir versao a partir do formato binario.
    pub fn discover(&self) -> Result<Vec<AppInfo>, LaunchError> {
        if sys::caps() & 1 == 0 { return Err(LaunchError::Kernel(-13)); }
        let mut apps = Vec::new();
        let mut offset = 0u64;
        loop {
            let mut entries = [[0u8; 64]; 32];
            let count = sys::readdir("/apps", &mut entries, offset);
            if count < 0 { return Err(LaunchError::Kernel(count)); }
            if count == 0 { break; }
            for entry in entries.iter().take(count as usize) {
                if entry[4] == 2 { continue; }
                let len = (entry[5] as usize).min(56);
                let Ok(file_name) = core::str::from_utf8(&entry[8..8 + len]) else { continue; };
                if !file_name.ends_with(".fer") { continue; }
                let mut path = String::from("/apps/");
                path.push_str(file_name);
                let (name, icon, version) = read_manifest(&path);
                let fallback = display_name(file_name);
                let is_running = self.running_files.iter().any(|(_, p)| p == &path);
                apps.try_reserve(1).map_err(|_| LaunchError::Kernel(-12))?;
                apps.push(AppInfo {
                    path,
                    name: name.unwrap_or(fallback),
                    icon: icon.unwrap_or_else(|| String::from("📦")),
                    version: version.unwrap_or_else(|| String::from("—")),
                    state: if is_running { AppState::Running } else { AppState::Installed },
                });
            }
            offset = offset.saturating_add(count as u64);
            if count < entries.len() as i64 { break; }
        }
        Ok(apps)
    }

    /// Resolve o processo a partir do endpoint IPC carimbado pelo kernel.
    pub fn process_for_endpoint(&self, endpoint: u32) -> Option<AppProcess> {
        self.running.iter().copied().find(|p| p.endpoint == endpoint)
    }

    /// Atualiza o titulo de um filho ja autenticado pelo endpoint IPC.
    pub fn set_title(&mut self, pid: u32, title: &str) -> Result<(), LaunchError> {
        if !self.running.iter().any(|p| p.pid == pid) { return Err(LaunchError::Kernel(-3)); }
        if title.is_empty() || title.len() > crate::app_protocol::MAX_TITLE_BYTES
            || title.chars().any(|c| c.is_control()) { return Err(LaunchError::Kernel(-22)); }
        if let Some((_, current)) = self.running_titles.iter_mut().find(|(p, _)| *p == pid) {
            current.clear(); current.push_str(title);
        } else {
            self.running_titles.try_reserve(1).map_err(|_| LaunchError::Kernel(-12))?;
            self.running_titles.push((pid, String::from(title)));
        }
        Ok(())
    }

    pub fn set_surface(&mut self, pid: u32, va: u64, width: u32, height: u32) -> Result<(), LaunchError> {
        if !self.running.iter().any(|p| p.pid == pid) || va == 0 || width == 0 || height == 0
            || width > crate::app_protocol::MAX_SURFACE_SIDE || height > crate::app_protocol::MAX_SURFACE_SIDE || width as u64 * height as u64 * 4 > crate::app_protocol::MAX_SURFACE_BYTES { return Err(LaunchError::Kernel(-22)); }
        if let Some(s) = self.running_surfaces.iter_mut().find(|s| s.pid == pid) { *s = AppSurface { pid, va, width, height }; }
        else { self.running_surfaces.try_reserve(1).map_err(|_| LaunchError::Kernel(-12))?; self.running_surfaces.push(AppSurface { pid, va, width, height }); }
        Ok(())
    }
    pub fn surface_for_pid(&self, pid: u32) -> Option<AppSurface> { self.running_surfaces.iter().copied().find(|s| s.pid == pid) }
    pub fn active_surface(&self) -> Option<AppSurface> { self.running_surfaces.last().copied() }
    pub fn activate_surface(&mut self, pid: u32) -> bool {
        let Some(i) = self.running_surfaces.iter().position(|s| s.pid == pid) else { return false; };
        if i + 1 != self.running_surfaces.len() { let s = self.running_surfaces.remove(i); self.running_surfaces.push(s); }
        true
    }
    pub fn title_for_pid(&self, pid: u32) -> Option<&str> { self.running_titles.iter().find(|(p, _)| *p == pid).map(|(_, t)| t.as_str()) }

    /// Titulo atual do pacote, se algum processo publicou um via FerApp.
    pub fn title_for_path(&self, path: &str) -> Option<String> {
        let pid = self.running_files.iter().rev().find(|(_, p)| p == path).map(|(pid, _)| *pid)?;
        self.running_titles.iter().find(|(p, _)| *p == pid).map(|(_, title)| title.clone())
    }

    /// Inicia uma entrada previamente descoberta pelo catalogo.
    pub fn launch_discovered(&mut self, app: &AppInfo, capabilities: u32, send_mask: u32) -> Result<AppProcess, LaunchError> {
        self.launch_file(&app.path, capabilities, send_mask)
    }

    /// Envia uma mensagem IPC ao aplicativo iniciado por este gerenciador.
    /// O kernel carimba o remetente e confere a mascara de destinos do processo.
    /// C27: o que a interface manda ao app (toque, tecla, tamanho, "visível", "terminou o pedido") é EVENTO: vai pela
    /// VOLTA do app. A ida dele fica livre para o que o app pede (e as respostas que ele espera dos serviços).
    pub fn send_to(&self, pid: u32, kind: u16, payload: &[u8]) -> Result<(), LaunchError> {
        let process = self.running.iter().find(|p| p.pid == pid).ok_or(LaunchError::Kernel(-3))?;
        if process.endpoint == 0 { return Err(LaunchError::Kernel(-13)); }
        let result = crate::rodovia::avisar(process.endpoint, kind, payload);
        if result == 0 { Ok(()) } else { Err(LaunchError::Kernel(result)) }
    }

    /// Encerra um processo descendente pelo PID e remove seu handle local somente
    /// depois que o kernel aceitou o pedido de encerramento.
    pub fn terminate(&mut self, pid: u32, exit_code: u8) -> Result<(), LaunchError> {
        sys::terminate(pid, exit_code).map_err(LaunchError::Kernel)?;
        self.forget(pid);
        Ok(())
    }

    /// Remove somente o registro local depois que o chamador confirmou que o filho
    /// terminou. Nao envia sinal nem mata processos no kernel.
    pub fn forget(&mut self, pid: u32) -> bool {
        if let Some(i) = self.running.iter().position(|p| p.pid == pid) {
            self.running.remove(i);
            self.running_files.retain(|(running_pid, _)| *running_pid != pid);
            self.running_titles.retain(|(running_pid, _)| *running_pid != pid);
            self.running_surfaces.retain(|s| s.pid != pid);
            true
        } else { false }
    }
}

fn display_name(file_name: &str) -> String {
    let stem = file_name.strip_suffix(".fer").unwrap_or(file_name);
    let mut out = String::new();
    for (i, ch) in stem.chars().enumerate() {
        if i > 0 && (ch == '-' || ch == '_') { out.push(' '); }
        else { out.push(ch); }
    }
    out
}

fn read_manifest(package_path: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut path = String::from(package_path);
    path.push_str(".manifest");
    let fd = sys::open(&path, O_READ);
    if fd < 0 { return (None, None, None); }
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        let n = sys::read(fd as u64, &mut chunk);
        if n <= 0 { break; }
        let n = n as usize;
        if bytes.len().saturating_add(n) > 4096 { break; }
        if bytes.try_reserve(n).is_err() { break; }
        bytes.extend_from_slice(&chunk[..n]);
    }
    let _ = sys::close(fd as u64);
    let Ok(text) = core::str::from_utf8(&bytes) else { return (None, None, None); };
    let mut name = None; let mut icon = None; let mut version = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue; };
        let value = value.trim();
        if value.is_empty() || value.len() > 96 { continue; }
        match key.trim() {
            "name" => name = Some(String::from(value)),
            "icon" => icon = Some(String::from(value)),
            "version" => version = Some(String::from(value)),
            _ => {}
        }
    }
    (name, icon, version)
}

impl Default for AppManager { fn default() -> Self { Self::new() } }
