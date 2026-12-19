//! H1: baseline de desempenho do kernel. Todas as medidas sao reportadas em ciclos TSC.
//! Nao converte ciclos em ns sem calibracao confiavel da frequencia do TSC.
//! Benchmarks que exigem ida/volta real Ring 3 permanecem explicitamente pendentes.
use core::sync::atomic::{AtomicU64, Ordering};
use crate::ipc::messages::{Ipc, Message, send_bit};
use crate::sched::engine::{Pick, Sched};
use crate::mem::kernel_space::{KernelFrames};

const IPC_SAMPLES: usize = 256;
const SCHED_SAMPLES: usize = 512;

static SYSCALL_COUNT: AtomicU64 = AtomicU64::new(0);
static SYSCALL_TOTAL: AtomicU64 = AtomicU64::new(0);
static SYSCALL_MIN: AtomicU64 = AtomicU64::new(u64::MAX);
static SYSCALL_MAX: AtomicU64 = AtomicU64::new(0);
static IRQ_LAST: AtomicU64 = AtomicU64::new(0);
static IRQ_COUNT: AtomicU64 = AtomicU64::new(0);
static IRQ_MIN: AtomicU64 = AtomicU64::new(u64::MAX);
static IRQ_MAX: AtomicU64 = AtomicU64::new(0);
static IRQ_TOTAL: AtomicU64 = AtomicU64::new(0);

#[inline(always)]
pub fn read_tsc() -> u64 {
    let lo: u32;
    let hi: u32;
    // LFENCE serializa a leitura em CPUs x86 modernas; TSC continua sendo ciclos,
    // nao nanossegundos. O resultado e usado somente como contador monotonicamente crescente.
    unsafe { core::arch::asm!("lfence", "rdtsc", "lfence", out("eax") lo, out("edx") hi, options(nostack)); }
    ((hi as u64) << 32) | lo as u64
}

#[inline]
fn atomic_min(dst: &AtomicU64, value: u64) {
    let mut old = dst.load(Ordering::Relaxed);
    while value < old {
        match dst.compare_exchange_weak(old, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break, Err(now) => old = now,
        }
    }
}
#[inline]
fn atomic_max(dst: &AtomicU64, value: u64) {
    let mut old = dst.load(Ordering::Relaxed);
    while value > old {
        match dst.compare_exchange_weak(old, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break, Err(now) => old = now,
        }
    }
}

/// Mede apenas o despacho Rust da syscall (nao inclui entrada SYSRET/round-trip Ring 3).
pub fn record_syscall_dispatch(cycles: u64) {
    SYSCALL_COUNT.fetch_add(1, Ordering::Relaxed);
    SYSCALL_TOTAL.fetch_add(cycles, Ordering::Relaxed);
    atomic_min(&SYSCALL_MIN, cycles);
    atomic_max(&SYSCALL_MAX, cycles);
}

/// Mede intervalos entre entradas IRQ0. E jitter do tick, nao latencia de entrega IRQ.
pub fn record_irq0_entry() {
    let now = read_tsc();
    let prev = IRQ_LAST.swap(now, Ordering::Relaxed);
    if prev != 0 {
        let delta = now.saturating_sub(prev);
        IRQ_COUNT.fetch_add(1, Ordering::Relaxed);
        IRQ_TOTAL.fetch_add(delta, Ordering::Relaxed);
        atomic_min(&IRQ_MIN, delta);
        atomic_max(&IRQ_MAX, delta);
    }
}

fn sort(values: &mut [u64]) {
    for i in 1..values.len() {
        let x = values[i];
        let mut j = i;
        while j > 0 && values[j - 1] > x { values[j] = values[j - 1]; j -= 1; }
        values[j] = x;
    }
}

/// C27: o broker da medição é ESTÁTICO. Com as duas pistas (ida de 32 + volta de 64 por endereço) um `Ipc` tem ~237 KiB:
/// criado na pilha de boot (256 KiB), como era antes, estourava a pilha e o kernel caía em falha dupla logo depois dos
/// autotestes (a "barra parada em 0%"). Só esta função o usa, uma vez, no boot.
static BENCH_IPC: Ipc = Ipc::new();

