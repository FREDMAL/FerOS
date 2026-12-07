//! Estado global do kernel em execução (C15: dividido por responsabilidade).
//!
//! `mod.rs` guarda o estado compartilhado (`Global`, `PerCpu`, tabelas, VFS, IPC, relógio e
//! tickless, framebuffer, entrada, console serial, montagem dos sistemas de arquivos). Os demais
//! arquivos: `platform` (ACPI, dispositivos das syscalls, SMP, MSI, vídeo Intel), `disk` (driver
//! de disco em Ring 3), `process` (processos, árvore, imagens, threads), `kobj_calls` (syscalls de
//! `kobj`), `group` (laço de execução do grupo e das CPUs), `power`, `syscall_entry` e `exceptions`.
//!
//! C3.129: SMP com trava global (`smp::BKL`): todo código daqui roda com ela; Ring 3 roda sem ela,
//! em paralelo nos processadores. O grupo de processos (`GROUP`) é compartilhado: cada processador
//! escolhe um processo pronto que ninguém está rodando, roda, volta e decide (`group_step`).
use crate::arch::x86_64::cpu::{self as arch, SyscallFrame, TrapFrame};
use crate::ipc::messages::Ipc;
use crate::mem::kernel_space::{self as mm, KernelFrames};
use crate::fs::nextfs::NextFs;
use crate::mem::paging::destroy_user_space;
use crate::proc::image;
use crate::io::input::{Event, Input};
use crate::boot::mbinfo::FbInfo;
use crate::proc::task::{build_address_space, build_image_space, build_image_space_from_user, ProcState, Process, RunResult, UserCtx, RAW_BLOCKED, RAW_DRV, RAW_FS, RAW_PREEMPT, RAW_SLEEP, RAW_THREAD_EXIT, RAW_TREE, RAW_DRV_IRQ_WAIT, USER_CODE, USER_STACK_TOP};
use crate::sched::engine::{should_preempt, watchdog_deadline, watchdog_left, ContextPick, Sched, SchedulerIrqState, TaskState, DEADLOCK_VECTOR, LIVELOCK_VECTOR, MAX_PROCS, MAX_SWITCHES, ORPHAN_VECTOR, IRQ_STATES, PREEMPT_ENABLED, MAX_PROCESSES};
use crate::proc::tree::{self, Node};
use crate::io::storage::{wire, BlockDevice, CachedDisk, StorageError, MAX_BATCH, SECTOR_SIZE};
use crate::syscall::{dispatch, is_fs_call, Console, Devices, FbDesc, SysCtx, SysResult, TreeReq, CAP_FB, CAP_FS, CAP_IO, CAP_IPC, CAP_DMA, CAP_APP_SURFACE};
use crate::mem::uaccess::{UserMem, UserSpace, USER_BASE, USER_END};
use crate::fs::vfs::ramfs::{RamFs, RootRamFs};
use crate::fs::vfs::{Vfs, VfsError};
use crate::platform::serial;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use crate::sched::smp::{BKL, MAX_CPUS};
use crate::platform::pci::PciCfg;
#[cfg(target_os = "none")]
use crate::ring0::mm::PAGE_SIZE;

// C15: o runtime dividido por responsabilidade; `pub use` mantém os caminhos `crate::runtime::*`.
mod platform;
mod disk;
mod process;
mod kobj_calls;
pub(crate) mod group;
mod power;
mod syscall_entry;
mod exceptions;
mod bootinfo;
pub use bootinfo::{record as record_boot, BOOT_LIVE, BOOT_SLOT, BOOT_TRIAL};

/// C18: as ultimas linhas `[LAT]` (a interface as grava em `/downloads/latencias.txt`; ver `SYS_LAT_READ`).
pub(crate) static LAT_RING: Global<crate::diag::lat::LatRing> = Global::new(crate::diag::lat::LatRing::new());
/// C18: registra uma latencia: sempre no anel; no serial, ate 600 linhas por boot. Chamar com a trava global.
macro_rules! lat {
    ($($t:tt)*) => {{
        unsafe { crate::runtime::LAT_RING.get() }.push(format_args!("{:>9.1} s  {}", crate::runtime::now_ms() as f32 / 1000.0, format_args!($($t)*)));
        if crate::runtime::group::LAT_LINES.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 600 { kprintln!($($t)*); }
    }};
}
pub(crate) use lat;
pub use platform::*;
pub use disk::*;
pub use process::*;
use kobj_calls::*;
pub use kobj_calls::set_affinity_enabled;
pub use group::*;
pub use power::*;
pub use syscall_entry::*;
pub use exceptions::*;

