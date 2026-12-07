# C3.147 — ATA IRQ-driven request queue groundwork

C3.147 adds a bounded, ticketed ATA request queue (`Io/ata_requests.rs`). Requests
are submitted without allocation, consumed FIFO, completed exactly once, polled
without blocking, and cancellable only before issue. Invalid tickets, duplicate
completion, and queue overflow are rejected. The queue exposes `WAIT_QUEUE_ID`
for scheduler waiters and the kernel wakes that queue when a disk transaction
completes.

The existing `drv_call` path now obtains a queue ticket and uses it as the ATA
IRQ completion identity. This prevents the ATA state machine and the request
tracker from referring to different request IDs.

## Explicit limitation

This is not yet fully IRQ-driven asynchronous PIO. `disk-svc` still polls ATA
BSY/DRQ and the Ring 3 driver service is entered synchronously. The queue is
currently consumed serially by `drv_call`; there is not yet a public submit/poll
syscall, a resumable driver context, or a scheduler-blocked caller that resumes
on the ATA IRQ. The wait-queue wakeup is groundwork for that integration, not
proof that an ATA caller sleeps today. IRQ14 still records completion through
the C3.146 mailbox path.

Validation in this package is static unless a host Rust toolchain is available;
`make iso` and QEMU hardware validation remain required.
