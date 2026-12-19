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
/// C22.9: como terminou a partida dos outros processadores, para o Monitor (no aparelho não há serial):
/// `motivo | processadores na MADT << 8 | pedidos pela linha do kernel << 16 | APIC id que falhou << 24`.
/// Motivos: 0 ainda não tentou, 1 ligou todos, 2 desligado (`fer.smp`), 3 sem informação de boot, 4 sem MADT,
/// 5 MADT com menos de 2, 6 sem página para o trampolim, 7 sem APIC local, 8 timer da APIC não calibrou,
/// 9 trampolim inválido, 10 um auxiliar não respondeu ao SIPI, 11 um auxiliar não terminou de iniciar.
pub static SMP_STATUS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub fn set_smp_status(code: u32, madt_n: usize, want: usize, apic: u32) {
    SMP_STATUS.store(code | (madt_n.min(255) as u32) << 8 | (want.min(255) as u32) << 16 | (apic & 0xFF) << 24, Ordering::Relaxed);
}
static STARTED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static ALIVE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// Bit c = o processador c esta no `hlt` sem trabalho (alvo do "acorde").
static IDLE_MASK: AtomicU32 = AtomicU32::new(0);
static TIMER_COUNT: AtomicU32 = AtomicU32::new(0);
static TSC_PER_MS: AtomicU64 = AtomicU64::new(0);
static KICKS: AtomicU64 = AtomicU64::new(0);
/// C3.130: "voce foi acordado de proposito" (o ocioso so pega a trava se tiver isto ou, no BSP, a cada 10 ms).
///
/// C27.6: cada aviso tem o seu par de linhas de cache (128 bytes: o processador busca linhas aos pares). O repouso vigia a
/// LINHA, não o byte (MONITOR/MWAIT), e até a C27.5 os avisos dos processadores dividiam uma só: quem acordava conferia o
/// seu com um `swap` (uma escrita), isso acordava o vizinho que dormia, que conferia o dele e acordava o primeiro... Dois
/// processadores ociosos ficavam se acordando sem parar: no Surface Go, 138 a 168 mil acordadas por segundo, o pacote nunca
/// passava de C2, e o irmão de hyper-threading tomava metade do núcleo de quem desenhava a tela.
#[repr(C, align(128))]
struct Aviso(AtomicBool);
static KICKED: [Aviso; MAX_CPUS] = [const { Aviso(AtomicBool::new(false)) }; MAX_CPUS];
const _: () = assert!(core::mem::size_of::<Aviso>() == 128);
/// C22.9: endereço do "acorde" de `cpu` (o MONITOR do repouso fundo vigia esta linha de cache).
pub fn kicked_addr(cpu: usize) -> *const u8 { KICKED[cpu.min(MAX_CPUS - 1)].0.as_ptr() as *const u8 }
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
const R_VERSION: u32 = 0x30;
const R_ISR: u32 = 0x100;
const R_LVT_CMCI: u32 = 0x2F0;
const R_LVT_TIMER: u32 = 0x320;
const R_LVT_THERMAL: u32 = 0x330;
const R_LVT_PERF: u32 = 0x340;
const R_LVT_ERROR: u32 = 0x370;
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

/// C27.4: o vetor `v` esta em servico nesta APIC local (falta o EOI)?
pub fn in_service(v: u32) -> bool {
    mode() != MODE_OFF && v < 256 && unsafe { rd(R_ISR + (v / 32) * 0x10) } & (1 << (v % 32)) != 0
}

/// C27.4: limpa o que o firmware deixou na APIC local deste processador: entradas LVT ligadas com vetores dele (timer da
/// UEFI, desempenho, erro, termico, CMCI) e interrupcoes em servico sem EOI, que bloqueiam todas as de prioridade igual
/// ou menor. Como o Linux (`clear_local_APIC`). O termico em modo SMI e do firmware (protecao de temperatura): fica.
unsafe fn clear_firmware_state() -> u32 { unsafe {
    let max_lvt = (rd(R_VERSION) >> 16) & 0xFF;
    let mut changed = 0;
    let mut mask = |reg: u32| {
        let v = rd(reg);
        if v & (1 << 16) == 0 { wr(reg, v | (1 << 16)); changed += 1; }
    };
    mask(R_LVT_TIMER);
    mask(R_LVT_ERROR);
    if max_lvt >= 4 { mask(R_LVT_PERF); }
    if max_lvt >= 5 && (rd(R_LVT_THERMAL) >> 8) & 7 != 2 { mask(R_LVT_THERMAL); }
    if max_lvt >= 6 && (rd(R_LVT_CMCI) >> 8) & 7 != 2 { mask(R_LVT_CMCI); }
    for _ in 0..256 {
        if (0..8).all(|k| rd(R_ISR + k * 0x10) == 0) { break; }
        wr(R_EOI, 0);
        changed += 1;
    }
    changed
}}