/// Contêiner para estado global mutavel. SEGURANCA (C3.129): so e tocado com a trava global (`smp::BKL`) na mao e
/// com interrupcoes mascaradas; quem chama `get` nao pode manter a referencia viva atraves de `enter_ctx` (la a trava
/// e solta e outro processador pode pega-la).
pub struct Global<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Global<T> {}
impl<T> Global<T> {
    pub const fn new(v: T) -> Self { Self(UnsafeCell::new(v)) }
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get(&self) -> &mut T { unsafe { &mut *self.0.get() }}
}

/// C3.129: um valor por processador (o `get` devolve o do processador que chama).
pub struct PerCpu<T>(UnsafeCell<[T; MAX_CPUS]>);
unsafe impl<T> Sync for PerCpu<T> {}
impl<T> PerCpu<T> {
    pub const fn new(v: [T; MAX_CPUS]) -> Self { Self(UnsafeCell::new(v)) }
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn get(&self) -> &mut T { unsafe { &mut (*self.0.get())[arch::cpu()] }}
}

/// C3.129: estado de IRQ (quantum, slot publicado) do processador que chama.
pub struct CurIrq;
impl core::ops::Deref for CurIrq {
    type Target = SchedulerIrqState;
    fn deref(&self) -> &SchedulerIrqState { &IRQ_STATES[arch::cpu()] }
}
static IRQ_STATE: CurIrq = CurIrq;

static CACHE: Global<crate::io::storage::CacheStore> = Global::new(crate::io::storage::CacheStore::new());
static NEXTFS: Global<Option<NextFs<CachedDisk<RemoteDisk>>>> = Global::new(None);
static RAMFS_ROOT: Global<RootRamFs> = Global::new(RootRamFs::new());
/// C20: raiz do modo live (sem disco): NextFS v3 num disco esparso em memória do tamanho de metade da RAM livre no
/// boot (antes: o `PoolFs` de 32 MiB, que agora fica só para o `/cache`).
static RAM_ROOT: Global<Option<crate::fs::nextfs3::NextFs3<crate::io::ramdisk::RamDisk<crate::mem::kernel_space::KernelFrames>>>> = Global::new(None);
static RAMFS_TMP: Global<RamFs> = Global::new(RamFs::new());
static VFS: Global<Vfs<'static>> = Global::new(Vfs::new());
/// Tabela de processos do grupo em execucao e indice do processo na CPU.
static PROCS: Global<[Option<Process>; MAX_PROCS]> = Global::new([const { None }; MAX_PROCS]);
static CUR: PerCpu<usize> = PerCpu::new([0; MAX_CPUS]);
/// Valor de `CUR` enquanto roda o driver de disco (que NAO fica em `PROCS`: vive entre grupos).
const DRV_SLOT: usize = MAX_PROCS;
/// Syscall de arquivo adiada: (numero, argumentos). Executada no laco do escalonador (ver `run_group`).
static PENDING_FS: PerCpu<(u64, [u64; 6])> = PerCpu::new([(0, [0; 6]); MAX_CPUS]);
static IPC: Ipc = Ipc::new();
static NEXT_PID: Global<u32> = Global::new(1);
/// Pedido de spawn/revogacao feito pelo syscall em curso (lido pelo laco do escalonador).
static PENDING_TREE: PerCpu<Option<TreeReq>> = PerCpu::new([const { None }; MAX_CPUS]);
/// Relogio do PIT (so o BSP conta) e prazo (watchdog) do processo em execucao em cada processador.
static TICKS: AtomicU64 = AtomicU64::new(0);
static DEADLINE: PerCpu<u64> = PerCpu::new([u64::MAX; MAX_CPUS]);
/// Ticks do relogio (1 tick = 1 ms). C3.130: PIT a 1000 Hz. C3.133: com o relogio sob demanda, vem do TSC (sem tique).
#[inline]
pub fn ticks() -> u64 { if crate::arch::x86_64::smp_hw::tickless() { crate::arch::x86_64::smp_hw::now_ms_tsc() } else { TICKS.load(Ordering::Relaxed) } }
/// C3.133: fim do quantum do processo que roda em cada processador (ms; `u64::MAX` = nenhum).
static QUANTUM_END: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
/// Quantum em ms (o mesmo do PIT: `DEFAULT_QUANTUM_TICKS` ticks de 1 ms).
const QUANTUM_MS: u64 = crate::sched::engine::DEFAULT_QUANTUM_TICKS as u64;

