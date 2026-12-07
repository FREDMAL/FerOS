#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
r=Path(__file__).resolve().parents[2]
def has(p,*xs):
    s=(r/p).read_text()
    return all(x in s for x in xs)
k=(r/'kernel/src/runtime/mod.rs').read_text()
d=(r/'system/drivers/storage/disk-svc/src/main.rs').read_text()
m=(r/'Makefile').read_text()
checks=[
 ('driver-only IRQ wait syscall',has('kernel/src/runtime/mod.rs','f.rax == crate::syscall::SYS_DRV_IRQ_WAIT','slot != DRV_SLOT')),
 ('saved Ring 3 context returns through dedicated raw code',has('kernel/src/runtime/mod.rs','UserCtx::resume_after_syscall(f, arch::syscall_user_rsp(), 0)','resume_kernel(RAW_DRV_IRQ_WAIT)')),
 ('kernel waits with halt rather than ATA status polling',has('kernel/src/runtime/mod.rs','fn drv_wait_for_irq','arch::idle_once()','ATA_PIO.irq_pending(request_id)')),
 ('resumes the exact driver context and sets syscall result',has('kernel/src/runtime/mod.rs','driver.ctx.rax = if irq_ok { 1 } else { (-110i64) as u64 }','raw = drv_enter()')),
 ('IRQ state validates ticket and supports rearm',has('kernel/src/io/ata_pio.rs','pub fn prepare_irq_wait','pub fn acknowledge_irq','pub fn irq_pending','pub fn abort')),
 ('stale ticket cannot acknowledge',has('kernel/src/io/ata_pio.rs','self.request.load(Ordering::Acquire) == request_id')),
 ('timeout kills driver to avoid late IRQ reuse',has('kernel/src/runtime/mod.rs','timeout aguardando IRQ14 ATA')),
 ('disk service waits for IRQ before read transfer',has('system/drivers/storage/disk-svc/src/main.rs','outb(COMMAND, 0x20);\n    wait_irq()?;\n    check_irq_status(true)?;')),
 # C15: PIO data-out nao gera IRQ antes do primeiro bloco (so DRQ): espera DRQ, IRQ por setor e IRQ do FLUSH
 # C17: o FLUSH virou funcao propria (flush_cache, tambem usada pelo pedido FLUSH separado): mesma ordem DRQ -> IRQ do setor -> IRQ do FLUSH
 ('disk service polls DRQ before write data, then waits IRQ for sector and flush',has('system/drivers/storage/disk-svc/src/main.rs','outb(COMMAND, 0x30);','wait_drq()?;\n    if sys::io_outs(DATA, data)','wait_irq()?;                 // conclusao da transferencia do setor\n    check_irq_status(false)?;','outb(COMMAND, 0xE7);\n    wait_irq()?;\n    check_irq_status(false)')),
 ('device IRQ enabled after IDENTIFY',has('system/drivers/storage/disk-svc/src/main.rs','outb(CONTROL, 0x02)','outb(CONTROL, 0x00)','inb(CONTROL)')),
 ('raw return code remains outside fault range',has('kernel/src/proc/task.rs','RAW_DRV_IRQ_WAIT: i64 = -8','RAW_DRV_IRQ_WAIT];')),
 ('runtime ABI exposes syscall 57',has('kernel/src/syscall/mod.rs','SYS_DRV_IRQ_WAIT: u64 = 57') and has('system/runtime/fer-rt/src/abi.rs','SYS_DRV_IRQ_WAIT: u64 = 57') and has('system/runtime/fer-rt/src/sys.rs','pub fn drv_irq_wait()')),
 ('architecture limitation and timeout documented',has('docs/legacy/kernel/ARCHITECTURE-C3.md','C3.148','mantém o BKL durante','IDENTIFY')),
 ('contract wired into make', 'test-c3148-ata-irq-resumable-context.py' in m),
]
for name,ok in checks: print(('PASS ' if ok else 'FAIL ')+name)
assert all(ok for _,ok in checks)
print(f'{len(checks)}/{len(checks)} checks passed')