/// C27.4: mascara as entradas dos IOAPICs que a UEFI deixou ligadas (o kernel recebe por PIC e MSI). Uma interrupcao por
/// nivel sem driver volta para sempre depois de cada EOI e prende o processador. As entregues como SMI ficam (firmware).
/// `madt` = a tabela inteira. Devolve (IOAPICs vistos, entradas mascaradas).
pub unsafe fn quiet_ioapics(madt: &[u8]) -> (u32, u32) { unsafe {
    let (mut seen, mut masked) = (0, 0);
    for base in smp::ioapic_bases(madt).into_iter().flatten() {
        let mut old = 0u64;
        if !matches!(crate::mem::kernel_space::map_kernel_mmio_2m_force(base as u64 & !0x1F_FFFF, &mut old), 0 | 4) { continue; }
        let (sel, win) = (base as u64 as *mut u32, (base as u64 + 0x10) as *mut u32);
        let get = |r: u32| { core::ptr::write_volatile(sel, r); core::ptr::read_volatile(win) };
        let ver = get(1);
        if ver == u32::MAX || ver == 0 { continue; }
        seen += 1;
        for i in 0..=((ver >> 16) & 0xFF).min(239) {
            let lo = get(0x10 + i * 2);
            if lo & (1 << 16) != 0 || (lo >> 8) & 7 == 2 { continue; }
            core::ptr::write_volatile(sel, 0x10 + i * 2);
            core::ptr::write_volatile(win, lo | (1 << 16));
            masked += 1;
        }
    }
    (seen, masked)
}}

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
/// C22.9: como a APIC local do processador de boot ligou (o aparelho não tem serial): `IA32_APIC_BASE` lido na entrada
/// (32 bits de baixo) e notas: bit 0 = estava desligada pelo firmware e foi religada; bit 1 = a página dela estava mapeada
/// com cache e foi refeita sem cache; bit 2 = o CPUID continua dizendo "sem APIC" (segue pelo MSR); bit 8..15 = motivo da
/// falha (1 desligada e o processador não deixou religar, 2 fora da janela,
/// 3 sem tabela para mapear, 4 dentro de uma página de 1 GiB). Lido pelo `SYS_CPU_STATS`.
/// C27.2 (teste): `fer.test.lint0_mask=1`.
pub static TEST_MASK_LINT0: AtomicBool = AtomicBool::new(false);
pub static LAPIC_BASE_SEEN: AtomicU64 = AtomicU64::new(0);
pub static LAPIC_NOTES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

