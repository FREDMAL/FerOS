# FerOS C13.15 — Real Framebuffer Mapping

## Implementado
- x86_64 backend walks the active CR3 page-table hierarchy.
- Missing intermediate levels are allocated from a bounded, page-aligned static pool.
- Maps the complete framebuffer range as identity-mapped 4 KiB pages.
- Uses PWT+PCD (PAT index 3 under the architectural reset PAT layout) for UC memory type.
- Invalidates each virtual page after installing its PTE.
- Verifies the first and last framebuffer pages through the active page tables.
- Rejects non-canonical low-half addresses, unsupported page sizes, huge-page conflicts,
  conflicting existing mappings, address overflow, and pool exhaustion.

## Safety boundaries
- Runs only during early BSP initialization, before AP startup, while external interrupts
  remain disabled.
- The static page-table pool is part of kernel BSS and remains in the kernel-reserved range.
- Existing huge-page mappings are not split or rewritten; the operation fails safely.
- No pixels are written and the framebuffer aperture is not dereferenced after mapping.
- Unmapping and page-table reclamation are intentionally not implemented.

## Limits
- Mapping limited to 16,384 4 KiB pages (64 MiB).
- Static pool contains 40 pages, sized for the bounded mapping under four-level paging.
- This is an early-boot BSP-only mapper, not a general-purpose concurrent VM subsystem.
