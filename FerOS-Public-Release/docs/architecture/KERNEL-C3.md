# Kernel Core Architecture — C3

## C3 scope
C3 creates architecture-neutral kernel contracts and small, testable mechanisms:
- CPU architecture trait and backend boundaries.
- Physical/virtual address wrappers.
- Early sequential frame allocator.
- Address-space layout descriptor.
- Thread metadata and scheduler policy identifiers.
- Interrupt-controller interface.
- Fixed-size diagnostic ring buffer.
- Kernel IPC integration boundary.

## Explicitly not implemented
C3 does not yet provide:
- Boot entry or linker scripts.
- GDT/IDT, exception vectors or trap handlers.
- APIC/GIC controller implementations.
- Real page tables or MMU enablement.
- Heap allocator, buddy allocator, VMA or page fault handler.
- Runnable task queues, preemption, timer tick or context switch.
- Syscall entry/return paths.
- SMP synchronization or lock-free logging.

These are separate, testable follow-on stages. The presence of an architecture
module does not mean that hardware support is complete.
