#!/usr/bin/env python3
"""C3.129: o kernel nos 4 threads (SMP com trava global do kernel).

Contratos de texto. A logica pura (MADT, pagina do trampolim, trava recursiva com 4 threads, escalonador com
"rodando") e testada em `cargo test` no kernel; a partida real dos processadores e conferida por `make test-qemu`
(boot4: QEMU com 4 processadores). No Surface Go, a serial deve mostrar `[SMP] 4 de 4 processador(es) trabalhando`.
"""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'
smp = (K / 'sched/smp.rs').read_text()
hw = (K / 'arch/x86_64/smp_hw.rs').read_text()
ap = (K / 'arch/x86_64/ap_boot.S').read_text()
trap = (K / 'arch/x86_64/trap.S').read_text()
arch = (K / 'arch/x86_64/cpu.rs').read_text()
kern = (K / 'runtime/mod.rs').read_text()
sched = (K / 'sched/engine.rs').read_text()
main = (K / 'init/mod.rs').read_text()
boot = (K / '../../boot/x86_64/src/boot.S').read_text()
grub = (ROOT / 'boot/x86_64/grub/grub.cfg').read_text()
qemu = (ROOT / 'tools/qemu/test-qemu.sh').read_text()
mk = (ROOT / 'Makefile').read_text()

irq = kern[kern.index('pub extern "C" fn exception_dispatch'):]
irq = irq[:irq.index('let name = arch::EXCEPTION_NAMES')]

