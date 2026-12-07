//! C3.129: o hardware do SMP: APIC local (xAPIC por MMIO ou x2APIC por MSR, no modo em que o firmware deixou),
//! calibração do timer da APIC contra o PIT, partida dos APs (INIT-SIPI-SIPI) e IPIs ("acorde" e "pare").
//! As regras puras (MADT, página do trampolim, trava global) estão em `smp.rs`.
use crate::arch::x86_64::cpu as arch;
use crate::sched::smp::{self, Madt, BKL, MAX_CPUS, VEC_HALT, VEC_KICK, VEC_SPURIOUS, VEC_TIMER};
use core::ptr::addr_of;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};

core::arch::global_asm!(include_str!("ap_boot.S"), options(att_syntax));

unsafe extern "C" {
    static ap_tramp_start: u8;
    static ap_tramp_end: u8;
    static ap_gdtr: u8;
    static ap_pm_ptr: u8;
    static ap_lm_ptr: u8;
    static ap_cr3: u8;
    static ap_stack: u8;
    static ap_arg: u8;
    static ap_entry: u8;
    static ap_tramp_gdt: u8;
    static ap_tramp_pm: u8;
    static ap_tramp_lm: u8;
    static pml4_table: u8;
    fn ap_long_entry();
}

const MODE_OFF: u8 = 0;
const MODE_XAPIC: u8 = 1;
const MODE_X2APIC: u8 = 2;
static MODE: AtomicU8 = AtomicU8::new(MODE_OFF);
static LAPIC_BASE: AtomicU64 = AtomicU64::new(0);

/// Processadores trabalhando (o BSP conta).
pub static ONLINE: AtomicUsize = AtomicUsize::new(1);
static STARTED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static ALIVE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// Bit c = o processador c esta no `hlt` sem trabalho (alvo do "acorde").
static IDLE_MASK: AtomicU32 = AtomicU32::new(0);
static TIMER_COUNT: AtomicU32 = AtomicU32::new(0);
static TSC_PER_MS: AtomicU64 = AtomicU64::new(0);
static KICKS: AtomicU64 = AtomicU64::new(0);
/// C3.130: "voce foi acordado de proposito" (o ocioso so pega a trava se tiver isto ou, no BSP, a cada 10 ms).
static KICKED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// C3.130: o timer da APIC deste AP esta ligado (so precisa dele rodando processo: quantum e watchdog).
static TIMER_ON: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static mut CONTROL: arch::CpuControl = arch::CpuControl { cr0: 0, cr4: 0, efer: 0, pat: 0 };

// Registradores (deslocamento xAPIC; no x2APIC o MSR e 0x800 + desl/16).
const R_ID: u32 = 0x20;
const R_TPR: u32 = 0x80;
const R_EOI: u32 = 0xB0;
const R_SVR: u32 = 0xF0;
const R_ICR_LO: u32 = 0x300;
const R_ICR_HI: u32 = 0x310;
const R_LVT_TIMER: u32 = 0x320;
const R_LINT0: u32 = 0x350;
const R_LINT1: u32 = 0x360;
const R_TIMER_INIT: u32 = 0x380;
const R_TIMER_CUR: u32 = 0x390;
const R_TIMER_DIV: u32 = 0x3E0;
const MSR_APIC_BASE: u32 = 0x1B;

fn mode() -> u8 { MODE.load(Ordering::Relaxed) }

unsafe fn rd(reg: u32) -> u32 { unsafe {
    match mode() {
        MODE_X2APIC => arch::rdmsr(0x800 + (reg >> 4)) as u32,
        MODE_XAPIC => core::ptr::read_volatile((LAPIC_BASE.load(Ordering::Relaxed) + reg as u64) as *const u32),
        _ => 0,
    }
}}
unsafe fn wr(reg: u32, v: u32) { unsafe {
    match mode() {
        MODE_X2APIC => arch::wrmsr(0x800 + (reg >> 4), v as u64),
        MODE_XAPIC => core::ptr::write_volatile((LAPIC_BASE.load(Ordering::Relaxed) + reg as u64) as *mut u32, v),
        _ => {}
    }
}}

/// Fim de interrupcao na APIC local (timer dos APs, "acorde").
pub fn eoi() { unsafe { wr(R_EOI, 0) } }

/// ID da APIC deste processador.
pub fn lapic_id() -> u32 {
    unsafe { match mode() { MODE_X2APIC => rd(R_ID), MODE_XAPIC => rd(R_ID) >> 24, _ => 0 } }
}

