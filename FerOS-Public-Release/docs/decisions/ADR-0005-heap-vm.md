# ADR-0005: Kernel Heap & Virtual Memory

Status: C5 baseline.

- Buddy and slab metadata are supplied by the caller to avoid bootstrapping
  themselves through an allocator they are meant to provide.
- VMA storage is bounded and caller-owned until process/address-space lifetime
  and locking rules are established.
- Page faults are classified in common code; trap decoding remains architecture
  specific.
- COW and TLB APIs are explicit contracts; hardware and cross-CPU synchronization
  must be implemented before enabling them in production.
