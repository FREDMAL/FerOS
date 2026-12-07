//! C17: o lado Ring 3 do Instalador: discos ATA (syscalls `blk_*`), pendrives (xHCI), controladores NVMe vistos no
//! PCI (sem driver: instalação de teste), a mídia (módulos que o GRUB carregou) e a informação de boot.
use alloc::{string::String, vec::Vec};
use fer_core::shell::fer_install::{self, disks::{DiskKind, Probe}, install::Media, manifest::FileEntry, Block};
use fer_core::shell::{BgProgress, BootInfo, InstallerHost, ScanTask};
use fer_core::shell::fer_install::install::{InstallError, Installer, Progress};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// C21: a instalação em segundo plano. A thread de trabalho grava o disco e publica o passo e a fração; quando termina,
/// deixa o resultado e o `Installer` em `BG_OUT` e liga `BG_DONE` (Release): o laço da interface lê (Acquire) e nunca
/// espera o disco. Um `Installer` por vez.
struct Slot<T>(UnsafeCell<Option<T>>);
// SEGURANCA: cada `Slot` tem um dono por vez: `BG_IN` a interface até a thread o pegar; `BG_OUT` a thread até ligar
// `BG_DONE`, depois a interface.
unsafe impl<T> Sync for Slot<T> {}
static BG_IN: Slot<Installer> = Slot(UnsafeCell::new(None));
static BG_OUT: Slot<(Result<(), InstallError>, Installer)> = Slot(UnsafeCell::new(None));
static BG_RUNNING: AtomicBool = AtomicBool::new(false);
static BG_DONE: AtomicBool = AtomicBool::new(false);
static BG_STEP: AtomicUsize = AtomicUsize::new(0);
static BG_FRAC: AtomicU32 = AtomicU32::new(0);
/// C21: a varredura dos discos (mesmo esquema: a tarefa vai e volta por `SCAN_SLOT`, `SCAN_DONE` marca a volta).
static SCAN_SLOT: Slot<ScanTask> = Slot(UnsafeCell::new(None));
static SCAN_RUNNING: AtomicBool = AtomicBool::new(false);
static SCAN_DONE: AtomicBool = AtomicBool::new(false);

/// Abre um disco do driver do kernel (sda, sdb, NVMe, eMMC/SD) para a varredura.
fn open_kernel_disk(id: u32, f: &mut dyn FnMut(&mut dyn Block)) -> bool {
    if id >= KDEVS { return false; }
    let mut info = [0u8; 41];
    let n = sys::blk_info(id, &mut info);
    if n <= 0 { return false; }
    f(&mut KernelDisk::worker(id, n as u64));
    true
}
use fer_rt::sys;

/// Chave pública Ed25519 das versões do FerOS (gerada no host que faz o build: `tools/build/update-key.sh`).
pub fn public_key() -> [u8; 32] {
    let hex = option_env!("FER_UPDATE_PUBKEY").unwrap_or("");
    let mut k = [0u8; 32];
    if let Some(v) = fer_install::unhex(hex) { if v.len() == 32 { k.copy_from_slice(&v); } }
    k
}
pub const BUILD_ID: &str = match option_env!("FER_BUILD_ID") { Some(s) => s, None => "" };
pub const DEFAULT_SERVER: &str = match option_env!("FER_UPDATE_URL") { Some(s) => s, None => "" };
/// Builds públicos não procuram atualizações sozinhos e não herdam endpoints de desenvolvimento.
const PUBLIC_RELEASE: bool = option_env!("FER_PUBLIC_RELEASE").is_some();

/// Configuracao da atualizacao (`/data/atualizacao.cfg`, uma chave por linha):
/// `servidor=http://...` (pode repetir; vem antes dos do build), `automatico=0` (nao procura nem baixa sozinho),
/// `intervalo_min=360` (de quanto em quanto tempo procura).
pub struct Config { pub servers: String, pub auto: bool, pub every_min: u64 }

pub fn config() -> Config {
    let mut c = Config { servers: String::new(), auto: !PUBLIC_RELEASE, every_min: 360 };
    let text = read_small("/data/atualizacao.cfg").unwrap_or_default();
    for l in text.lines() {
        let l = l.trim();
        if let Some(v) = l.strip_prefix("servidor=") {
            let v = v.trim();
            // Na edição pública, somente HTTPS explicitamente configurado é aceito.
            if if PUBLIC_RELEASE { v.starts_with("https://") } else { v.starts_with("http://") || v.starts_with("https://") } {
                c.servers.push_str(v); c.servers.push(' ');
            }
        }
        else if let Some(v) = l.strip_prefix("automatico=") { if !PUBLIC_RELEASE { c.auto = v.trim() != "0"; } }
        else if let Some(v) = l.strip_prefix("intervalo_min=") { if let Ok(n) = v.trim().parse() { c.every_min = n; } }
    }
    // Endpoints embutidos só existem no build de desenvolvimento.
    if !PUBLIC_RELEASE && !DEFAULT_SERVER.is_empty() { c.servers.push_str(DEFAULT_SERVER); }
    c
}