unsafe fn init_bsp_apic() -> Result<(), &'static str> { unsafe {
    let fail = |why: u32| { LAPIC_NOTES.fetch_or(why << 8, Ordering::Relaxed); };
    // Todo x86-64 tem o IA32_APIC_BASE. O CPUID.01H:EDX[9] fica 0 quando o firmware desligou a APIC pelo bit 11 desse
    // MSR (Intel SDM 10.4.3): antes o kernel desistia ali e ficava com 1 processador, sem MSI e sem relogio da APIC.
    let mut base = arch::rdmsr(MSR_APIC_BASE);
    LAPIC_BASE_SEEN.store(base, Ordering::Relaxed);
    if core::arch::x86_64::__cpuid(1).edx & (1 << 9) == 0 {
        // como o `apic_force_enable` do Linux: religa pelo MSR e segue pelo que o MSR diz (o CPUID pode continuar
        // mascarado). O QEMU não deixa religar uma APIC desligada assim (o hardware deixa): lá o kernel fica com 1.
        if base & (1 << 11) == 0 {
            arch::wrmsr(MSR_APIC_BASE, (base | (1 << 11)) & !(1 << 10)); // desligada -> xAPIC
            let after = arch::rdmsr(MSR_APIC_BASE);
            crate::kprintln!("[APIC] o firmware deixou a APIC local desligada (IA32_APIC_BASE {:#x}): {} ({:#x})", base,
                if after & (1 << 11) != 0 { "religada" } else { "o processador nao deixou religar" }, after);
            base = after;
            if base & (1 << 11) != 0 { LAPIC_NOTES.fetch_or(1, Ordering::Relaxed); }
        }
        if base & (1 << 11) == 0 { fail(1); return Err("APIC local desligada e o processador nao deixou religar"); }
        if core::arch::x86_64::__cpuid(1).edx & (1 << 9) == 0 { LAPIC_NOTES.fetch_or(4, Ordering::Relaxed); }
    }
    let was_on = base & (1 << 11) != 0 && LAPIC_NOTES.load(Ordering::Relaxed) & 1 == 0;
    if base & (1 << 10) != 0 && base & (1 << 11) != 0 {
        MODE.store(MODE_X2APIC, Ordering::Relaxed);
    } else {
        let phys = base & 0x000F_FFFF_FFFF_F000;
        if phys % 0x1000 != 0 || phys < (1 << 30) || phys >= (4u64 << 30) { fail(2); return Err("APIC local fora da janela mapeavel"); }
        let mut old = 0u64;
        match crate::mem::kernel_space::map_kernel_mmio_2m_force(phys & !0x1F_FFFF, &mut old) {
            0 => {}
            4 => {
                LAPIC_NOTES.fetch_or(2, Ordering::Relaxed);
                crate::kprintln!("[APIC] a pagina da APIC local ({:#x}) estava mapeada com cache (entrada {:#x}): refeita sem cache", phys, old);
            }
            1 => { fail(2); return Err("APIC local fora da janela mapeavel"); }
            3 => { fail(4); return Err("APIC local dentro de uma pagina de 1 GiB"); }
            _ => { fail(3); return Err("nao consegui mapear a APIC local"); }
        }
        if !was_on { arch::wrmsr(MSR_APIC_BASE, base | (1 << 11)); }
        LAPIC_BASE.store(phys, Ordering::Relaxed);
        MODE.store(MODE_XAPIC, Ordering::Relaxed);
    }
    // C27.2: liga por software ANTES de programar as LVT (desligada, a APIC ignora a escrita que desmascara) e põe o
    // processador de boot SEMPRE em "virtual wire" (LINT0 = ExtINT: o PIT chega pelo PIC; LINT1 = NMI), como o Linux faz
    // no BSP. Antes só fazia isso com a APIC desligada pelo firmware e confiava no resto: no KVM a LINT0 voltava
    // mascarada do pré-voo e o boot parava para sempre na calibração do timer
    // C27.2 (teste): `fer.test.lint0_mask=1` imita o que o KVM recebia do pré-voo (APIC desligada por software, LINT0
    // mascarada). O kernel tem que religar e refazer o virtual wire sozinho, senão o boot para na calibração
    if TEST_MASK_LINT0.load(Ordering::Relaxed) {
        wr(R_SVR, rd(R_SVR) & !0x100);
        wr(R_LINT0, rd(R_LINT0) | (1 << 16));
        crate::kprintln!("[APIC] teste: APIC desligada por software e LINT0 mascarada ({:#x}) antes de o kernel assumir", rd(R_LINT0));
    }
    let lint0 = rd(R_LINT0);
    enable_local();
    wr(R_LINT0, 0x700);
    wr(R_LINT1, 0x400);
    let cleared = clear_firmware_state();
    if cleared > 0 { crate::kprintln!("[APIC] {} entrada(s)/interrupcao(oes) deixada(s) pelo firmware: limpas", cleared); }
    if lint0 & (1 << 16) != 0 || lint0 & 0x700 != 0x700 {
        LAPIC_NOTES.fetch_or(8, Ordering::Relaxed);
        // o PIC pode ter ficado com o pedido do relógio pendente enquanto a linha estava mascarada (a saída dele já está
        // em alto e não muda mais): fim de interrupção e IRQ0 mascarada/desmascarada fazem o PIC reavaliar e pedir de novo
        let imr = arch::inb(0x21);
        arch::outb(0x21, imr | 1);
        arch::eoi_master();
        arch::outb(0x21, imr);
        crate::kprintln!("[APIC] LINT0 estava {:#x} ({}): refeita em ExtINT (o relogio do PIT chega por ela)", lint0,
            if lint0 & (1 << 16) != 0 { "mascarada" } else { "sem ExtINT" });
    }
    Ok(())
}}

