//! Constantes e estruturas do ABI do kernel. Os números de syscall e as capabilities vêm
//! do catálogo único `sdk/fer-abi` (C15); as estruturas espelham `kernel/src/io/input.rs`
//! e `kernel/src/proc/image.rs`.
// C15: os números de syscall vêm do catálogo único `sdk/fer-abi` (o mesmo que o kernel usa).
// As capabilities ficam em u64 aqui porque vão em registradores; o valor é o do catálogo.
pub use fer_abi::syscall::nr::*;
/// C26: bits da dica de energia (para os serviços lerem `sys::power_hint()` uma vez só).
pub use fer_abi::energia;

/// Capability de PCI/MMIO (`1 << 7`).
pub const CAP_PCI: u64 = fer_abi::syscall::CAP_PCI as u64;
pub const CAP_DMA: u64 = fer_abi::syscall::CAP_DMA as u64;
pub const CAP_BOOTMAP: u64 = fer_abi::syscall::CAP_BOOTMAP as u64;
/// C3.126: memoria compartilhada com o pai, mesmo endereco nos dois (kernel `shm.rs`).
/// C3.130: interrupcao (MSI) da placa de video para este processo (kernel `msi.rs`).
/// C3.134: threads do kernel (mesma memoria e descritores; ver `fer_rt::thread`).
pub const SHM_BASE: u64 = USER_BASE + 0x1_0000_0000;
/// C3.158: spawn_image(ptr, len, caps, dest_mask) carrega bytes FERAPP1 previamente lidos do VFS.
/// C3.158: terminate(pid, exit_code) encerra um processo descendente.
/// C3.188: o pai larga a superficie de um filho que acabou (ver o kernel).
pub const SEEK_SET: u64 = 0;
// C3.174: Kernel Kit (ver `kernel_kit.rs` e `kernel/src/syscall/mod.rs`)
pub const CAP_APP_SURFACE: u64 = fer_abi::syscall::CAP_APP_SURFACE as u64;
pub const CAP_BLOCK: u64 = fer_abi::syscall::CAP_BLOCK as u64;
/// C22.8: arquivos só em /cache e Kernel Kit só dos próprios objetos (navegador).
pub const CAP_SANDBOX: u64 = fer_abi::syscall::CAP_SANDBOX as u64;
pub const CAP_IPC: u64 = fer_abi::syscall::CAP_IPC as u64;
/// Pode pedir o framebuffer (o kernel o mapeia em `FB_BASE` ao criar o processo). C3.176: a GUI so o delega ao App Server.
pub const CAP_FB: u64 = fer_abi::syscall::CAP_FB as u64;
pub const O_READ: u32 = 1;
pub const O_WRITE: u32 = 2;
pub const O_CREATE: u32 = 4;
pub const O_TRUNC: u32 = 8;
pub const POWER_OFF: u64 = 1;
pub const POWER_REBOOT: u64 = 2;

pub const USER_BASE: u64 = 0x80_0000_0000;
/// C3.107.2: depois de framebuffer, BARs, pilha e DMA (ver kernel/src/image.rs): o heap de ate 512 MiB nao atropela nada.
pub const HEAP_BASE: u64 = USER_BASE + 0x8000_0000;
/// Heap de antes (C3.107): usado se o kernel nao informar o tamanho. O tamanho REAL vem do kernel, nos 8 primeiros
/// bytes do heap (paginas que ele conseguiu dar: o pedido da imagem, cortado para caber na RAM). Ver `rt::heap_size`.
pub const HEAP_PAGES: u64 = 24576;
pub const FB_BASE: u64 = USER_BASE + 0x2000_0000;

pub const EV_KEY: u8 = 1;
pub const EV_MOUSE: u8 = 2;
pub const EVENT_SIZE: usize = 8;

/// Descritor do framebuffer (32 bytes) devolvido por `SYS_FB_INFO`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FbDesc {
    pub addr: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u8,
    pub red_pos: u8,
    pub green_pos: u8,
    pub blue_pos: u8,
    pub reserved: u64,
}

/// Evento de entrada decodificado (8 bytes no fio).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// `code` e o scancode set 1 (`0x100 | cod` com prefixo E0).
    Key { code: u16, pressed: bool },
    /// Deslocamento relativo (dy positivo = para baixo) e botoes (bit0 esq, bit1 dir, bit2 meio).
    Mouse { dx: i16, dy: i16, buttons: u8 },
}

impl Event {
    pub fn from_wire(b: &[u8; EVENT_SIZE]) -> Option<Event> {
        let (a, c) = (i16::from_le_bytes([b[2], b[3]]), i16::from_le_bytes([b[4], b[5]]));
        match b[0] {
            EV_KEY => Some(Event::Key { code: a as u16, pressed: b[1] & 1 != 0 }),
            EV_MOUSE => Some(Event::Mouse { dx: a, dy: c, buttons: b[1] & 7 }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptor_has_the_kernel_size() {
        assert_eq!(core::mem::size_of::<FbDesc>(), 32);
    }
    #[test]
    fn decodes_the_wire_format_the_kernel_produces() {
        assert_eq!(Event::from_wire(&[1, 1, 0x48, 0x01, 0, 0, 0, 0]), Some(Event::Key { code: 0x148, pressed: true }));
        assert_eq!(Event::from_wire(&[2, 5, 0xFF, 0xFF, 2, 0, 0, 0]), Some(Event::Mouse { dx: -1, dy: 2, buttons: 5 }));
        assert_eq!(Event::from_wire(&[0; 8]), None);
        assert_eq!(Event::from_wire(&[9, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}

