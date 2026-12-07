#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
r=Path(__file__).resolve().parents[2]
def has(p,*xs):
    s=(r/p).read_text()
    return all(x in s for x in xs)
k=(r/'kernel/src/runtime/mod.rs').read_text()
mk=(r/'Makefile').read_text()
checks=[
 ('bounded ticket queue',has('kernel/src/io/ata_requests.rs','DEFAULT_CAPACITY: usize = 16','pub fn submit','QueueError::Full')),
 ('nonblocking dequeue and poll',has('kernel/src/io/ata_requests.rs','pub fn try_take','pub fn poll')),
 ('completion validates issued state',has('kernel/src/io/ata_requests.rs','pub fn complete','self.entries[i].state != ISSUED')),
 ('queued cancellation only',has('kernel/src/io/ata_requests.rs','pub fn cancel','self.entries[i].state != QUEUED')),
 ('stable wait queue identifier',has('kernel/src/io/ata_requests.rs','pub const WAIT_QUEUE_ID')),
 ('queue module included',has('kernel/src/io/mod.rs','pub mod ata_requests;')),
 ('kernel owns bounded queue under BKL',has('kernel/src/runtime/mod.rs','AtaRequestQueue<16>')),
 ('disk calls receive tickets',has('kernel/src/runtime/mod.rs','.submit(op, lba)','.try_take()')),
 ('ATA IRQ state uses ticket identity',has('kernel/src/runtime/mod.rs','ATA_PIO.begin(ata_request)')),
 ('completion wakes queue waiters',has('kernel/src/runtime/mod.rs','sched.wake_queue(crate::io::ata_requests::WAIT_QUEUE_ID)')),
 ('legacy driver limitations documented',has('kernel/src/io/ata_requests.rs','backend Ring 3 e serial','chamada VFS cliente','ainda e sincrona')),
 ('contract wired into make', 'test-c3147-ata-request-queue.py' in mk),
]
for name,ok in checks: print(('PASS ' if ok else 'FAIL ')+name)
assert all(ok for _,ok in checks)
print(f'{len(checks)}/{len(checks)} checks passed')