fn ipc_pingpong() -> ([u64; IPC_SAMPLES], bool) {
    let mut samples = [0u64; IPC_SAMPLES];
    let ipc = &BENCH_IPC;
    if ipc.register(1).is_err() || ipc.register(2).is_err() { return (samples, false); }
    // C27: a ida e volta de verdade: pedido pela ida (reserva o lugar) e resposta pela volta (usa a reserva)
    let req = match Message::new(1, 2, 0xA1, b"ping") { Ok(v) => v.on_lane(crate::ipc::messages::P_QUER_RESPOSTA as u8), Err(_) => return (samples, false) };
    let rsp = match Message::new(2, 1, 0xA2, b"pong") { Ok(v) => v.on_lane((crate::ipc::messages::P_VOLTA | crate::ipc::messages::P_RESPOSTA) as u8), Err(_) => return (samples, false) };
    // Warm-up curto para tirar a primeira falta fria do conjunto de amostras.
    for _ in 0..32 {
        if ipc.send_authorized(req, send_bit(2)).is_err() || ipc.receive(2).ok().flatten().is_none()
            || ipc.send_authorized(rsp, send_bit(1)).is_err() || ipc.receive(1).ok().flatten().is_none() {
            return (samples, false);
        }
    }
    for sample in samples.iter_mut() {
        let start = read_tsc();
        if ipc.send_authorized(req, send_bit(2)).is_err() { return (samples, false); }
        if ipc.receive(2).ok().flatten().is_none() { return (samples, false); }
        if ipc.send_authorized(rsp, send_bit(1)).is_err() { return (samples, false); }
        if ipc.receive(1).ok().flatten().is_none() { return (samples, false); }
        *sample = read_tsc().saturating_sub(start);
    }
    let _ = ipc.unregister(1);
    let _ = ipc.unregister(2);
    (samples, true)
}

fn scheduler_pick() -> ([u64; SCHED_SAMPLES], bool) {
    let mut samples = [0u64; SCHED_SAMPLES];
    let mut sched = Sched::new();
    if sched.add(1).is_none() || sched.add(2).is_none() { return (samples, false); }
    for sample in samples.iter_mut() {
        let start = read_tsc();
        let pick = sched.pick(0, |_| 0);
        *sample = read_tsc().saturating_sub(start);
        if !matches!(pick, Pick::Run(_)) { return (samples, false); }
    }
    (samples, true)
}

fn report_distribution(name: &str, values: &mut [u64], ok: bool) {
    if !ok || values.is_empty() { crate::kprintln!("[H1] metric={} status=UNAVAILABLE", name); return; }
    sort(values);
    let n = values.len();
    let median = values[n / 2];
    let p95 = values[((n - 1) * 95) / 100];
    let max = values[n - 1];
    crate::kprintln!("[H1] metric={} status=OK unit=cycles/op samples={} median={} p95={} max={}", name, n, median, p95, max);
}

/// Executado uma vez depois dos autotestes e antes da GUI. Nao altera politicas de memoria,
/// DMA, VT-d, drivers ou escalonamento. Benchmarks intrusivos ficam fora do caminho normal.
// C14: fora de linha — com LTO o quadro desta fase (dezenas de KiB) seria
// absorvido por `init::kernel_main`, que nunca retorna, e ficaria preso na pilha de boot.
#[inline(never)]
pub fn run_boot_baseline() {
    crate::kprintln!("[H1] BEGIN version=1 tsc_unit=cycles single_core=true");
    let (mut ipc, ipc_ok) = ipc_pingpong();
    report_distribution("ipc_broker_pingpong_2way", &mut ipc, ipc_ok);

    let (mut sched, sched_ok) = scheduler_pick();
    report_distribution("scheduler_pick_policy_only", &mut sched, sched_ok);

    let sc_count = SYSCALL_COUNT.load(Ordering::Relaxed);
    if sc_count == 0 {
        crate::kprintln!("[H1] metric=syscall_dispatch status=NO_SAMPLES note=nenhuma_syscall_direta_observada");
    } else {
        crate::kprintln!("[H1] metric=syscall_dispatch status=OK unit=cycles/call samples={} avg={} min={} max={} scope=rust_dispatch_only", sc_count,
            SYSCALL_TOTAL.load(Ordering::Relaxed) / sc_count,
            SYSCALL_MIN.load(Ordering::Relaxed), SYSCALL_MAX.load(Ordering::Relaxed));
    }

    let irq_n = IRQ_COUNT.load(Ordering::Relaxed);
    if irq_n == 0 {
        crate::kprintln!("[H1] metric=irq0_interval status=NO_SAMPLES note=sem_intervalos_irq0_durante_autotestes");
    } else {
        crate::kprintln!("[H1] metric=irq0_interval status=OK unit=cycles/interval samples={} avg={} min={} max={} scope=tick_interval_not_delivery_latency", irq_n,
            IRQ_TOTAL.load(Ordering::Relaxed) / irq_n,
            IRQ_MIN.load(Ordering::Relaxed), IRQ_MAX.load(Ordering::Relaxed));
    }

    let mem = KernelFrames::stats();
    crate::kprintln!("[H1] metric=kernel_frame_pool status=OK unit=pages capacity={} free={} allocated={} largest_free_run={} fragmentation_permille={}",
        mem.capacity, mem.free, mem.allocated, mem.largest_free_run, mem.fragmentation_permille);

    crate::kprintln!("[H1] metric=syscall_roundtrip status=NOT_MEASURED note=requires_ring3_tsc_wrapper");
    crate::kprintln!("[H1] metric=context_switch status=NOT_MEASURED note=scheduler_is_cooperative_no_preemptive_pair_benchmark");
    crate::kprintln!("[H1] metric=interrupt_delivery_latency status=NOT_MEASURED note=requires_independent_reference_clock_or_apic_measurement");
    crate::kprintln!("[H1] END report_schema=key_value_v1");
}
