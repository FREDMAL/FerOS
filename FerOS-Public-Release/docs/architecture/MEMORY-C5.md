# Kernel Heap & Virtual Memory — C5

## Implemented in C5
- Buddy allocator over a caller-provided contiguous frame range and metadata.
- Fixed-size slab cache metadata with allocation/free of slot indices.
- Bounded VMA map with sorted insertion, overlap checks, lookup and removal.
- Page-fault policy classifier for demand-zero, demand-file, COW and violations.
- Copy-on-write page reference-count primitive.
- TLB invalidation/shootdown interface and CPU-mask validation.
- Retains C4 PMM, VMM request validation, bump heap, MMIO and DMA validation.

## Deliberate limitations
- Buddy allocator currently models a single contiguous frame arena; firmware
  memory map ingestion, sparse physical regions, zones and reserved holes are
  not implemented.
- SlabCache manages slot metadata only; it does not initialize object memory,
  run destructors or provide pointers.
- VMA map is bounded caller-owned storage, not a balanced tree or concurrent map.
- Fault handling classifies policy only. No architecture trap handler, zero-page
  mapping, file pager, physical page copy or PTE update is performed.
- COW refcounts are standalone bookkeeping; they are not yet tied to physical
  page ownership or atomic cross-core references.
- TLB shootdown is an interface only; no IPI, local invalidation instruction
  or completion barrier is implemented.
- The C4 bump heap remains a bootstrap primitive; no global allocator integration
  or general-purpose free/coalescing heap is provided in this stage.
