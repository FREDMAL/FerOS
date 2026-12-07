#!/usr/bin/env python3
"""C3.149: contratos da fila VFS assíncrona e da regressão de livelock IPC."""
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
r = Path(__file__).resolve().parents[2]
q = (r / 'kernel/src/fs/vfs/async_io.rs').read_text()
vfs = (r / 'kernel/src/fs/vfs/mod.rs').read_text()
k = (r / 'kernel/src/runtime/mod.rs').read_text()
s = (r / 'kernel/src/sched/engine.rs').read_text()
doc = (r / 'docs/legacy/kernel/ARCHITECTURE-C3.md').read_text()
checks = [
    ('VFS async queue is exported', 'pub mod async_io;' in vfs),
    ('bounded fixed queue with 16 slots', 'pub const CAPACITY: usize = 16' in q and 'entries: [Entry; N]' in q),
    ('ticketed client requests carry op/LBA and kernel-owned sector buffer', 'pub struct VfsIoRequest' in q and 'pub client: u32' in q and 'pub data: [u8; SECTOR_SIZE]' in q),
    ('nonblocking submit/take/complete/poll/cancel API', all(f'pub fn {x}' in q for x in ('submit','try_take','try_take_ticket','complete','poll','cancel'))),
    ('read data is published only after successful completion', 'self.entries[i].request.op == VfsIoOp::Read && status == 0' in q),
    ('queue has independent-client, capacity and cancellation tests', all(x in q for x in ('c3149_independent_clients','c3149_queue_is_bounded','c3149_cancelled_fifo_entries','c3149_ticket_take_never_consumes'))),
    ('RemoteDisk path submits and consumes VFS tickets', 'VFS_IO_REQUESTS.get()' in k and '.submit(client, io_op, lba' in k and '.try_take_ticket(vfs_ticket)' in k and '.complete(vfs_ticket' in k and '.poll(vfs_ticket' in k),
    # C22: os dados vao do buffer do KERNEL (`DrvIo`: a fatia do NextFS ou a copia que a syscall ja fez) direto para o
    # buffer do driver, ate 8 KiB por ida; o kernel continua copiando (nunca entrega um ponteiro de quem chamou ao driver)
    ('queued write payload, not caller pointer, feeds disk driver', 'Some(&vfs_request.data)' in k or ('enum DrvIo' in k and 'UserMem::write(&mut user, buf + wire::DATA_OFFSET, io.data())' in k)),
    ('VFS I/O wait queue is woken on completion', 'wake_queue(crate::fs::vfs::async_io::WAIT_QUEUE_ID)' in k),
    ('IPC wake no longer resets livelock budget', 'g.sched.progress_epoch()' in k and 'if g.sched.woke' not in k),
    ('scheduler distinguishes IPC wake from timed/external progress', 'progress_epoch: u64' in s and 'c3149_ipc_wake_does_not_count_as_external_progress' in s and 'c3149_timer_and_io_wake_count_as_progress' in s),
    ('the infinite ping-pong selftest remains enabled', 'ping-pong infinito => teto de trocas de contexto encerra o grupo' in (r/'kernel/src/diag/selftest.rs').read_text()),
    ('C3.150 worker supersedes the original synchronous limitation', 'C3.150' in doc and 'VfsWorkQueue' in doc and 'a BKL é liberada' in doc),
]
for name, ok in checks:
    print(('PASS ' if ok else 'FAIL ') + name)
assert all(ok for _, ok in checks)
print(f'{len(checks)}/{len(checks)} checks passed')
