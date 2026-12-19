//! C22.9: desempenho do processador.
//!
//! Até a C22.8 o kernel nunca pedia desempenho ao processador: ele rodava na frequência que o firmware deixou (no
//! Surface Go, um Pentium 4415Y sem ventoinha, isso pode ser bem menos que os 1,6 GHz nominais) e ninguém via quando a
//! temperatura o segurava. Aqui:
//! - com HWP (Speed Shift, CPUID.06H:EAX[7]): liga o HWP e pede a faixa inteira (do mínimo ao máximo), deixando o
//!   próprio processador escolher a frequência pela carga, com a preferência de energia (EPP) do modo escolhido
//!   (C25: 0x80 equilibrado, 0x40 desempenho, 0xC0 economia, 0xFF com a tela apagada; antes era sempre 0x40);
//! - sem HWP, com EIST (CPUID.01H:ECX[7]): pede a frequência nominal (CPUID.16H) pelo IA32_PERF_CTL;
//! - lê a frequência atual (IA32_PERF_STATUS) e o estado térmico (IA32_THERM_STATUS / PACKAGE_THERM_STATUS) para o
//!   Monitor.
//! Só toca em MSRs que o CPUID diz que existem, e só em processadores Intel (no QEMU, sem esses bits, nada acontece).
//! `fer.cpufreq=0` desliga o pedido (a leitura continua); `fer.cpufreq=max` trava na frequência máxima (para comparar).
use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};

const MSR_PERF_STATUS: u32 = 0x198;
const MSR_PERF_CTL: u32 = 0x199;
const MSR_THERM_STATUS: u32 = 0x19C;
const MSR_MISC_ENABLE: u32 = 0x1A0;
const MSR_PKG_THERM_STATUS: u32 = 0x1B1;
const MSR_PM_ENABLE: u32 = 0x770;
const MSR_HWP_CAPABILITIES: u32 = 0x771;
const MSR_HWP_REQUEST: u32 = 0x774;

pub const F_INTEL: u32 = 1 << 0;
pub const F_EIST: u32 = 1 << 1;
pub const F_HWP: u32 = 1 << 2;
pub const F_DTS: u32 = 1 << 3;
pub const F_PTM: u32 = 1 << 4;
pub const F_HWP_ON: u32 = 1 << 5;
pub const F_HWP_BY_US: u32 = 1 << 6;
pub const F_PERF_CTL_BY_US: u32 = 1 << 7;
pub const F_OFF: u32 = 1 << 8;
pub const F_EIST_FW_OFF: u32 = 1 << 9;
pub const F_HWP_EPP: u32 = 1 << 10;

static FLAGS: AtomicU32 = AtomicU32::new(0);
static BASE_MHZ: AtomicU32 = AtomicU32::new(0);
static MAX_MHZ: AtomicU32 = AtomicU32::new(0);
/// 0 = nada pedido, 1 = HWP, 2 = IA32_PERF_CTL.
static MODE: AtomicU8 = AtomicU8::new(0);
static REQUEST: AtomicU64 = AtomicU64::new(0);
/// C25: preferência de energia pedida (EPP) e a geração dela: cada processador regrava o pedido do HWP quando a
/// geração muda (na próxima saída do repouso). Começa em 0x80 (equilibrado); era 0x40 (puxado para desempenho).
static EPP: AtomicU8 = AtomicU8::new(0x80);
static EPP_GEN: AtomicU32 = AtomicU32::new(0);
/// C26: sono profundo: o máximo do HWP desce para o desempenho mais eficiente (`HWP_CAPABILITIES[23:16]`).
static CAP: AtomicBool = AtomicBool::new(false);
/// C27.6: tela em uso: o mínimo do HWP é o desempenho garantido (`HWP_CAPABILITIES[15:8]`).
static FLOOR: AtomicBool = AtomicBool::new(false);
static EPP_SEEN: [AtomicU32; crate::sched::smp::MAX_CPUS] = [const { AtomicU32::new(0) }; crate::sched::smp::MAX_CPUS];
/// `fer.cpufreq=max`: com HWP, mínimo = máximo (o processador não desce).
static LOCK_MAX: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

