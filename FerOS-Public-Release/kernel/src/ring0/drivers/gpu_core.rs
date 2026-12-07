//! Adaptador Ring 0 para framebuffer/MMIO.
//! O acesso acelerado ao dispositivo continua sujeito a capabilities e ao
//! mapeamento MMIO existente; este modulo nao faz acesso PCI irrestrito.

#[cfg(target_os = "none")]
pub fn init() {
    let fb = crate::runtime::framebuffer();
    kprintln!("[ring0/gpu] framebuffer {}", if fb.is_some() { "disponivel" } else { "ausente" });
}

#[cfg(not(target_os = "none"))]
pub fn init() {}