/// Manda um IPI. `dest` = ID da APIC; `low` = parte baixa do ICR (vetor, modo de entrega, atalho de destino).
unsafe fn send_ipi(dest: u32, low: u32) { unsafe {
    match mode() {
        MODE_X2APIC => arch::wrmsr(0x800 + (R_ICR_LO >> 4), ((dest as u64) << 32) | low as u64),
        MODE_XAPIC => {
            wr(R_ICR_HI, dest << 24);
            wr(R_ICR_LO, low);
            for _ in 0..100_000 { if rd(R_ICR_LO) & (1 << 12) == 0 { break; } core::hint::spin_loop(); }
        }
        _ => {}
    }
}}

fn udelay(us: u64) {
    let per_ms = TSC_PER_MS.load(Ordering::Relaxed).max(1);
    let t0 = crate::diag::benchmark::read_tsc();
    let want = us.saturating_mul(per_ms) / 1000;
    while crate::diag::benchmark::read_tsc().wrapping_sub(t0) < want { core::hint::spin_loop(); }
}

unsafe fn enable_local() { unsafe {
    wr(R_SVR, (rd(R_SVR) & !0xFF) | 0x100 | VEC_SPURIOUS as u32);
    wr(R_TPR, 0);
}}

/// Liga a APIC local do BSP sem mudar o modo que o firmware escolheu. Se ela estava desligada de vez, liga e poe o
/// LINT0 em ExtINT (o PIT continua chegando pelo PIC) e o LINT1 em NMI, o "virtual wire" do padrao MP.
unsafe fn init_bsp_apic() -> Result<(), &'static str> { unsafe {
    if core::arch::x86_64::__cpuid(1).edx & (1 << 9) == 0 { return Err("CPU sem APIC local"); }
    let base = arch::rdmsr(MSR_APIC_BASE);
    let was_on = base & (1 << 11) != 0;
    if base & (1 << 10) != 0 && was_on {
        MODE.store(MODE_X2APIC, Ordering::Relaxed);
    } else {
        let phys = base & 0x000F_FFFF_FFFF_F000;
        if phys % 0x1000 != 0 || phys < (1 << 30) || phys >= (4u64 << 30) { return Err("APIC local fora da janela mapeavel"); }
        if !crate::mem::kernel_space::map_kernel_rw_2m(phys & !0x1F_FFFF) { return Err("nao consegui mapear a APIC local"); }
        if !was_on { arch::wrmsr(MSR_APIC_BASE, base | (1 << 11)); }
        LAPIC_BASE.store(phys, Ordering::Relaxed);
        MODE.store(MODE_XAPIC, Ordering::Relaxed);
    }
    if !was_on { wr(R_LINT0, 0x700); wr(R_LINT1, 0x400); }
    enable_local();
    Ok(())
}}

/// Espera o PIT dar um tick (o `hlt` acorda na IRQ0; o kernel ainda nao entrou em grupo nenhum).
unsafe fn wait_tick() { unsafe {
    let t = crate::runtime::ticks();
    while crate::runtime::ticks() == t { arch::idle_once(); }
}}

/// Mede o timer da APIC (divisor 1) e o TSC contra ~30 ms de ticks do PIT.
unsafe fn calibrate() -> Option<u32> { unsafe {
    let n = (crate::runtime::TIMER_HZ as u64 * 30 / 1000).max(3);
    wr(R_TIMER_DIV, 0xB); // divisor 1: com tick de 1 ms, mais resolucao
    wr(R_LVT_TIMER, 0x1_0000 | VEC_TIMER as u32); // mascarado, um disparo
    wait_tick();
    let t0 = crate::diag::benchmark::read_tsc();
    wr(R_TIMER_INIT, u32::MAX);
    for _ in 0..n { wait_tick(); }
    let cur = rd(R_TIMER_CUR);
    let t1 = crate::diag::benchmark::read_tsc();
    wr(R_TIMER_INIT, 0);
    let ms = n * 1000 / crate::runtime::TIMER_HZ as u64;
    TSC_PER_MS.store(t1.wrapping_sub(t0) / ms.max(1), Ordering::Relaxed);
    smp::lapic_initial_count((u32::MAX - cur) as u64, n, crate::runtime::TIMER_HZ, crate::runtime::TIMER_HZ)
}}

fn off(sym: *const u8) -> usize { sym as usize - addr_of!(ap_tramp_start) as usize }

