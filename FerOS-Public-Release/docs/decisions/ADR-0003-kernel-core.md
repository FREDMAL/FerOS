# ADR-0003: Kernel Core Architecture

Status: Accepted as C3 foundation.

Decision:
- Keep CPU-specific privileged operations behind backend interfaces.
- Keep common memory/scheduler/IRQ metadata architecture-neutral.
- Use fixed-width integers for externally visible addresses and identifiers.
- Keep early frame allocator deliberately simple until memory-map and page-table
  requirements are specified for each target.

Rationale:
A shared kernel core must not assume a 64-bit pointer model. ARM32 has a 32-bit
address space and different exception/MMU/controller details from x86_64 and
AArch64. Those details stay in architecture/platform backends.
