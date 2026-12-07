//! Fachada Ring 0 para o roteador de syscalls do kernel legado.
//!
//! A ABI existente usa MSR STAR/LSTAR + SYSCALL/SYSRET, SyscallFrame e despacho
//! em `kernel::syscall_rust`. O roteador novo baseado em `int 0x80` nao pode ser
//! copiado sem trocar a ABI dos programas Ring 3.

pub use crate::proc::task::SyscallFrame;
pub use crate::syscall::{
    dispatch, is_fs_call, SysResult, SysCtx, Console, Devices,
    CAP_FS, CAP_IPC, CAP_FB, CAP_INPUT, CAP_SPAWN, CAP_POWER, CAP_IO,
    CAP_PCI, CAP_DMA, CAP_BOOTMAP, CAP_APP_SURFACE,
};

pub const ABI_NAME: &str = "x86_64 SYSCALL/SYSRET (STAR/LSTAR)";
