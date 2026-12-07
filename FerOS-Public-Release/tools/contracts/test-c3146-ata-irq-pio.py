#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
r=Path(__file__).resolve().parents[2]
def has(p,*xs):
    s=(r/p).read_text()
    return all(x in s for x in xs)
k=(r/'kernel/src/runtime/mod.rs').read_text()
checks=[
 ('state machine phases',has('kernel/src/io/ata_pio.rs','const COMMAND: u8 = 1;','const INTERRUPTED: u8 = 2;','pub fn on_irq14')),
 ('overlap protection',has('kernel/src/io/ata_pio.rs','compare_exchange(IDLE, PREPARING, Ordering::AcqRel')),
 ('poll fallback',has('kernel/src/io/ata_pio.rs','finish_polled')),
 ('IRQ14/15 IDT vectors',has('kernel/src/arch/x86_64/cpu.rs','0x2e, 0x2f')),
 ('PIC enables IRQ14 cascade',has('kernel/src/arch/x86_64/cpu.rs','outb(0x21, 0xFA); outb(0xA1, 0xBF);')),
 ('PIC slave/master EOI',has('kernel/src/arch/x86_64/cpu.rs','eoi_ata_slave')),
 ('IRQ14 dispatcher publishes completion',has('kernel/src/runtime/mod.rs','crate::io::ata_pio::ATA_PIO.on_irq14()','IRQ_COMPLETIONS.publish(crate::io::ata_pio::IRQ_PRIMARY')),
 ('request arms and closes state machine',has('kernel/src/runtime/mod.rs','ATA_PIO.begin(ata_request)','ATA_PIO.finish(true)','ATA_PIO.abort(ata_request)')),
 ('ATA IRQ does not hijack MSI waiter','if v == crate::io::ata_pio::IRQ_PRIMARY as usize' in k and 'IRQ_WAKE.store(true' not in k.split('if v == crate::io::ata_pio::IRQ_PRIMARY as usize',1)[1].split('if v == crate::io::ata_pio::IRQ_SECONDARY as usize',1)[0]),
 ('assembly IRQ stubs',has('kernel/src/arch/x86_64/trap.S','ISR_NOERR 46','ISR_NOERR 47','isr46','isr47')),
 ('scope documented honestly',has('docs/legacy/kernel/ARCHITECTURE-C3.md','transferencia PIO continuam no servico Ring 3')),
]
for name,ok in checks:
    print(('PASS ' if ok else 'FAIL ')+name)
assert all(ok for _,ok in checks)
print(f'{len(checks)}/{len(checks)} checks passed')