/// C3.133: programa o disparo unico deste processador para o proximo evento que importa: fim do quantum, prazo do
/// watchdog, primeiro dorminhoco do grupo, e no BSP uma conferencia (10 ms com grupo: drena o 8042; 100 ms sem). Teto
/// de 1 s. So atomicos e estado deste processador: chamavel da IRQ.
fn arm_timer() {
    if !crate::arch::x86_64::smp_hw::tickless() { return; }
    let me = arch::cpu();
    let now = ticks();
    let mut at = now.saturating_add(1000);
    if GROUP_ACTIVE.load(Ordering::Relaxed) {
        at = at.min(NEXT_WAKE_MS.load(Ordering::Acquire)).min(NEXT_WAKE_IA_MS.load(Ordering::Acquire));
    }
    at = at.min(QUANTUM_END[me].load(Ordering::Relaxed));
    let d = unsafe { *DEADLINE.get() };
    if d != u64::MAX { at = at.min(d); }
    if me == 0 { at = at.min(now + if GROUP_ACTIVE.load(Ordering::Relaxed) { 10 } else { 100 }); }
    crate::arch::x86_64::smp_hw::arm_at_ms(at);
}

/// C3.133: liga o relogio sob demanda (`fer.tickless=0` desliga; `fer.tickless=1` forca sem TSC invariante, no QEMU).
pub unsafe fn init_tickless(info: Option<&'static [u8]>) { unsafe {
    let has = |w: &str| info.is_some_and(|m| crate::boot::mbinfo::cmdline_has(m, w));
    let (dl, inv) = crate::arch::x86_64::smp_hw::tsc_deadline_caps();
    if has("fer.tickless=0") { kprintln!("[TEMPO] relogio sob demanda desligado (fer.tickless=0): PIT a {} Hz", TIMER_HZ); return; }
    match crate::arch::x86_64::smp_hw::enable_tickless(TICKS.load(Ordering::Relaxed), has("fer.tickless=1")) {
        Ok(()) => { arm_timer(); kprintln!("[TEMPO] relogio sob demanda: TSC ({} kHz) + disparo unico por processador ({}); PIT desligado", crate::arch::x86_64::smp_hw::tsc_per_ms(), crate::arch::x86_64::smp_hw::tick_mode_name()); }
        Err(e) => kprintln!("[TEMPO] relogio sob demanda indisponivel ({}; TSC-deadline={} TSC invariante={}): PIT a {} Hz", e, dl, inv, TIMER_HZ),
    }
}}
/// C3.129: pedido de morte para um processo que esta rodando em OUTRO processador (o pai morreu, livelock): o vetor
/// sintetico. O processador dono o mata no proximo tick ou na proxima syscall.
static KILL_REQ: [AtomicU8; MAX_PROCS] = [const { AtomicU8::new(0) }; MAX_PROCS];
/// C3.130: interrupcao de dispositivo (MSI). Um dono por vez: (bdf, pid). O tratador so mexe nos atomicos.
static IRQ_BIND: Global<Option<(u16, u32)>> = Global::new(None);
static IRQ_PENDING: AtomicBool = AtomicBool::new(false);
static IRQ_WAKE: AtomicBool = AtomicBool::new(false);
static IRQ_WAITER: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(usize::MAX);
static IRQ_COUNT: AtomicU64 = AtomicU64::new(0);
/// C3.129: entradas em Ring 3 por processador (diagnostico do paralelismo).
static RUNS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
/// C3.130: 1000 Hz (era 100). Com 10 ms por tick, `sleep_ms(1)` dormia 10..20 ms e o relogio do video andava em degraus
/// de 10 ms: o Monitor do Surface mostrou "Espera" de 16 ms por volta da GUI com video 1080p.
pub const TIMER_HZ: u32 = 1000;
// C16: o relogio do hardware e o do modelo C7 usado pelo escalonador sao o mesmo.
const _: () = assert!(TIMER_HZ as u64 == crate::sched::engine::ENGINE_CLOCK_HZ);
/// Tempo maximo de CPU de um processo antes do kernel mata-lo (1 s).
pub const WATCHDOG_TICKS: u64 = TIMER_HZ as u64;
pub const WATCHDOG_VECTOR: u8 = 32;

