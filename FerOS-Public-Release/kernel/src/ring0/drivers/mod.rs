//! Drivers nativos privilegiados (Ring 0).
//!
//! O kernel antigo mantem o controlador de framebuffer e o caminho de storage
//! no subsistema kernel/storage. Estes adaptadores expoem diagnosticos sem
//! iniciar hardware duas vezes nem contornar as politicas ja existentes.

pub mod storage_core;
pub mod gpu_core;

/// Inicializa os adaptadores logicos. O hardware e inicializado pelo bootstrap legado.
pub fn init() {
    #[cfg(target_os = "none")]
    {
        storage_core::init();
        gpu_core::init();
    }
}