/// Espera o PIT dar um tick (o `hlt` acorda na IRQ0; o kernel ainda nao entrou em grupo nenhum).
/// C27.2: com prazo pelo TSC (~1 s a 4 GHz, mais nos lentos). `false` = o tique não veio: antes o boot parava aqui para
/// sempre, em silêncio, quando a interrupção do PIT não chegava (LINT0 mascarada no KVM).
unsafe fn wait_tick() -> bool { unsafe {
    let t = crate::runtime::ticks();
    let t0 = crate::diag::benchmark::read_tsc();
    while crate::runtime::ticks() == t {
        if crate::diag::benchmark::read_tsc().wrapping_sub(t0) > WAIT_TICK_TSC { return false; }
        // o `hlt` acorda em qualquer interrupção; sem nenhuma chegando, a pausa curta deixa o prazo correr
        arch::enable_interrupts_and_pause();
    }
    true
}}
/// C27.2: prazo de `wait_tick` em ciclos do TSC.
const WAIT_TICK_TSC: u64 = 4_000_000_000;

/// C27.4: a IRQ0 do PIT chega a este processador? Os chipsets Skylake/Kaby Lake (o do Surface Go) podem vir com o relogio
/// do 8254 cortado para economizar energia: os registradores respondem, mas nenhuma interrupcao sai. O kernel dependia
/// dela para tudo (calibracao, sonos, prazos, vigia), e sem ela o boot parava em 0% para sempre.
static PIT_ALIVE: AtomicBool = AtomicBool::new(false);
pub fn pit_alive() -> bool { PIT_ALIVE.load(Ordering::Relaxed) }

/// Espera um tique do PIT por ate ~100 ms (pelo TSC ja medido).
unsafe fn check_pit() { unsafe {
    let per = TSC_PER_MS.load(Ordering::Relaxed);
    let limit = if per == 0 { WAIT_TICK_TSC } else { per * 100 };
    let (t, t0) = (crate::runtime::pit_ticks(), crate::diag::benchmark::read_tsc());
    while crate::runtime::pit_ticks() == t {
        if crate::diag::benchmark::read_tsc().wrapping_sub(t0) > limit {
            PIT_ALIVE.store(false, Ordering::Relaxed);
            crate::kprintln!("[TEMPO] o PIT nao interrompe neste aparelho (8254 desligado pelo chipset): o relogio sera o TSC");
            return;
        }
        arch::enable_interrupts_and_pause();
    }
    PIT_ALIVE.store(true, Ordering::Relaxed);
}}

pub unsafe fn recheck_pit() -> bool { unsafe { check_pit(); } pit_alive() }

/// Le o timer de energia do ACPI (3,579545 MHz) junto do TSC; das tentativas, fica a leitura mais rapida (uma SMI no meio
/// estragaria a medida).
unsafe fn pm_now(port: u16) -> (u32, u64) { unsafe {
    let mut best = (0u32, 0u64, u64::MAX);
    for _ in 0..5 {
        let a = crate::diag::benchmark::read_tsc();
        let v = arch::inl(port);
        let b = crate::diag::benchmark::read_tsc();
        if b.wrapping_sub(a) < best.2 { best = (v, a + b.wrapping_sub(a) / 2, b.wrapping_sub(a)); }
    }
    (best.0, best.1)
}}

/// C27.4: TSC (kHz) e timer da APIC (contagens por ms) contra o timer do ACPI, com as interrupcoes desligadas: nao precisa
/// do PIT nem do PIC. Duas janelas de 20 ms que concordem em 0,5%; ate quatro tentativas.
unsafe fn calibrate_pm(port: u16, mask: u32) -> Option<(u64, u32)> { unsafe {
    let window = smp::PM_TIMER_HZ / 50; // 20 ms
    let mut last: Option<u64> = None;
    for _ in 0..4 {
        let (p0, t0) = pm_now(port);
        wr(R_TIMER_INIT, u32::MAX);
        let (mut moved, mut p) = (false, p0);
        loop {
            let q = arch::inl(port);
            if q & mask != p & mask { moved = true; p = q; }
            if (p.wrapping_sub(p0) & mask) as u64 >= window { break; }
            let dt = crate::diag::benchmark::read_tsc().wrapping_sub(t0);
            if dt > WAIT_TICK_TSC || (!moved && dt > WAIT_TICK_TSC / 40) { wr(R_TIMER_INIT, 0); return None; } // parado
        }
        let cur = rd(R_TIMER_CUR);
        let (p1, t1) = pm_now(port);
        wr(R_TIMER_INIT, 0);
        let Some((khz, count)) = smp::pm_calibration(p0, p1, mask, t1.wrapping_sub(t0), (u32::MAX - cur) as u64) else { continue };
        if last.is_some_and(|l| l.abs_diff(khz) <= l / 200) { return Some((khz, count)); }
        last = Some(khz);
    }
    None
}}

