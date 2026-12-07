# FerOS C5 — Kernel Heap & Virtual Memory

- [x] Buddy allocator metadata and split/coalesce logic.
- [x] Slab cache slot allocator.
- [x] Bounded VMA map with overlap validation.
- [x] Page-fault classification for demand-zero, demand-file and COW.
- [x] COW reference-count primitive.
- [x] TLB invalidation/shootdown contract.
- [x] Retained C4 PMM/VMM/heap/MMIO/DMA modules.
- [ ] Physical page ownership integrated with buddy allocator.
- [ ] Slab object storage, constructors/destructors and cache reclamation.
- [ ] VMA tree and per-process address-space integration.
- [ ] Real page-fault trap handlers for x86_64/AArch64/ARM32.
- [ ] Zero-page and file-backed demand paging.
- [ ] Actual COW page copy and PTE replacement.
- [ ] TLB invalidation and SMP shootdown implementation.
- [ ] Kernel GlobalAlloc and concurrent heap integration.
- [ ] QEMU and physical-device validation.

C5 adds reusable memory-management primitives and policies; it is not yet a
complete, hardware-operational virtual-memory subsystem.