/// C3.130: liga a APIC local do BSP (mesmo com `fer.smp=0`: a interrupcao MSI dos dispositivos chega por ela).
/// C3.133: e ja calibra o timer da APIC e o TSC contra o PIT (o relogio sob demanda precisa do TSC medido).
pub unsafe fn init_lapic() -> bool { unsafe {
    if mode() != MODE_OFF { return true; }
    match init_bsp_apic() {
        Ok(()) => {
            arch::set_apic_id(lapic_id());
            match calibrate() {
                Some(c) => TIMER_COUNT.store(c, Ordering::Relaxed),
                None => crate::kprintln!("[APIC] timer da APIC nao calibrou"),
            }
            true
        }
        Err(e) => { crate::kprintln!("[APIC] {}", e); false }
    }
}}

// ------------------------------------------------------------ C3.133: relogio sob demanda (TSC-deadline)
/// Relogio pelo TSC e um disparo unico por processador, programado para o proximo evento que importa (fim do quantum,
/// prazo do watchdog, primeiro dorminhoco, conferencia do BSP). Sem tique fixo: processador ocioso dorme no `hlt` ate
/// precisar, e o disparo cai no microssegundo certo em vez do proximo tique de 1 ms. Sem suporte (ou `fer.tickless=0`):
/// o PIT de 1 kHz continua, como na C3.130.
static TICKLESS: AtomicBool = AtomicBool::new(false);
/// 1 = TSC-deadline (o normal no Surface: Kaby Lake); 2 = timer da APIC em disparo unico (sem TSC-deadline, ex.: QEMU
/// sem KVM; o relogio continua pelo TSC).
static TICK_MODE: AtomicU8 = AtomicU8::new(0);
pub fn tick_mode_name() -> &'static str { match TICK_MODE.load(Ordering::Relaxed) { 1 => "TSC-deadline", 2 => "APIC em disparo unico", _ => "PIT" } }
static TSC_BASE: AtomicU64 = AtomicU64::new(0);
const MSR_TSC_DEADLINE: u32 = 0x6E0;
static LVT_DEADLINE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static ARMS: AtomicU64 = AtomicU64::new(0);
/// Instante (ms) para o qual cada processador armou o disparo e o maior atraso visto (diagnostico do relogio).
static ARMED_AT: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(u64::MAX) }; MAX_CPUS];
static MAX_LATE_MS: AtomicU64 = AtomicU64::new(0);
/// Chamado no tratador do disparo: mede quanto ele chegou atrasado.
pub fn note_fire() {
    let at = ARMED_AT[arch::cpu()].swap(u64::MAX, Ordering::Relaxed);
    if at != u64::MAX { let late = now_ms_tsc().saturating_sub(at); MAX_LATE_MS.fetch_max(late, Ordering::Relaxed); }
}
pub fn max_late_ms() -> u64 { MAX_LATE_MS.load(Ordering::Relaxed) }

/// O relogio sob demanda esta ligado?
#[inline]
pub fn tickless() -> bool { TICKLESS.load(Ordering::Relaxed) }

/// C3.174: microssegundos pelo TSC, na MESMA origem de `now_ms_tsc` (system_time do Kernel Kit).
#[inline]
pub fn now_us_tsc() -> u64 {
    let per = TSC_PER_MS.load(Ordering::Relaxed).max(1) as u128;
    (crate::diag::benchmark::read_tsc().wrapping_sub(TSC_BASE.load(Ordering::Relaxed)) as u128 * 1000 / per) as u64
}

/// Milissegundos do relogio pelo TSC (mesma origem dos ticks do PIT antes da troca).
#[inline]
pub fn now_ms_tsc() -> u64 {
    let per = TSC_PER_MS.load(Ordering::Relaxed).max(1);
    crate::diag::benchmark::read_tsc().wrapping_sub(TSC_BASE.load(Ordering::Relaxed)) / per
}

/// (o CPU anuncia TSC-deadline, o TSC e invariante) pela CPUID.
pub fn tsc_deadline_caps() -> (bool, bool) {
    let dl = core::arch::x86_64::__cpuid(1).ecx & (1 << 24) != 0;
    let max_ext = core::arch::x86_64::__cpuid(0x8000_0000).eax;
    let inv = max_ext >= 0x8000_0007 && core::arch::x86_64::__cpuid(0x8000_0007).edx & (1 << 8) != 0;
    (dl, inv)
}