// `__cpuid` é seguro nos compiladores novos e `unsafe` nos antigos: o bloco fica para os dois
#[allow(unused_unsafe)]
fn caps() -> (u32, u32, u32) {
    let v = unsafe { __cpuid(0) };
    let intel = v.ebx == u32::from_le_bytes(*b"Genu") && v.edx == u32::from_le_bytes(*b"ineI") && v.ecx == u32::from_le_bytes(*b"ntel");
    let max_leaf = v.eax;
    let mut f = 0;
    if !intel { return (0, 0, 0); }
    f |= F_INTEL;
    if unsafe { __cpuid(1) }.ecx & (1 << 7) != 0 { f |= F_EIST; }
    if max_leaf >= 6 {
        let l6 = unsafe { __cpuid(6) };
        if l6.eax & 1 != 0 { f |= F_DTS; }
        if l6.eax & (1 << 6) != 0 { f |= F_PTM; }
        if l6.eax & (1 << 7) != 0 { f |= F_HWP; }
        if l6.eax & (1 << 10) != 0 { f |= F_HWP_EPP; }
    }
    let (base, max) = if max_leaf >= 0x16 { let l = unsafe { __cpuid(0x16) }; (l.eax & 0xFFFF, l.ebx & 0xFFFF) } else { (0, 0) };
    (f, base, max)
}

/// No processador de boot, antes de ligar os outros.
pub fn init_bsp(off: bool, lock_max: bool) {
    LOCK_MAX.store(lock_max, Ordering::Relaxed);
    let (mut f, base, max) = caps();
    BASE_MHZ.store(base, Ordering::Relaxed);
    MAX_MHZ.store(max, Ordering::Relaxed);
    if f & F_INTEL == 0 {
        FLAGS.store(f, Ordering::Relaxed);
        kprintln!("[CPU] desempenho: processador nao Intel (ou sem CPUID de energia): nada pedido");
        return;
    }
    let before = current_mhz_with(f);
    if f & F_HWP != 0 && unsafe { crate::arch::x86_64::cpu::rdmsr(MSR_PM_ENABLE) } & 1 != 0 { f |= F_HWP_ON; }
    if f & F_EIST != 0 && unsafe { crate::arch::x86_64::cpu::rdmsr(MSR_MISC_ENABLE) } & (1 << 16) == 0 { f |= F_EIST_FW_OFF; }
    if off {
        FLAGS.store(f | F_OFF, Ordering::Relaxed);
        kprintln!("[CPU] desempenho: pedido desligado (fer.cpufreq=0); agora {} MHz (nominal {} MHz)", before, base);
        return;
    }
    if f & F_HWP != 0 {
        if f & F_HWP_ON == 0 { unsafe { crate::arch::x86_64::cpu::wrmsr(MSR_PM_ENABLE, 1); } f |= F_HWP_ON | F_HWP_BY_US; }
        MODE.store(1, Ordering::Relaxed);
    } else if f & F_EIST != 0 && f & F_EIST_FW_OFF == 0 && base >= 100 {
        MODE.store(2, Ordering::Relaxed);
        f |= F_PERF_CTL_BY_US;
    }
    FLAGS.store(f, Ordering::Relaxed);
    apply_this_cpu();
    match MODE.load(Ordering::Relaxed) {
        1 => kprintln!("[CPU] desempenho: HWP {} (o processador escolhe a frequencia pela carga; faixa inteira, EPP {:#x}); pedido {:#x}; antes {} MHz, nominal {} MHz, maxima {} MHz",
            if f & F_HWP_BY_US != 0 { "ligado agora" } else { "ja estava ligado" }, if f & F_HWP_EPP != 0 { EPP.load(Ordering::Relaxed) } else { 0 }, REQUEST.load(Ordering::Relaxed), before, base, max),
        2 => kprintln!("[CPU] desempenho: frequencia nominal pedida pelo IA32_PERF_CTL ({} MHz); antes {} MHz", base, before),
        _ => kprintln!("[CPU] desempenho: {}; agora {} MHz", if f & F_EIST_FW_OFF != 0 { "EIST desligado pelo firmware: nada pedido" } else { "sem HWP nem EIST: nada pedido" }, before),
    }
}

/// Em cada processador auxiliar, ao ligar (o pedido de desempenho é por processador lógico).
pub fn init_ap() { apply_this_cpu(); }

/// C25: nova preferência de energia (0 = desempenho, 255 = economia). Este processador aplica já; os outros, na próxima
/// vez que saírem do repouso (`reapply_if_changed`).
pub fn set_epp(e: u8) {
    if EPP.swap(e, Ordering::Relaxed) == e { return; }
    EPP_GEN.fetch_add(1, Ordering::Release);
    reapply_if_changed();
}
pub fn epp() -> u8 { EPP.load(Ordering::Relaxed) }
/// C26: prende (ou solta) o teto de frequência do sono profundo; os outros processadores seguem na próxima acordada.
pub fn set_cap(on: bool) {
    if CAP.swap(on, Ordering::Relaxed) == on { return; }
    EPP_GEN.fetch_add(1, Ordering::Release);
    reapply_if_changed();
}
/// C27.6: sobe (ou solta) o mínimo enquanto a tela é usada; quem chamou (a interface) sente já, os outros ao sair do repouso.
pub fn set_floor(on: bool) {
    if FLOOR.swap(on, Ordering::Relaxed) == on { return; }
    EPP_GEN.fetch_add(1, Ordering::Release);
    reapply_if_changed();
}
/// C25: chamado na saída do repouso de cada processador: regrava o pedido do HWP se a preferência mudou. Barato (uma
/// leitura atômica) quando nada mudou.
pub fn reapply_if_changed() {
    let g = EPP_GEN.load(Ordering::Acquire);
    let me = crate::arch::x86_64::cpu::cpu();
    if me >= EPP_SEEN.len() || EPP_SEEN[me].swap(g, Ordering::AcqRel) == g { return; }
    if MODE.load(Ordering::Relaxed) == 1 && FLAGS.load(Ordering::Relaxed) & F_HWP_EPP != 0 { apply_this_cpu(); }
}

