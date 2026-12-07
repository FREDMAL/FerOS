# FerOS C3 — Kernel Core Architecture

- [x] Architecture trait and explicit x86_64/AArch64/ARM32 backend boundaries.
- [x] Fixed-width physical and virtual address wrappers.
- [x] Early sequential frame allocator.
- [x] Address-space layout descriptor.
- [x] Thread metadata and scheduler policy identifiers.
- [x] Interrupt-controller interface.
- [x] Fixed-size diagnostics ring buffer.
- [x] Kernel IPC integration boundary.
- [ ] Hardware boot and linker scripts.
- [ ] Real MMU/page-table backends.
- [ ] Interrupt controller implementations.
- [ ] Scheduler queues and context switching.
- [ ] Syscall entry/exit.
- [ ] QEMU and physical hardware validation.

C3 is a kernel architecture foundation, not a bootable kernel release.