/// Liga o relogio sob demanda. `now_ticks` = ms do relogio atual (o PIT), para o TSC continuar dali. `force` aceita TSC
/// nao anunciado como invariante (so para o QEMU, que nao anuncia). Desliga a IRQ0 do PIT.
pub unsafe fn enable_tickless(now_ticks: u64, force: bool) -> Result<(), &'static str> { unsafe {
    if mode() == MODE_OFF { return Err("sem APIC local"); }
    let per = TSC_PER_MS.load(Ordering::Relaxed);
    if per < 1000 { return Err("TSC nao calibrado"); }
    let (dl, inv) = tsc_deadline_caps();
    if !dl && !force { return Err("o processador nao tem timer TSC-deadline (fer.tickless=1 usa o timer da APIC em disparo unico)"); }
    if !inv && !force { return Err("TSC nao invariante (use fer.tickless=1 para forcar)"); }
    if !dl && TIMER_COUNT.load(Ordering::Relaxed) == 0 { return Err("timer da APIC nao calibrado"); }
    TICK_MODE.store(if dl { 1 } else { 2 }, Ordering::Relaxed);
    TSC_BASE.store(crate::diag::benchmark::read_tsc().wrapping_sub(now_ticks.saturating_mul(per)), Ordering::Relaxed);
    TICKLESS.store(true, Ordering::Release);
    arch::outb(0x21, arch::inb(0x21) | 1); // IRQ0 (PIT) mascarada: o relogio agora e o TSC
    Ok(())
}}

/// Programa o disparo unico DESTE processador para o instante `at_ms` do relogio (`u64::MAX` = nenhum). Instante ja
/// passado dispara na hora. So no modo sob demanda.
pub fn arm_at_ms(at_ms: u64) {
    if !tickless() { return; }
    let me = arch::cpu();
    let deadline = TICK_MODE.load(Ordering::Relaxed) == 1;
    ARMED_AT[me].store(at_ms, Ordering::Relaxed);
    unsafe {
        if !LVT_DEADLINE[me].swap(true, Ordering::Relaxed) {
            wr(R_TIMER_INIT, 0);
            wr(R_TIMER_DIV, 0xB);
            wr(R_LVT_TIMER, if deadline { 2 << 17 } else { 0 } | VEC_TIMER as u32); // TSC-deadline ou disparo unico
            core::arch::asm!("mfence");
        }
        if deadline {
            if at_ms == u64::MAX { arch::wrmsr(MSR_TSC_DEADLINE, 0); return; }
            let per = TSC_PER_MS.load(Ordering::Relaxed).max(1);
            let tsc = TSC_BASE.load(Ordering::Relaxed).wrapping_add(at_ms.saturating_mul(per)).max(1);
            arch::wrmsr(MSR_TSC_DEADLINE, tsc);
        } else {
            if at_ms == u64::MAX { wr(R_TIMER_INIT, 0); return; }
            let left = at_ms.saturating_sub(now_ms_tsc());
            let count = left.saturating_mul(TIMER_COUNT.load(Ordering::Relaxed) as u64).clamp(1, u32::MAX as u64) as u32;
            wr(R_TIMER_INIT, count);
        }
    }
    ARMS.fetch_add(1, Ordering::Relaxed);
}
pub fn arms() -> u64 { ARMS.load(Ordering::Relaxed) }
pub fn tsc_per_ms() -> u64 { TSC_PER_MS.load(Ordering::Relaxed) }

/// A APIC local esta ligada (EOI e IPIs funcionam).
pub fn lapic_ready() -> bool { mode() != MODE_OFF }