/// Frequencia do TSC (kHz) que o proprio processador informa (CPUID.15H); 0 = nao informa.
fn cpuid_tsc_khz() -> u64 {
    let v = core::arch::x86_64::__cpuid(0);
    if v.eax < 0x15 || v.ebx != u32::from_le_bytes(*b"Genu") { return 0; }
    let (l1, l) = (core::arch::x86_64::__cpuid(1), core::arch::x86_64::__cpuid(0x15));
    let (family, model) = ((l1.eax >> 8) & 0xF, ((l1.eax >> 4) & 0xF) | ((l1.eax >> 12) & 0xF0));
    smp::tsc_khz_from_crystal(l.eax, l.ebx, l.ecx, family == 6 && matches!(model, 0x4E | 0x5E | 0x8E | 0x9E))
}

/// C27.4: mede o TSC e o timer da APIC sem depender do PIT. Ordem: timer do ACPI; o PIT (como antes), se ele interrompe;
/// a frequencia que o processador informa. Devolve as contagens do timer da APIC por ms.
unsafe fn calibrate() -> Option<u32> { unsafe {
    wr(R_TIMER_DIV, 0xB); // divisor 1
    wr(R_LVT_TIMER, 0x1_0000 | VEC_TIMER as u32); // mascarado, um disparo
    let told = cpuid_tsc_khz();
    let (mut how, mut got) = ("timer do ACPI", crate::runtime::pm_timer().and_then(|(port, mask)| calibrate_pm(port, mask)));
    if got.is_none() {
        how = "PIT";
        got = calibrate_pit().map(|c| (TSC_PER_MS.load(Ordering::Relaxed), c));
    }
    if got.is_none() && told > 0 {
        how = "CPUID";
        wr(R_TIMER_INIT, u32::MAX);
        let t0 = crate::diag::benchmark::read_tsc();
        while crate::diag::benchmark::read_tsc().wrapping_sub(t0) < told * 20 { core::hint::spin_loop(); }
        let cur = rd(R_TIMER_CUR);
        wr(R_TIMER_INIT, 0);
        got = Some((told, ((u32::MAX - cur) / 20).max(1)));
    }
    let (mut khz, count) = got?;
    // o valor do processador e exato (cristal): vale se a medida concorda
    if told > 0 && told.abs_diff(khz) <= told / 100 { khz = told; }
    TSC_PER_MS.store(khz, Ordering::Relaxed);
    check_pit();
    crate::kprintln!("[TEMPO] TSC a {} kHz medido pelo {}{}; PIT {}", khz, how, if told > 0 { " (confere com o CPUID.15H)" } else { "" },
        if pit_alive() { "interrompendo" } else { "MUDO" });
    Some(count)
}}