fn read_small(path: &str) -> Option<String> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut b = [0u8; 2048];
    let n = sys::read(fd as u64, &mut b);
    sys::close(fd as u64);
    (n > 0).then(|| String::from_utf8_lossy(&b[..n as usize]).into_owned())
}

/// Disco inteiro do driver do kernel (0 ATA mestre, 1 ATA escravo, 2 NVMe, 3 eMMC/SD) pelas syscalls `blk_*`.
/// `chunk`: setores por pedido ao kernel. Na thread de trabalho os pedidos são de 16 KiB (a interface, na frente dela
/// pela prioridade, nunca fica atrás de um pedido longo).
struct KernelDisk { dev: u32, sectors: u64, chunk: u64 }
impl KernelDisk {
    fn ui(dev: u32, sectors: u64) -> KernelDisk { KernelDisk { dev, sectors, chunk: 128 } }
    fn worker(dev: u32, sectors: u64) -> KernelDisk { KernelDisk { dev, sectors, chunk: 32 } }
}
impl Block for KernelDisk {
    fn block_size(&self) -> u32 { 512 }
    fn blocks(&self) -> u64 { self.sectors }
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
        let start = out.len();
        out.resize(start + count as usize * 512, 0);
        let mut done = 0u64;
        while done < count as u64 {
            let n = (count as u64 - done).min(self.chunk);
            let a = start + done as usize * 512;
            let r = sys::blk_read(self.dev, lba + done, &mut out[a..a + n as usize * 512]);
            if r < 0 { out.truncate(start); return Err(alloc::format!("leitura do disco falhou (erro {})", -r)); }
            done += n;
        }
        Ok(())
    }
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String> {
        let chunk = self.chunk as usize;
        for (i, c) in data.chunks(chunk * 512).enumerate() {
            let r = sys::blk_write(self.dev, lba + (i * chunk) as u64, c);
            if r == -16 { return Err("o disco está em uso pelo sistema que está rodando".into()); }
            if r < 0 { return Err(alloc::format!("gravação no disco falhou (erro {})", -r)); }
        }
        Ok(())
    }
}

/// A mídia de instalação: os módulos do GRUB (`kernel` = o kernel cru, `efiboot` = o GRUB UEFI, `manifest`).
#[derive(Clone)]
pub struct ModMedia { names: Vec<(String, u32, u64)> }
impl ModMedia {
    pub fn new() -> ModMedia {
        let mut names = Vec::new();
        for i in 0..64u32 {
            let mut buf = [0u8; 64];
            let size = sys::module_info(i, &mut buf);
            if size < 0 { break; }
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            names.push((String::from_utf8_lossy(&buf[..n]).into_owned(), i, size as u64));
        }
        ModMedia { names }
    }
    fn find(&self, name: &str) -> Option<(u32, u64)> { self.names.iter().find(|(n, _, _)| n == name).map(|(_, i, s)| (*i, *s)) }
    pub fn manifest(&self) -> Option<String> {
        let (i, size) = self.find("manifest")?;
        let mut v = alloc::vec![0u8; size as usize];
        if sys::module_read(i, 0, &mut v) != size as i64 { return None; }
        String::from_utf8(v).ok()
    }
}
impl Media for ModMedia {
    fn read(&mut self, file: &FileEntry, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        let name = if file.module.is_empty() { "efiboot" } else { file.module.as_str() };
        let (i, size) = self.find(name).ok_or_else(|| alloc::format!("a mídia não trouxe o módulo '{name}'"))?;
        if size != file.size { return Err(alloc::format!("módulo '{name}' com {size} bytes (o manifesto diz {})", file.size)); }
        let mut done = 0usize;
        while done < buf.len() {
            let r = sys::module_read(i, offset + done as u64, &mut buf[done..]);
            if r <= 0 { break; }
            done += r as usize;
        }
        Ok(done)
    }
}

pub struct Host<'a> { pub usb: &'a mut crate::usb::Usb, pub media: &'a mut ModMedia }

const USB_BASE: u32 = 200;
const NVME_BASE: u32 = 100;
/// C19: discos do driver do kernel: 0 ATA mestre, 1 ATA escravo, 2 NVMe, 3 eMMC/SD.
const KDEVS: u32 = 4;