/// Liga os APs listados na MADT (no maximo `want` processadores ao todo). Chamar com o PIT rodando, a IDT carregada,
/// `init_lapic` feito e a trava global na mao do BSP. Devolve quantos processadores ficaram trabalhando.
pub unsafe fn start(madt: &Madt, want: usize, tramp: u64) -> usize { unsafe {
    if !init_lapic() { crate::kprintln!("[SMP] sem APIC local; so o processador de boot"); return 1; }
    let bsp = lapic_id();
    let count = TIMER_COUNT.load(Ordering::Relaxed);
    if count == 0 { crate::kprintln!("[SMP] timer da APIC nao calibrou; so o processador de boot"); return 1; }
    crate::kprintln!("[SMP] APIC local em modo {} (BSP id {}); timer: {} por tick; TSC: {} kHz",
        if mode() == MODE_X2APIC { "x2APIC" } else { "xAPIC" }, bsp, count, TSC_PER_MS.load(Ordering::Relaxed));
    let cr3 = addr_of!(pml4_table) as u64;
    let len = addr_of!(ap_tramp_end) as usize - addr_of!(ap_tramp_start) as usize;
    if tramp >= 0x10_0000 || tramp % 0x1000 != 0 || len > 0x1000 || cr3 >= (1 << 32) {
        crate::kprintln!("[SMP] trampolim invalido (pagina {:#x}, {} bytes, CR3 provisorio {:#x})", tramp, len, cr3);
        return 1;
    }
    CONTROL = arch::read_control();
    let p = tramp as *mut u8;
    core::ptr::copy_nonoverlapping(addr_of!(ap_tramp_start), p, len);
    let put32 = |sym: *const u8, v: u32| core::ptr::write_unaligned(p.add(off(sym)) as *mut u32, v);
    let put64 = |sym: *const u8, v: u64| core::ptr::write_unaligned(p.add(off(sym)) as *mut u64, v);
    put32(addr_of!(ap_gdtr).add(2), (tramp as usize + off(addr_of!(ap_tramp_gdt))) as u32);
    put32(addr_of!(ap_pm_ptr), (tramp as usize + off(addr_of!(ap_tramp_pm))) as u32);
    put32(addr_of!(ap_lm_ptr), (tramp as usize + off(addr_of!(ap_tramp_lm))) as u32);
    put64(addr_of!(ap_cr3), cr3);
    put64(addr_of!(ap_entry), ap_long_entry as *const () as u64);
    let vector = (tramp >> 12) as u32;
    let mut cpu = 1usize;
    for &id in &madt.ids[..madt.n] {
        if id == bsp { continue; }
        if cpu >= want.min(MAX_CPUS) { break; }
        put64(addr_of!(ap_stack), arch::ap_stack_top(cpu));
        put64(addr_of!(ap_arg), cpu as u64);
        core::sync::atomic::fence(Ordering::SeqCst);
        STARTED[cpu].store(false, Ordering::SeqCst);
        send_ipi(id, 0x4500); // INIT (assert)
        udelay(10_000);
        for _ in 0..2 {
            send_ipi(id, 0x4600 | vector); // STARTUP
            udelay(200);
            if STARTED[cpu].load(Ordering::Acquire) { break; }
        }
        let mut waited = 0;
        while !STARTED[cpu].load(Ordering::Acquire) && waited < 2000 { udelay(100); waited += 1; }
        if !STARTED[cpu].load(Ordering::Acquire) {
            // Nao arrisca o proximo: um AP atrasado acordaria com a pilha do seguinte. Volta este para o INIT.
            send_ipi(id, 0x4500);
            crate::kprintln!("[SMP] APIC id {} nao respondeu ao SIPI; parando a partida aqui", id);
            break;
        }
        let mut waited = 0;
        while !ALIVE[cpu].load(Ordering::Acquire) && waited < 5000 { udelay(100); waited += 1; }
        if !ALIVE[cpu].load(Ordering::Acquire) { crate::kprintln!("[SMP] CPU {} (APIC id {}) nao terminou a inicializacao", cpu, id); break; }
        cpu += 1;
        ONLINE.store(cpu, Ordering::Release);
    }
    cpu
}}

/// Entrada Rust de cada AP (vinda de `ap_long_entry`, ja no CR3 do kernel e na pilha propria).
#[unsafe(no_mangle)]
extern "C" fn ap_rust_main(cpu: usize) -> ! {
    STARTED[cpu].store(true, Ordering::Release); // o trampolim ja pode ser reescrito para o proximo AP
    unsafe {
        arch::write_control(CONTROL);
        arch::init_gdt_tss_ap(cpu);
        arch::load_idt();
        arch::init_syscall();
        let base = arch::rdmsr(MSR_APIC_BASE);
        let want = base | (1 << 11) | if mode() == MODE_X2APIC { 1 << 10 } else { 0 };
        if want != base { arch::wrmsr(MSR_APIC_BASE, want); }
        enable_local();
        wr(R_LINT0, 0x1_0000); // ExtINT so no BSP
        arch::set_apic_id(lapic_id());
        wr(R_TIMER_DIV, 0xB); // divisor 1: com tick de 1 ms, mais resolucao
        wr(R_LVT_TIMER, (1 << 17) | VEC_TIMER as u32); // periodico
        wr(R_TIMER_INIT, TIMER_COUNT.load(Ordering::Relaxed));
    }
    TIMER_ON[cpu].store(true, Ordering::Relaxed);
    ALIVE[cpu].store(true, Ordering::Release);
    crate::runtime::ap_main(cpu)
}