/// Mede o timer da APIC (divisor 1) e o TSC contra ~30 ms de ticks do PIT.
unsafe fn calibrate_pit() -> Option<u32> { unsafe {
    let n = (crate::runtime::TIMER_HZ as u64 * 30 / 1000).max(3);
    wr(R_TIMER_DIV, 0xB); // divisor 1: com tick de 1 ms, mais resolucao
    wr(R_LVT_TIMER, 0x1_0000 | VEC_TIMER as u32); // mascarado, um disparo
    if !wait_tick() {
        crate::kprintln!("[APIC] o PIT nao chegou em ~1 s (LINT0 {:#x}, TPR {:#x}, SVR {:#x}): timer da APIC sem calibrar", rd(R_LINT0), rd(R_TPR), rd(R_SVR));
        return None;
    }
    let t0 = crate::diag::benchmark::read_tsc();
    wr(R_TIMER_INIT, u32::MAX);
    for _ in 0..n { if !wait_tick() { wr(R_TIMER_INIT, 0); crate::kprintln!("[APIC] o PIT parou no meio da calibracao"); return None; } }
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
/// C27.4: algum disparo ja chegou (`verify_tickless`).
static FIRED: AtomicBool = AtomicBool::new(false);
/// Chamado no tratador do disparo: mede quanto ele chegou atrasado.
pub fn note_fire() {
    FIRED.store(true, Ordering::Relaxed);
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
    // C27.4: sem o PIT nao existe outro relogio: o TSC vale mesmo sem se dizer invariante
    let force = force || !pit_alive();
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

/// C27.4: confere que o disparo programado chega mesmo (ate ~50 ms) antes de o boot depender dele. Se o TSC-deadline nao
/// disparar, tenta o timer da APIC em disparo unico; se nem ele, volta ao PIT (se ele estiver vivo).
pub unsafe fn verify_tickless() -> Result<(), &'static str> { unsafe {
    for _ in 0..2 {
        FIRED.store(false, Ordering::Relaxed);
        arm_at_ms(now_ms_tsc() + 2);
        let t0 = now_ms_tsc();
        while now_ms_tsc().wrapping_sub(t0) < 50 {
            arch::enable_interrupts_and_pause();
            if FIRED.load(Ordering::Relaxed) { return Ok(()); }
        }
        if TICK_MODE.load(Ordering::Relaxed) != 1 || TIMER_COUNT.load(Ordering::Relaxed) == 0 { break; }
        crate::kprintln!("[TEMPO] o TSC-deadline nao disparou; usando o timer da APIC em disparo unico");
        arch::wrmsr(MSR_TSC_DEADLINE, 0);
        TICK_MODE.store(2, Ordering::Relaxed);
        LVT_DEADLINE[arch::cpu()].store(false, Ordering::Relaxed);
    }
    if !pit_alive() { return Err("nenhum timer interrompe: nem o PIT, nem o da APIC"); }
    wr(R_TIMER_INIT, 0);
    wr(R_LVT_TIMER, 0x1_0000 | VEC_TIMER as u32);
    TICKLESS.store(false, Ordering::Release);
    arch::outb(0x21, arch::inb(0x21) & !1);
    Err("o timer da APIC nao interrompe; de volta ao PIT")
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
    if !init_lapic() { crate::kprintln!("[SMP] sem APIC local; so o processador de boot"); set_smp_status(7, madt.n, want, 0); return 1; }
    let bsp = lapic_id();
    let count = TIMER_COUNT.load(Ordering::Relaxed);
    if count == 0 { crate::kprintln!("[SMP] timer da APIC nao calibrou; so o processador de boot"); set_smp_status(8, madt.n, want, 0); return 1; }
    crate::kprintln!("[SMP] APIC local em modo {} (BSP id {}); timer: {} por tick; TSC: {} kHz",
        if mode() == MODE_X2APIC { "x2APIC" } else { "xAPIC" }, bsp, count, TSC_PER_MS.load(Ordering::Relaxed));
    let cr3 = addr_of!(pml4_table) as u64;
    let len = addr_of!(ap_tramp_end) as usize - addr_of!(ap_tramp_start) as usize;
    if tramp >= 0x10_0000 || tramp % 0x1000 != 0 || len > 0x1000 || cr3 >= (1 << 32) {
        crate::kprintln!("[SMP] trampolim invalido (pagina {:#x}, {} bytes, CR3 provisorio {:#x})", tramp, len, cr3);
        set_smp_status(9, madt.n, want, 0);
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
    set_smp_status(1, madt.n, want, 0);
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
            set_smp_status(10, madt.n, want, id);
            break;
        }
        let mut waited = 0;
        while !ALIVE[cpu].load(Ordering::Acquire) && waited < 5000 { udelay(100); waited += 1; }
        if !ALIVE[cpu].load(Ordering::Acquire) { crate::kprintln!("[SMP] CPU {} (APIC id {}) nao terminou a inicializacao", cpu, id); set_smp_status(11, madt.n, want, id); break; }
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
        clear_firmware_state();
        wr(R_LINT0, 0x1_0000); // ExtINT so no BSP
        arch::set_apic_id(lapic_id());
        wr(R_TIMER_DIV, 0xB); // divisor 1: com tick de 1 ms, mais resolucao
        wr(R_LVT_TIMER, (1 << 17) | VEC_TIMER as u32); // periodico
        wr(R_TIMER_INIT, TIMER_COUNT.load(Ordering::Relaxed));
    }
    TIMER_ON[cpu].store(true, Ordering::Relaxed);
    crate::runtime::cpufreq::init_ap(); // C22.9: o pedido de desempenho e por processador logico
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
/// C27.6: só escreve se havia aviso (conferir é leitura: não mexe na linha de ninguém).
pub fn take_kicked(cpu: usize) -> bool { let k = &KICKED[cpu].0; k.load(Ordering::Acquire) && k.swap(false, Ordering::AcqRel) }

/// C3.130: o relogio viu que um dorminhoco venceu: acorda um processador ocioso (o proprio, se ele esta no `hlt`).
pub fn wake_for_timer() { wake_for_mask(0); }

/// C22.9: um trabalho que so pode rodar nos processadores de `mask` (bit por processador; 0 = qualquer) ficou pronto:
/// acorda o proprio (se ocioso e permitido) ou UM ocioso permitido. Antes era sempre o ocioso de menor numero, e quem
/// so roda no processador dos drivers (o som, a cada 5 ms) esperava ate algo acordar aquele processador por acaso.
pub fn wake_for_mask(mask: u32) {
    let me = arch::cpu();
    let m = if mask == 0 { u32::MAX } else { mask };
    let idle = IDLE_MASK.load(Ordering::Acquire);
    if idle & (1 << me) != 0 && m & (1 << me) != 0 { KICKED[me].0.store(true, Ordering::Release); return; }
    if idle & m & !(1 << me) != 0 { kick_mask(mask); return; }
    // ninguem permitido esta ocioso (estao rodando: pegam o trabalho na proxima fronteira); o proprio ocioso confere
    if idle & (1 << me) != 0 { KICKED[me].0.store(true, Ordering::Release); }
}

/// C22.9: acorda UM processador ocioso entre os de `mask` (0 = qualquer), outro que nao este.
pub fn kick_mask(mask: u32) {
    if ONLINE.load(Ordering::Relaxed) < 2 { return; }
    let idle = IDLE_MASK.load(Ordering::Acquire) & !(1 << arch::cpu());
    let m = if mask == 0 { idle } else { idle & mask };
    if m == 0 { return; }
    let c = m.trailing_zeros() as usize;
    KICKED[c].0.store(true, Ordering::Release);
    unsafe { send_ipi(arch::apic_id_of(c), VEC_KICK as u32); }
    KICKS.fetch_add(1, Ordering::Relaxed);
}

/// Acorda os processadores ociosos (apareceu trabalho: mensagem, processo novo, processo que voltou a ficar pronto).
pub fn kick_idle() {
    if ONLINE.load(Ordering::Relaxed) < 2 { return; }
    let me = arch::cpu();
    let mask = IDLE_MASK.load(Ordering::Acquire) & !(1 << me);
    if mask == 0 { return; }
    for c in 0..MAX_CPUS {
        if mask & (1 << c) != 0 { KICKED[c].0.store(true, Ordering::Release); unsafe { send_ipi(arch::apic_id_of(c), VEC_KICK as u32); } KICKS.fetch_add(1, Ordering::Relaxed); }
    }
}

/// Acorda UM processador ocioso (o de menor indice), se houver.
pub fn kick_one() {
    if ONLINE.load(Ordering::Relaxed) < 2 { return; }
    let mask = IDLE_MASK.load(Ordering::Acquire) & !(1 << arch::cpu());
    if mask == 0 { return; }
    let c = mask.trailing_zeros() as usize;
    KICKED[c].0.store(true, Ordering::Release);
    unsafe { send_ipi(arch::apic_id_of(c), VEC_KICK as u32); }
    KICKS.fetch_add(1, Ordering::Relaxed);
}

/// C3.131: ha processador ocioso (no `hlt`)? Quantos estao ligados? "Acorde" para um processador especifico.
pub fn any_idle() -> bool { IDLE_MASK.load(Ordering::Acquire) != 0 }
/// C22.9: bit c = o processador c esta ocioso.
pub fn idle_mask() -> u32 { IDLE_MASK.load(Ordering::Acquire) }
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
