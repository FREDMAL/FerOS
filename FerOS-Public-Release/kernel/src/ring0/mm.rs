//! Fachada Ring 0 para o gerenciador de memoria do kernel legado.
//!
//! O kernel antigo ja implementa pool de frames, CR3 por processo, tabelas x86_64
//! de quatro niveis, W^X, NX, U/S e mapeamentos MMIO/framebuffer. Mantemos essas
//! rotinas como fonte unica da verdade para nao duplicar o allocator.

pub use crate::mem::kernel_space::KernelFrames;
pub use crate::mem::paging::{
    MapError, Perm, PhysMem, Translation, PAGE_SIZE, HUGE_2M,
    translate, map_4k, unmap_4k, set_perm_4k,
};
pub use crate::proc::task::{build_address_space, build_image_space};

/// Confirma o conjunto de protecoes implementado pela camada de paging.
pub const MEMORY_POLICY: &str = "4-level paging; per-process CR3; W^X; NX; U/S";