/// Framebuffer entregue pelo bootloader e fila de entrada (teclado/mouse).
static FB: Global<Option<FbInfo>> = Global::new(None);
static INPUT: Global<Input> = Global::new(Input::new());
/// Tempo maximo de CPU de um programa grafico por execucao (30 s): o primeiro quadro e caro.
pub const GUI_WATCHDOG_TICKS: u64 = TIMER_HZ as u64 * 30;

pub fn set_framebuffer(fb: Option<FbInfo>) { unsafe { *FB.get() = fb; } }
pub fn framebuffer() -> Option<FbInfo> { unsafe { *FB.get() } }


/// Habilita e esvazia o 8042; devolve se o mouse respondeu.
pub fn init_input() -> bool { unsafe { crate::io::input::hw::init() } }

/// Le o 8042 e deixa os eventos decodificados na fila.
/// C3.135: a fila de entrada tem trava propria: `input_poll` (a cada quadro da GUI) roda sem a trava global.
static INPUT_LOCK: crate::sched::smp::Spin = crate::sched::smp::Spin::new();
fn pump_input() { let _g = INPUT_LOCK.lock(); unsafe { crate::io::input::hw::poll(INPUT.get()); } }

/// Milissegundos desde o boot (resolucao de um tick do PIT).
pub fn now_ms() -> u64 { ticks() * 1000 / TIMER_HZ as u64 }
/// C3.174: microssegundos desde o boot (`system_time` do Kernel Kit), na MESMA origem de `now_ms`: com o relogio sob
/// demanda vem direto do TSC; com o PIT, e `now_ms * 1000` (resolucao de 1 ms).
pub fn now_us() -> u64 { if crate::arch::x86_64::smp_hw::tickless() { crate::arch::x86_64::smp_hw::now_us_tsc() } else { now_ms() * 1000 } }

pub fn vfs() -> &'static mut Vfs<'static> { unsafe { VFS.get() } }

/// A estrutura de informacao Multiboot2 como fatia, se o ponteiro for plausivel: alinhado
/// em 8, dentro da identidade provisoria de 1 GiB e com `total_size` sensato.
pub fn multiboot_info_slice(ptr: u32) -> Option<&'static [u8]> {
    let p = ptr as u64;
    if p == 0 || p % 8 != 0 || p + 8 > (1 << 30) { return None; }
    let total = unsafe { core::ptr::read_volatile(p as *const u32) } as u64;
    if total < 16 || total > crate::boot::mbinfo::MAX_INFO_SIZE as u64 || p + total > (1 << 30) { return None; }
    Some(unsafe { core::slice::from_raw_parts(p as *const u8, total as usize) })
}
pub fn ipc() -> &'static Ipc { &IPC }

