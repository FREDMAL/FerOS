//! Organizacao Ring 0 do Fer.
//!
//! Esta camada e uma fachada de integracao: os subsistemas reais continuam nos
//! modulos legados, evitando duplicacao de memoria, escalonador ou syscall ABI.

pub mod sched;
pub mod mm;
pub mod syscall;
pub mod drivers;

/// Inicializa apenas adaptadores que nao assumem propriedade do hardware.
/// Os controladores reais continuam inicializados pelo bootstrap existente.
pub fn init() {
    #[cfg(target_os = "none")]
    {
        crate::kprintln!("[RING0] scheduler: {:?}", sched::MODE);
        crate::kprintln!("[RING0] memoria: {}", mm::MEMORY_POLICY);
        crate::kprintln!("[RING0] syscall ABI: {}", syscall::ABI_NAME);
        drivers::init();
    }
}
