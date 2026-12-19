#!/usr/bin/env python3
"""C3.130: relogio de 1 ms, despertar na hora certa e a GPU avisando por interrupcao (MSI).

Contratos de texto. A logica pura (MSI, Sched::next_wake/wake_now, quantum) tem testes no `cargo test` do kernel; a
interrupcao do VDBox tem teste no VDBox simulado do fermedia; `make test-qemu` (boot4) prova a MSI de ponta a ponta com
o dispositivo `edu` do QEMU e o relogio a 1000 Hz. No Surface Go: Monitor com video 1080p.
"""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'
U = ROOT 
kern = (K / 'runtime/mod.rs').read_text()
sched = (K / 'sched/engine.rs').read_text()
smp_hw = (K / 'arch/x86_64/smp_hw.rs').read_text()
msi = (K / 'arch/x86_64/msi.rs').read_text()
sysc = (K / 'syscall/mod.rs').read_text()
trap = (K / 'arch/x86_64/trap.S').read_text()
arch = (K / 'arch/x86_64/cpu.rs').read_text()
gen9 = (U / 'system/runtime/media/fermedia/src/gen9/mod.rs').read_text()
fake = (U / 'system/runtime/media/fermedia/src/gen9/fake.rs').read_text()
media = (U / 'system/services/media-svc/src/main.rs').read_text()
gui = (U / 'apps/shell/src/main.rs').read_text()
abi = (U / 'system/runtime/fer-rt/src/abi.rs').read_text()
nsys = (U / 'system/runtime/fer-rt/src/sys.rs').read_text()
qemu = (ROOT / 'tools/qemu/test-qemu.sh').read_text()
mk = (ROOT / 'Makefile').read_text()

irq = kern[kern.index('pub extern "C" fn exception_dispatch'):]

