#!/usr/bin/env python3
"""C3.133: 32 processadores, 32 GiB e relogio sob demanda (TSC-deadline, sem tique fixo)."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'
smp = (K / 'sched/smp.rs').read_text(); fr = (K / 'mem/frames.rs').read_text(); hw = (K / 'arch/x86_64/smp_hw.rs').read_text()
kern = (K / 'runtime/mod.rs').read_text(); main = (K / 'init/mod.rs').read_text(); mk = (ROOT / 'Makefile').read_text()
irq = kern[kern.index('pub extern "C" fn exception_dispatch'):]
checks = {
    'ate 32 processadores (mascaras u32 cabem exato)': 'pub const MAX_CPUS: usize = 32;' in smp,
    'ate 32 GiB de RAM no pool (mapa de bits de 1 MiB)': 'pub const MAX_FRAMES: usize = 8 << 20;' in fr,
    'fer.smp aceita 12/16/24/32': '"fer.smp=32"' in smp,
    'TSC calibrado ja na APIC do BSP (mesmo com 1 processador)': 'match calibrate()' in hw and 'TIMER_COUNT.store(c' in hw,
    'deteccao de TSC-deadline e TSC invariante pela CPUID': 'pub fn tsc_deadline_caps()' in hw and '0x8000_0007' in hw,
    'relogio pelo TSC quando sob demanda': 'if crate::arch::x86_64::smp_hw::tickless() { crate::arch::x86_64::smp_hw::now_ms_tsc() }' in kern,
    'disparo unico por processador (MSR 0x6E0) e PIT mascarado': 'MSR_TSC_DEADLINE: u32 = 0x6E0' in hw and 'arch::outb(0x21, arch::inb(0x21) | 1)' in hw,
    'sem TSC-deadline: timer da APIC em disparo unico (fer.tickless=1)': 'TICK_MODE.store(if dl { 1 } else { 2 }' in hw,
    'proximo evento: quantum, watchdog, dorminhoco, conferencia do BSP': 'fn arm_timer()' in kern and 'QUANTUM_END[me]' in kern and 'NEXT_WAKE_IA_MS.load' in kern,
    'arma antes de cada hlt, de cada entrada em Ring 3 e no fim do tratador': kern.count('arm_timer();') >= 5,
    'quantum por instante no modo sob demanda': 'ticks() >= QUANTUM_END[me].load(Ordering::Relaxed)' in irq,
    'qualquer processador confere os despertares sem o PIT': 'if v == WATCHDOG_VECTOR as usize || tickless {' in irq,
    'diagnostico: modo do relogio, disparos e maior atraso': 'maior atraso {} ms' in kern and 'pub fn note_fire()' in hw,
    'liga no boot depois da calibracao; fer.tickless=0 desliga': 'runtime::init_tickless(mb)' in main and 'fer.tickless=0' in kern,
    'contrato ligado ao make test-c3-contracts': 'test-c3133-tetos-relogio.py' in mk,
}
for n, ok in checks.items(): print(('ok   - ' if ok else 'FAIL - ') + n)
assert all(checks.values()); print(f'C3.133: {len(checks)} contratos ok')