impl InstallerHost for Host<'_> {
    fn boot(&mut self) -> BootInfo {
        let mut b = [0u8; 512];
        let n = sys::boot_info(&mut b).max(0) as usize;
        let info = BootInfo::parse(core::str::from_utf8(&b[..n.min(b.len())]).unwrap_or(""));
        fer_rt::println!("[instalador] boot: live={} slot={:?} teste={} raiz={}{}", info.live, info.slot, info.trial, info.root,
            if info.live { " (abas Instalar e Atualizar)" } else { " (modo instalado: so Atualizar)" });
        info
    }
    fn probes(&mut self) -> Vec<Probe> {
        let mut v = Vec::new();
        let mut kernel_nvme = false;
        for dev in 0..KDEVS {
            let mut info = [0u8; 41];
            let n = sys::blk_info(dev, &mut info);
            if n <= 0 { continue; }
            let model: String = String::from_utf8_lossy(&info[..40]).trim().into();
            // C19: o driver diz "SD ..." para um cartao e "eMMC ..." para o eMMC soldado
            let (name, kind, removable) = match dev {
                0 => ("sda".into(), DiskKind::Ata, false),
                1 => ("sdb".into(), DiskKind::Ata, false),
                2 => { kernel_nvme = true; ("nvme0n1".into(), DiskKind::Nvme, false) }
                _ => if model.starts_with("SD ") { ("mmcblk0".into(), DiskKind::Sd, true) } else { ("mmcblk0".into(), DiskKind::Emmc, false) },
            };
            v.push(Probe { id: dev, name, model, sectors: n as u64, kind, removable, in_use: info[40] & 1 != 0, install_media: false, no_driver: false });
        }
        for (k, (slot, label, blocks, boot)) in self.usb.installer_drives().into_iter().enumerate() {
            v.push(Probe { id: USB_BASE + slot as u32, name: alloc::format!("usb{}", k + 1), model: label, sectors: blocks, kind: DiskKind::Usb,
                removable: true, in_use: false, install_media: boot, no_driver: false });
        }
        // NVMe (classe 01, subclasse 08) que o driver nao pegou (C19: ele usa so o primeiro controlador): so listado
        let mut nvme = 0;
        let mut skip = kernel_nvme as u32;
        for i in 0..256u32 {
            let r = sys::pci_enum(i);
            if r < 0 { break; }
            let (vendor, device, class) = (r as u64 & 0xFFFF, (r as u64 >> 16) & 0xFFFF, (r as u64 >> 32) & 0xFFFF);
            if class == 0x0108 {
                if skip > 0 { skip -= 1; continue; }
                v.push(Probe { id: NVME_BASE + nvme, name: alloc::format!("nvme{}", nvme + kernel_nvme as u32), model: alloc::format!("NVMe {vendor:04x}:{device:04x}"), sectors: 0,
                    kind: DiskKind::Nvme, removable: false, in_use: false, install_media: false, no_driver: true });
                nvme += 1;
            }
        }
        v
    }
    fn media_manifest(&mut self) -> Option<String> { self.media.manifest() }
    fn with_disk(&mut self, id: u32, f: &mut dyn FnMut(&mut dyn Block, &mut dyn Media)) -> bool {
        if id < KDEVS {
            let mut info = [0u8; 41];
            let n = sys::blk_info(id, &mut info);
            if n <= 0 { return false; }
            let mut d = KernelDisk::ui(id, n as u64);
            f(&mut d, self.media);
            true
        } else if id >= USB_BASE {
            let media = &mut *self.media;
            self.usb.with_block((id - USB_BASE) as u8, &mut |b| f(b, media))
        } else { false }
    }
    fn with_media(&mut self, f: &mut dyn FnMut(&mut dyn Media)) { f(self.media); }
    fn start_background(&mut self, id: u32, inst: Installer) -> Result<(), Installer> {
        if id >= KDEVS || BG_RUNNING.load(Ordering::Acquire) || SCAN_RUNNING.load(Ordering::Acquire) { return Err(inst); }
        let mut info = [0u8; 41];
        let n = sys::blk_info(id, &mut info);
        if n <= 0 { return Err(inst); }
        let media = self.media.clone();
        BG_STEP.store(inst.step(), Ordering::Relaxed);
        BG_FRAC.store(0, Ordering::Relaxed);
        BG_DONE.store(false, Ordering::Release);
        // SEGURANCA: nenhuma thread de instalação roda (BG_RUNNING falso): a interface é a única dona de BG_IN
        unsafe { *BG_IN.0.get() = Some(inst); }
        BG_RUNNING.store(true, Ordering::Release);
        let h = fer_rt::thread::spawn_with_stack(256 * 1024, move || {
            // trabalho de fundo: abaixo da interface (B_DISPLAY 15) e dos serviços; ela sempre passa na frente
            let _ = fer_rt::kernel_kit::set_thread_priority(0, fer_rt::kernel_kit::B_LOW_PRIORITY);
            // SEGURANCA: a interface colocou o Installer antes de criar a thread e não mexe mais até BG_DONE
            let Some(mut inst) = (unsafe { (*BG_IN.0.get()).take() }) else { return 1 };
            let mut d = KernelDisk::worker(id, n as u64);
            let mut m = media;
            let r = loop {
                match inst.work(&mut d, &mut m, 256 * 1024) {
                    Ok(Progress::Working) => {
                        BG_STEP.store(inst.step(), Ordering::Relaxed);
                        BG_FRAC.store((inst.fraction() * 10_000.0) as u32, Ordering::Relaxed);
                    }
                    Ok(Progress::Done) => { let _ = sys::blk_flush(id); break Ok(()); }
                    Err(e) => break Err(e),
                }
            };
            BG_STEP.store(inst.step(), Ordering::Relaxed);
            BG_FRAC.store((inst.fraction() * 10_000.0) as u32, Ordering::Relaxed);
            // SEGURANCA: BG_OUT é da thread até ligar BG_DONE
            unsafe { *BG_OUT.0.get() = Some((r, inst)); }
            BG_DONE.store(true, Ordering::Release);
            0
        });
        match h {
            Some(_detached) => { fer_rt::println!("[instalador] gravando o disco {} numa thread propria (a interface nao espera o disco)", id); Ok(()) }
            None => {
                BG_RUNNING.store(false, Ordering::Release);
                // a thread não nasceu: o Installer continua em BG_IN
                match unsafe { (*BG_IN.0.get()).take() } { Some(inst) => Err(inst), None => { fer_rt::println!("[instalador] thread sem o Installer"); Ok(()) } }
            }
        }
    }
    fn start_scan(&mut self, t: ScanTask) -> Result<(), ScanTask> {
        if SCAN_RUNNING.load(Ordering::Acquire) || BG_RUNNING.load(Ordering::Acquire) { return Err(t); }
        SCAN_DONE.store(false, Ordering::Release);
        // SEGURANCA: nenhuma varredura roda (SCAN_RUNNING falso): a interface é a única dona de SCAN_SLOT
        unsafe { *SCAN_SLOT.0.get() = Some(t); }
        SCAN_RUNNING.store(true, Ordering::Release);
        let h = fer_rt::thread::spawn_with_stack(256 * 1024, || {
            let _ = fer_rt::kernel_kit::set_thread_priority(0, fer_rt::kernel_kit::B_LOW_PRIORITY);
            // SEGURANCA: até SCAN_DONE, SCAN_SLOT é desta thread
            if let Some(t) = unsafe { (*SCAN_SLOT.0.get()).as_mut() } { t.run(&mut open_kernel_disk); }
            SCAN_DONE.store(true, Ordering::Release);
            0
        });
        if h.is_some() { return Ok(()); }
        SCAN_RUNNING.store(false, Ordering::Release);
        // SEGURANCA: a thread não nasceu: a tarefa continua na mão da interface
        match unsafe { (*SCAN_SLOT.0.get()).take() } { Some(t) => Err(t), None => Ok(()) }
    }
    fn poll_scan(&mut self) -> Option<ScanTask> {
        if !SCAN_RUNNING.load(Ordering::Acquire) || !SCAN_DONE.load(Ordering::Acquire) { return None; }
        SCAN_RUNNING.store(false, Ordering::Release);
        // SEGURANCA: SCAN_DONE ligado = a thread terminou e não mexe mais em SCAN_SLOT
        unsafe { (*SCAN_SLOT.0.get()).take() }
    }
    fn poll_background(&mut self) -> Option<BgProgress> {
        if !BG_RUNNING.load(Ordering::Acquire) { return None; }
        let step = BG_STEP.load(Ordering::Relaxed);
        let fraction = BG_FRAC.load(Ordering::Relaxed) as f32 / 10_000.0;
        let done = if BG_DONE.load(Ordering::Acquire) {
            BG_RUNNING.store(false, Ordering::Release);
            // SEGURANCA: BG_DONE ligado = a thread terminou de escrever BG_OUT e não mexe mais nele
            unsafe { (*BG_OUT.0.get()).take() }
        } else { None };
        Some(BgProgress { step, fraction, done })
    }
    fn clock(&self) -> fn() -> u64 { sys::time_ms }
    fn flush(&mut self, id: u32) { if id < KDEVS { let _ = sys::blk_flush(id); } }
}