/// Este processador vai dormir no `hlt` sem trabalho (ou acordou).
pub fn set_idle(cpu: usize, idle: bool) {
    if idle { IDLE_MASK.fetch_or(1 << cpu, Ordering::AcqRel); } else { IDLE_MASK.fetch_and(!(1 << cpu), Ordering::AcqRel); }
}

/// C3.130: liga/desliga o timer periodico da APIC deste AP. Ocioso, o AP dorme ate um "acorde" (sem 1000 interrupcoes
/// por segundo a toa); rodando processo, o timer volta (preempcao e watchdog). No BSP nao faz nada (o relogio e o PIT).
pub fn ap_timer(on: bool) {
    let me = arch::cpu();
    if me == 0 || mode() == MODE_OFF || tickless() || TIMER_ON[me].swap(on, Ordering::Relaxed) == on { return; }
    unsafe {
        if on { wr(R_LVT_TIMER, (1 << 17) | VEC_TIMER as u32); wr(R_TIMER_INIT, TIMER_COUNT.load(Ordering::Relaxed)); } else { wr(R_TIMER_INIT, 0); }
    }
}

/// O ocioso foi acordado de proposito desde a ultima vez? (consome o aviso)
pub fn take_kicked(cpu: usize) -> bool { KICKED[cpu].swap(false, Ordering::AcqRel) }

/// C3.130: o relogio viu que um dorminhoco venceu: acorda um processador ocioso (o proprio, se ele esta no `hlt`).
pub fn wake_for_timer() {
    let me = arch::cpu();
    if IDLE_MASK.load(Ordering::Acquire) & (1 << me) != 0 { KICKED[me].store(true, Ordering::Release); return; }
    kick_one();
}

/// Acorda os processadores ociosos (apareceu trabalho: mensagem, processo novo, processo que voltou a ficar pronto).
pub fn kick_idle() {
    if ONLINE.load(Ordering::Relaxed) < 2 { return; }
    let me = arch::cpu();
    let mask = IDLE_MASK.load(Ordering::Acquire) & !(1 << me);
    if mask == 0 { return; }
    for c in 0..MAX_CPUS {
        if mask & (1 << c) != 0 { KICKED[c].store(true, Ordering::Release); unsafe { send_ipi(arch::apic_id_of(c), VEC_KICK as u32); } KICKS.fetch_add(1, Ordering::Relaxed); }
    }
}

/// Acorda UM processador ocioso (o de menor indice), se houver.
pub fn kick_one() {
    if ONLINE.load(Ordering::Relaxed) < 2 { return; }
    let mask = IDLE_MASK.load(Ordering::Acquire) & !(1 << arch::cpu());
    if mask == 0 { return; }
    let c = mask.trailing_zeros() as usize;
    KICKED[c].store(true, Ordering::Release);
    unsafe { send_ipi(arch::apic_id_of(c), VEC_KICK as u32); }
    KICKS.fetch_add(1, Ordering::Relaxed);
}

/// C3.131: ha processador ocioso (no `hlt`)? Quantos estao ligados? "Acorde" para um processador especifico.
pub fn any_idle() -> bool { IDLE_MASK.load(Ordering::Acquire) != 0 }
pub fn online() -> usize { ONLINE.load(Ordering::Relaxed) }
pub fn kick_cpu(c: usize) {
    if c >= ONLINE.load(Ordering::Relaxed) || mode() == MODE_OFF { return; }
    unsafe { send_ipi(arch::apic_id_of(c), VEC_KICK as u32); }
    KICKS.fetch_add(1, Ordering::Relaxed);
}

/// Para os outros processadores (panico neste).
pub fn halt_others() {
    if ONLINE.load(Ordering::Relaxed) < 2 { return; }
    unsafe { send_ipi(0, (3 << 18) | VEC_HALT as u32); } // todos menos eu
}

/// (processadores, "acordes" enviados, esperas na trava global) para o diagnostico.
pub fn stats() -> (usize, u64, u32) { (ONLINE.load(Ordering::Relaxed), KICKS.load(Ordering::Relaxed), BKL.contended()) }