/// Saida de console de um processo (SYS_WRITE em 1/2). C3.129: com mais de um processador, dois processos escrevem ao
/// mesmo tempo; cada um junta a linha no seu buffer e ela sai inteira na serial (sem misturar pedacos de linhas).
pub struct SerialConsole { slot: usize }
const CON_LINE: usize = 512;
static CON_LINES: Global<[([u8; CON_LINE], usize); MAX_PROCS + 1]> = Global::new([([0; CON_LINE], 0); MAX_PROCS + 1]);
impl Console for SerialConsole {
    fn write(&mut self, bytes: &[u8]) {
        if crate::arch::x86_64::smp_hw::ONLINE.load(Ordering::Relaxed) < 2 || self.slot > MAX_PROCS { serial::write_bytes(bytes); return; }
        let (buf, n) = unsafe { &mut CON_LINES.get()[self.slot] };
        for &b in bytes {
            buf[*n] = b;
            *n += 1;
            if b == b'\n' || *n == CON_LINE { serial::write_bytes(&buf[..*n]); *n = 0; }
        }
    }
}
/// Solta o que sobrou sem fim de linha (processo terminando).
fn console_flush(slot: usize) {
    let (buf, n) = unsafe { &mut CON_LINES.get()[slot] };
    if *n > 0 { serial::write_bytes(&buf[..*n]); serial::write_bytes(b"\n"); *n = 0; }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RootKind { NextFsDisk, RamFallback }

/// Detecta o disco, monta/formata o NextFS e monta o VFS: `/` e `/tmp` (RamFs).
// C14: fora de linha — com LTO o quadro desta fase (dezenas de KiB) seria
// absorvido por `init::kernel_main`, que nunca retorna, e ficaria preso na pilha de boot.
#[inline(never)]
pub fn init_filesystems() -> RootKind {
    let mut kind = RootKind::RamFallback;
    // Modo live: a raiz e SEMPRE volátil e os discos ficam exclusivamente para o Instalador.
    // Importante: sair ANTES de procurar GPT ou anexar o ATA. A sondagem antiga lia o LBA 1 mesmo
    // em live e, sem uma particao FerOS, ainda podia tentar montar/formatar o disco inteiro de teste.
    // Alem de desnecessario, isso podia prender o boot na espera da IRQ14 e oferecia risco de escrita.
    if BOOT_LIVE.load(Ordering::Relaxed) {
        let (d, n) = disks_seen();
        kprintln!("[NEXTFS] modo live: ignorando leitura GPT/ATA; raiz na memoria; discos reservados ao Instalador ({}).",
            core::str::from_utf8(&d[..n]).unwrap_or("nenhum"));
        set_root_note(format_args!("modo live: raiz na memoria; discos reservados ao Instalador ({})",
            core::str::from_utf8(&d[..n]).unwrap_or("nenhum")));
        return finish_mounts(kind);
    }
    // Em boot instalado/desenvolvimento, procurar a particao de dados FerOS no GPT.
    if let Some((dev, start, len)) = find_feros_partition() {
        match RemoteDisk::attach_part(dev, start, len).and_then(|d| NextFs::mount(CachedDisk::new(d, unsafe { CACHE.get() }))) {
            Ok(fs) => unsafe {
                kprintln!("[NEXTFS] particao FerOS (GPT) montada: setores {}..{} do disco {} (NextFS v{}).", start, start + len, dev, fs.version());
                *NEXTFS.get() = Some(fs);
                let fsr = NEXTFS.get().as_mut().unwrap() as *mut NextFs<CachedDisk<RemoteDisk>>;
                vfs().mount("/", &mut *fsr).expect("mount /");
                *ROOT_RANGE.get() = Some((dev, start as u64, len as u64));
                *ROOT_DESC.get() = "nextfs-gpt";
                kind = RootKind::NextFsDisk;
            },
            Err(e) => {
                kprintln!("[NEXTFS] particao FerOS (GPT) nao montou ({:?}); raiz na memoria.", e);
                set_root_note(format_args!("a particao do FerOS no disco {} nao montou ({:?})", dev, e));
            }
        }
        return finish_mounts(kind);
    }
    {
        let (d, n) = disks_seen();
        set_root_note(format_args!("nenhum disco com a particao do FerOS (discos vistos: {})", core::str::from_utf8(&d[..n]).unwrap_or("?")));
    }
    match RemoteDisk::attach() {
        // C19: o disco inteiro como NextFS (e formatar se virgem) e so o modo de teste com o ATA mestre do QEMU; um
        // NVMe/eMMC sem FerOS instalado nunca e montado nem formatado aqui (o Instalador cuida dele).
        Err(_) => kprintln!("[DISK] Sem disco ATA de teste nem FerOS instalado; raiz sera RamFs (volatil)."),
        Ok(disk) => {
            kprintln!("[DISK] Disco via driver Ring 3; setores LBA28: {}", disk.sector_count_pub());
            let mounted = match NextFs::mount(CachedDisk::new(disk, unsafe { CACHE.get() })) {
                Ok(fs) => { kprintln!("[NEXTFS] Volume v{} montado.", fs.version()); Some(fs) }
                Err(StorageError::InvalidFilesystem) => {
                    // Politica de seguranca: so formata disco VIRGEM (setor 1 todo zero).
                    let blank = RemoteDisk::attach().and_then(|mut d| NextFs::is_blank(&mut d)).unwrap_or(false);
                    if blank {
                        kprintln!("[NEXTFS] Disco virgem; formatando disco de teste QEMU...");
                        match RemoteDisk::attach().and_then(|d| NextFs::format(CachedDisk::new(d, unsafe { CACHE.get() }))) {
                            Ok(fs) => { kprintln!("[NEXTFS] Formatacao concluida."); Some(fs) }
                            Err(e) => { kprintln!("[NEXTFS] ERRO ao formatar: {:?}", e); None }
                        }
                    } else {
                        kprintln!("[NEXTFS] Disco contem dados nao reconhecidos (talvez NextFS v1): NAO formatado.");
                        kprintln!("[NEXTFS] Use 'make reset-disk' para recriar o disco de teste.");
                        None
                    }
                }
                Err(e) => { kprintln!("[NEXTFS] ERRO ao montar volume ({:?}); nao foi formatado.", e); None }
            };
            if let Some(fs) = mounted {
                unsafe {
                    *NEXTFS.get() = Some(fs);
                    let fsr = NEXTFS.get().as_mut().unwrap() as *mut NextFs<CachedDisk<RemoteDisk>>;
                    vfs().mount("/", &mut *fsr).expect("mount /");
                }
                kind = RootKind::NextFsDisk;
                unsafe { *ROOT_RANGE.get() = Some((0, 0, disk_stats().sectors as u64)); *ROOT_DESC.get() = "nextfs-disco"; ROOT_NOTE.get().1 = 0; }
            }
        }
    }
    finish_mounts(kind)
}

/// C20: tamanho do arquivo grande do autoteste: 48 MiB na raiz em memória (o PoolFs antigo tinha 32 MiB), 6 MiB num
/// disco NextFS v3 (o v2 limitava o arquivo a 4 MiB); 0 = raiz v2 (sem teste).
pub(crate) fn big_file_test_bytes() -> usize {
    unsafe {
        if RAM_ROOT.get().is_some() { return 48 << 20; }
        match NEXTFS.get().as_ref() { Some(f) if f.version() >= 3 => 6 << 20, _ => 0 }
    }
}

/// C20: páginas que o disco em memória da raiz já guardou (arquivos gravados): não voltam ao sistema ao apagar, então
/// a contagem de vazamento de páginas do autoteste as desconta.
pub(crate) fn ram_root_pages() -> usize {
    unsafe { RAM_ROOT.get().as_ref().map_or(0, |f| f.device().pages as usize) }
}

/// C17: como a raiz foi montada, para o `SYS_BOOT_INFO`.
pub(super) static ROOT_DESC: Global<&'static str> = Global::new("ram");
/// C22.4: por que a raiz ficou na memória (vai na `SYS_BOOT_INFO` como `rootnote=`; vazio quando a raiz é o disco).
pub(super) static ROOT_NOTE: Global<([u8; 160], usize)> = Global::new(([0; 160], 0));
fn set_root_note(args: core::fmt::Arguments) {
    struct W<'a>(&'a mut ([u8; 160], usize));
    impl core::fmt::Write for W<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &c in s.as_bytes() { if self.0.1 < self.0.0.len() && c != b'\n' { self.0.0[self.0.1] = c; self.0.1 += 1; } }
            Ok(())
        }
    }
    let n = unsafe { ROOT_NOTE.get() };
    n.1 = 0;
    let _ = core::fmt::write(&mut W(n), args);
}
/// Os discos que o driver achou, para a nota (`"0 (ATA), 3 (eMMC/SD)"` ou `"nenhum"`).
fn disks_seen() -> ([u8; 64], usize) {
    let mut out = ([0u8; 64], 0usize);
    let mut put = |b: &[u8]| for &c in b { if out.1 < out.0.len() { out.0[out.1] = c; out.1 += 1; } };
    let mut any = false;
    for dev in 0..disk::BLK_MAX as u32 {
        if disk::blk_dev(dev).is_some() {
            let what: &[u8] = match dev { 0 | 1 => b"ATA", disk::DEV_NVME => b"NVMe", _ => b"eMMC/SD" };
            if any { put(b", "); }
            put(&[b'0' + dev as u8]); put(b" ("); put(what); put(b")");
            any = true;
        }
    }
    if !any { put(b"nenhum"); }
    out
}