checks = {
    # 1. relogio
    'relogio do kernel a 1000 Hz': 'pub const TIMER_HZ: u32 = 1000;' in kern,
    'quantum continua 20 ms (20 ticks)': 'pub const DEFAULT_QUANTUM_TICKS: u8 = 20;' in sched,
    'calibracao do timer da APIC em ~30 ms de ticks, divisor 1': 'TIMER_HZ as u64 * 30 / 1000' in smp_hw and 'wr(R_TIMER_DIV, 0xB)' in smp_hw,
    'GUI com video tocando dorme 3 ms (nao mais 10..20)': 'else if video_playing && !shell.video_hidden() { 3 }' in gui and 'let video_playing = shell.video_clock().is_some();' in gui,
    # C22.1: o painel e lido pelo input-svc (anel compartilhado); parada, a GUI acorda a cada 16 ms (menos calor)
    'GUI parada com toque: 8 ms (leitura I2C nao come o processador)': 'else if touch.is_some() { 8 }' in gui or 'else if touch.is_some() { 16 }' in gui
        # C22.7: 16 ms, ou 33 ms sem ninguem digitando, com a porta em que o input-svc acorda a GUI quando o dedo encosta
        or 'else if touch.is_some() { if quiet { 33 } else { 16 } }' in gui,
    # 2. despertar
    'proximo despertar publicado sem trava para o tick': 'static NEXT_WAKE_MS: AtomicU64' in kern and 'fn publish_next_wake()' in kern and 'pub fn next_wake(&self) -> u64' in sched,
    'tick do PIT acorda um ocioso quando o dorminhoco vence': 'now_ms() >= NEXT_WAKE_MS.load(Ordering::Acquire)' in irq and 'crate::arch::x86_64::smp_hw::wake_for_timer();' in irq,
    'ocioso nao pega a trava a cada tick (so acordado de proposito)': 'if crate::arch::x86_64::smp_hw::take_kicked(me) { break; }' in kern and 'static KICKED' in smp_hw,
    'AP desliga o timer ocioso e religa rodando processo': 'crate::arch::x86_64::smp_hw::ap_timer(false);' in kern and 'crate::arch::x86_64::smp_hw::ap_timer(true);' in kern and 'pub fn ap_timer(on: bool)' in smp_hw,
    'fim do grupo acorda o BSP na hora': 'if g.sched.all_finished() { crate::arch::x86_64::smp_hw::kick_idle(); }' in kern,
    # 4. espera da GPU
    'sleep_ms(0) sem ninguem esperando volta na hora (sem passar pelo escalonador)': 'SysResult::Sleep(0) if slot < MAX_PROCS' in kern and ('watchdog_deadline(ticks(), proc.watchdog_ticks, 0)' in kern or 'watchdog_deadline(ticks(), (*me).watchdog_ticks, 0)' in kern),  # C3.134: watchdog e da thread que chamou
    'MSI: capability, mensagem para a APIC, INTx desligado': 'pub fn find_cap' in msi and '0xFEE0_0000 | (apic_id << 12)' in msi and '(1 << 10)' in msi,
    'vetor 0xE0 na IDT (stub proprio)': 'pub const VEC_DEVICE: u8 = 0xE0;' in msi and 'ISR_NOERR 224' in trap and 'crate::arch::x86_64::msi::VEC_DEVICE,' in arch and '0x2e' in arch and '0x2f' in arch,
    'tratador da MSI so mexe em atomicos e faz EOI': 'if v == crate::arch::x86_64::msi::VEC_DEVICE as usize' in irq and 'IRQ_PENDING.store(true' in irq,
    'APIC local liga mesmo com 1 processador': 'if crate::arch::x86_64::smp_hw::init_lapic() { msi_selftest(); }' in kern and 'pub unsafe fn init_lapic() -> bool' in smp_hw,
    'syscalls irq_attach/irq_wait com CAP_PCI+CAP_DMA e prazo com teto': 'pub const SYS_IRQ_ATTACH: u64 = 52;' in sysc and 'pub const SYS_IRQ_WAIT: u64 = 53;' in sysc and 'MAX_IRQ_WAIT_MS: u64 = 1000' in sysc,
    'irq_attach so placa de video Intel e um dono por vez': 'vendor != 0x8086 || class != 0x03' in kern and '// EBUSY' in kern,
    'irq_wait dorme e a interrupcao acorda com RAX = 1': 'g.sched.wake_now(s)' in kern and 'p.ctx.rax = 1;' in kern and 'pub fn wake_now(&mut self, i: usize)' in sched,
    'MSI so com bus-master ligado (a mensagem e uma escrita do dispositivo)': 'cfg_read(bdf, 0x04) & 4 == 0' in kern and '| 6); // memoria + bus-master' in kern,
    'dono morreu: MSI desligada no reap': 'crate::arch::x86_64::msi::disable(&mut KernelDevices, bdf);' in kern,
    'autoteste da MSI no QEMU (edu)': 'unsafe fn msi_selftest()' in kern and '0x11E8' in kern,
    'nxrt expoe irq_attach/irq_wait': 'SYS_IRQ_ATTACH: u64 = 52' in abi and 'pub fn irq_wait(ms: u64)' in nsys,
    'VDBox: MI_USER_INTERRUPT depois da cerca do anel': 'c.push(cmd::MI_USER_INTERRUPT);' in gen9,
    'VDBox: liga, reconhece e desliga a interrupcao de usuario do VCS1': 'pub fn user_irq_enable' in gen9 and 'pub fn user_irq_ack' in gen9 and 'GEN8_GT_IIR1: usize = 0x44318' in gen9,
    'espera da cerca dorme na interrupcao (2 ms se nao vier)': 'p.wait_irq(2);' in gen9 and 'fn wait_irq(&mut self, _ms: u64) -> bool { self.pause(); false }' in gen9,
    'VDBox simulado acende o IIR (teste)': 'pub user_irqs: u32' in fake,
    'media-svc liga a MSI e volta a consultar se ela travar': 'sys::irq_attach(bdf) == 0' in media and 'fn irq_storm_guard' in media and 'irq=0' in media,
    'media-svc espera a GPU dormindo': 'if waiting_gpu { svc.wait_gpu(); continue; }' in media,
    'make test-qemu confere 1000 Hz e a MSI': 'run_boot boot4 max 4 edu' in qemu and 'PIT a 1000 Hz' in qemu,
    'contrato ligado ao make test-c3-contracts': 'test-c3130-relogio-irq.py' in mk,
}

for name, ok in checks.items():
    print(('ok   - ' if ok else 'FAIL - ') + name)
assert all(checks.values())
print(f'C3.130 relogio + IRQ: {len(checks)} contratos ok')