checks = {
    # descoberta e partida
    'MADT lida (LAPIC, x2APIC, override) com soma conferida': 'pub fn parse_madt' in smp and '9 if l >= 16' in smp and '5 if l >= 12' in smp and 'wrapping_add' in smp,
    'so processadores habilitados, sem repeticao, com teto (C3.133: 32)': 'flags & 1 == 0' in smp and 'm.ids[..m.n].contains(&id)' in smp and 'pub const MAX_CPUS: usize = 32;' in smp,
    'trampolim em RAM livre abaixo de 1 MiB, fora das reservas': 'pub fn pick_trampoline' in smp and 'while p < 0x9F000' in smp and 'efi_runtime_regions(info, &mut res[2 + nm..])' in kern,
    'trampolim: real -> protegido -> longo -> CR3 do kernel': '.code16' in ap and '.code32' in ap and '.code64' in ap and 'movq KERNEL_CR3(%rip), %rax' in ap and 'call ap_rust_main' in ap,
    'trampolim usa o mapa provisorio do boot (sem NX, abaixo de 4 GiB)': '.global pml4_table' in boot and 'cr3 >= (1 << 32)' in hw,
    'INIT-SIPI-SIPI com atrasos medidos pelo TSC calibrado no PIT': 'send_ipi(id, 0x4500)' in hw and 'send_ipi(id, 0x4600 | vector)' in hw and 'udelay(10_000)' in hw and 'fn calibrate()' in hw,
    'AP que nao responde nao arrisca o proximo (pilha errada)': 'parando a partida aqui' in hw,
    'APIC no modo que o firmware deixou (xAPIC MMIO ou x2APIC MSR)': 'MODE_X2APIC' in hw and ('map_kernel_rw_2m' in hw or 'map_kernel_mmio_2m_force' in hw) and '0x800 + (reg >> 4)' in hw,  # C22.9: a forma que refaz sem cache
    'LINT0 ExtINT so no BSP (o PIT continua pelo PIC)': 'wr(R_LINT0, 0x700)' in hw and 'wr(R_LINT0, 0x1_0000)' in hw,
    'AP copia CR0/CR4/EFER/PAT do BSP': 'arch::write_control(CONTROL)' in hw and 'pub unsafe fn read_control()' in arch,
    'timer da APIC por AP (100 Hz, periodico)': 'wr(R_LVT_TIMER, (1 << 17) | VEC_TIMER as u32)' in hw and 'lapic_initial_count' in hw,
    # estado por processador
    'GDT, TSS e IST1 por processador': 'static mut TSSS: [Tss; crate::sched::smp::MAX_CPUS]' in arch and 'static mut GDTS' in arch and 'AP_IST1_STACKS' in arch,
    'pilhas dos APs com pagina de guarda': 'AP_STACKS[k]' in arch and '2 * (crate::sched::smp::MAX_CPUS - 1)' in (K / 'mem/kernel_space.rs').read_text(),
    'SYSCALL acha a pilha por GS (SWAPGS), sem variaveis globais': 'swapgs' in trap and 'movq %gs:8, %rsp' in trap and 'SYSCALL_KERNEL_RSP(%rip)' not in trap,
    'interrupcao/excecao vinda do Ring 3 faz SWAPGS na entrada e na saida': 'testb $3, 24(%rsp)' in trap and 'testb $3, 8(%rsp)' in trap,
    'entrada em Ring 3 faz SWAPGS antes do iretq': trap.count('swapgs') >= 6,
    'CUR, prazo, syscall adiada e quantum por processador': 'static CUR: PerCpu<usize>' in kern and 'static DEADLINE: PerCpu<u64>' in kern and 'static PENDING_FS: PerCpu' in kern and 'IRQ_STATES[arch::cpu()]' in kern,
    'relogio do PIT atomico (so o BSP conta)': 'static TICKS: AtomicU64' in kern and 'TICKS.fetch_add(1, Ordering::Relaxed)' in irq,
    # trava global
    'trava global recursiva com fila (ticket)': 'pub struct BigLock' in smp and 'serving' in smp and 'big_lock_excludes_four_threads_hammering_a_counter' in smp,
    'BSP pega a trava no boot': 'smp::BKL.acquire(0);' in main,
    'Ring 3 roda sem a trava; a volta acerta a profundidade': 'BKL.release_all(me)' in arch and 'BKL.restore(me, d)' in arch,
    'worker de disco libera BKL durante Ring 3 e espera IRQ': 'let lock_depth = BKL.release_all(me);' in kern and 'BKL.restore(me, lock_depth);' in kern and 'let wait_depth = BKL.release_all(cpu);' in kern and 'BKL.restore(cpu, wait_depth);' in kern,
    'syscall pega a trava na entrada e solta na volta': 'BKL.acquire(me);' in kern and 'syscall_inner(f);' in kern and 'BKL.release(me);' in kern,
    'espera pela trava nao conta no watchdog': 'let waited = ticks().wrapping_sub(t0);' in kern,
    'timer so preempta/mata com try_acquire (nunca gira com IF=0 no tick)': irq.count('BKL.try_acquire(me)') >= 3 and 'BKL.acquire(' not in irq.split('// Falta de verdade')[0],
    'falta vinda do Ring 3 pega a trava antes de matar': '// Falta de verdade' in irq and 'BKL.acquire(arch::cpu());' in irq,
    # escalonador
    'um processo nunca roda em dois processadores': 'pub fn start(&mut self, i: usize)' in sched and ('if self.is_running(i) { continue; }' in sched or 'self.is_running(i) || self.priority[i] != level' in sched or 'if mine != (pass == 0) || self.is_running(i)' in sched),  # C3.135: filas por processador
    'alguem rodando/ready remoto/espera externa/slot pausado = Idle, nao deadlock': 'if sleeping || remote_ready || external_waiting || self.any_running() || paused_waiting { Pick::Idle }' in sched,
    'grupo compartilhado e laco por processador': 'static GROUP: Global<Group>' in kern and 'fn group_step() -> Step' in kern and 'pub fn ap_main(cpu: usize) -> !' in kern,
    'morte de quem roda em outro processador e adiada (KILL_REQ)': 'static KILL_REQ' in kern and ('KILL_REQ[j].store(ORPHAN_VECTOR' in kern or 'KILL_REQ[m].store(THREAD_KILL_VECTOR' in kern) and 'KILL_REQ[slot].load(Ordering::Acquire)' in irq,  # C3.134: o orfao morre como processo (process_die), threads junto
    'ocioso dorme no hlt sem a trava; "acorde" por IPI': 'fn idle_wait()' in kern and 'pub fn kick_idle()' in hw and 'crate::arch::x86_64::smp_hw::kick_idle();' in kern,
    'panico para os outros processadores': 'halt_others()' in main and 'crate::arch::x86_64::smp_hw::halt_others();' in kern,
    # diagnostico e saida de emergencia
    'serial mostra os processadores e o paralelismo': '[SMP] {} de {} processador(es) trabalhando' in kern and 'entradas em Ring 3 por processador' in kern,
    'fer.smp=0 volta a 1 processador e ha entrada no GRUB': 'cpus_wanted' in kern and 'fer.smp=0' in grub,
    'make test-qemu boota com 4 processadores': 'run_boot boot4 max 4' in qemu,
    'contrato ligado ao make test-c3-contracts': 'test-c3129-smp.py' in mk,
}

for name, ok in checks.items():
    print(('ok   - ' if ok else 'FAIL - ') + name)
assert all(checks.values())
print(f'C3.129 SMP: {len(checks)} contratos ok')