fn finish_mounts(kind: RootKind) -> RootKind {
    let mut ram_root_mib = 0u64;
    if kind == RootKind::RamFallback {
        use crate::mem::kernel_space::KernelFrames;
        // metade das páginas livres agora (o resto fica para os aplicativos); a memória só é gasta quando se grava
        let pages = KernelFrames::free_count() as u64 / 2;
        let disk = crate::io::ramdisk::RamDisk::new(KernelFrames, pages * 8);
        ram_root_mib = disk.sector_count() as u64 / 2048;
        match crate::fs::nextfs3::NextFs3::format(disk) {
            Ok(fs) => unsafe {
                *RAM_ROOT.get() = Some(fs);
                let r = RAM_ROOT.get().as_mut().unwrap() as *mut crate::fs::nextfs3::NextFs3<crate::io::ramdisk::RamDisk<KernelFrames>>;
                vfs().mount("/", &mut *r).expect("mount / ram");
            },
            Err(e) => {
                kprintln!("[VFS] disco em memoria falhou ({:?}); raiz no PoolFs de 32 MiB", e);
                ram_root_mib = 0;
                unsafe { vfs().mount("/", &mut *(RAMFS_ROOT.get() as *mut RootRamFs)).expect("mount / ram"); }
            }
        }
    }
    for dir in ["/data", "/tmp", "/apps"] {
        match vfs().mkdir(dir) { Ok(()) | Err(VfsError::Exists) => {} Err(e) => kprintln!("[VFS] ERRO mkdir {}: {:?}", dir, e) }
    }
    unsafe { vfs().mount("/tmp", &mut *(RAMFS_TMP.get() as *mut RamFs)).expect("mount /tmp"); }
    // C18: as respostas da rede (`/cache/r<n>.bin`, lidas uma vez e apagadas) ficam na memoria quando a raiz e o
    // disco: gravar 600 KB de pagina no NextFS segurava o trabalhador de arquivos (e a interface) por segundos e gastava
    // o disco a toa. O pool de 32 MiB que serviria de raiz sem disco esta livre nesse caso.
    let cache_ram = (kind == RootKind::NextFsDisk || ram_root_mib > 0) && match vfs().mkdir("/cache") { Ok(()) | Err(VfsError::Exists) => true, Err(_) => false }
        && unsafe { vfs().mount("/cache", &mut *(RAMFS_ROOT.get() as *mut RootRamFs)).is_ok() };
    if ram_root_mib > 0 {
        kprintln!("[VFS] Montagens: / (nextfs v3 em memoria, ate {} MiB; gasta so o que for gravado), /tmp (ramfs){}", ram_root_mib, if cache_ram { ", /cache (memoria, 32 MiB)" } else { "" });
    } else {
        kprintln!("[VFS] Montagens: / ({}), /tmp (ramfs){}", if kind == RootKind::NextFsDisk { "nextfs" } else { "ramfs" }, if cache_ram { ", /cache (memoria, 32 MiB)" } else { "" });
    }
    kind
}