fn apply_this_cpu() {
    let f = FLAGS.load(Ordering::Relaxed);
    match MODE.load(Ordering::Relaxed) {
        1 => unsafe {
            // o IA32_PM_ENABLE é do pacote nos processadores conhecidos, mas se neste ele for por processador lógico, gravar o
            // pedido com o HWP desligado aqui daria #GP (e este auxiliar não subiria): liga antes, se precisar
            if crate::arch::x86_64::cpu::rdmsr(MSR_PM_ENABLE) & 1 == 0 { crate::arch::x86_64::cpu::wrmsr(MSR_PM_ENABLE, 1); }
            let c = crate::arch::x86_64::cpu::rdmsr(MSR_HWP_CAPABILITIES);
            let (highest, mut lowest) = (c & 0xFF, (c >> 24) & 0xFF);
            if LOCK_MAX.load(Ordering::Relaxed) { lowest = highest; }
            let epp = if f & F_HWP_EPP != 0 { EPP.load(Ordering::Relaxed) as u64 } else { 0 };
            // C26: no sono profundo o teto é o ponto mais eficiente (o trabalho de fundo é pouco: não vale subir o relógio)
            let efficient = (c >> 16) & 0xFF;
            let highest = if CAP.load(Ordering::Relaxed) && !LOCK_MAX.load(Ordering::Relaxed) { if efficient >= lowest && efficient != 0 { efficient } else { lowest } } else { highest };
            let guaranteed = (c >> 8) & 0xFF;
            if FLOOR.load(Ordering::Relaxed) && guaranteed != 0 { lowest = lowest.max(guaranteed); }
            // mínimo | máximo << 8 | desejado 0 (automático) << 16 | EPP << 24
            let req = lowest.min(highest) | (highest << 8) | (epp << 24);
            crate::arch::x86_64::cpu::wrmsr(MSR_HWP_REQUEST, req);
            REQUEST.store(req, Ordering::Relaxed);
        },
        2 => unsafe {
            let ratio = (BASE_MHZ.load(Ordering::Relaxed) / 100) as u64;
            let v = (crate::arch::x86_64::cpu::rdmsr(MSR_PERF_CTL) & !0xFFFF) | (ratio << 8);
            crate::arch::x86_64::cpu::wrmsr(MSR_PERF_CTL, v);
            REQUEST.store(v, Ordering::Relaxed);
        },
        _ => {}
    }
}

fn current_mhz_with(f: u32) -> u32 {
    if f & F_INTEL != 0 && f & F_EIST != 0 { (((unsafe { crate::arch::x86_64::cpu::rdmsr(MSR_PERF_STATUS) } >> 8) & 0xFF) * 100) as u32 } else { 0 }
}

/// Retrato para o Monitor (syscall `cpu_stats`), lido no processador que chamou.
pub struct Snapshot { pub flags: u32, pub base_mhz: u32, pub max_mhz: u32, pub cur_mhz: u32, pub therm: u64, pub pkg_therm: u64, pub mode: u32, pub request: u64 }

pub fn snapshot() -> Snapshot {
    let f = FLAGS.load(Ordering::Relaxed);
    let therm = if f & F_INTEL != 0 && f & F_DTS != 0 { unsafe { crate::arch::x86_64::cpu::rdmsr(MSR_THERM_STATUS) } } else { 0 };
    let pkg_therm = if f & F_INTEL != 0 && f & F_PTM != 0 { unsafe { crate::arch::x86_64::cpu::rdmsr(MSR_PKG_THERM_STATUS) } } else { 0 };
    Snapshot { flags: f, base_mhz: BASE_MHZ.load(Ordering::Relaxed), max_mhz: MAX_MHZ.load(Ordering::Relaxed), cur_mhz: current_mhz_with(f), therm, pkg_therm, mode: MODE.load(Ordering::Relaxed) as u32, request: REQUEST.load(Ordering::Relaxed) }
}
