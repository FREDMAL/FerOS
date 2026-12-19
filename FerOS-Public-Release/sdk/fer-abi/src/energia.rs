//! C25: bits da dica de energia (`SYS_POWER_HINT`), a mesma fonte para o kernel, a interface e os serviços.

/// A tela está apagada.
pub const H_SCREEN_OFF: u32 = 1 << 0;
/// Na bateria (sem tomada).
pub const H_ON_BATTERY: u32 = 1 << 1;
/// C26: sono profundo (tela bloqueada e apagada, nada tocando): o mínimo possível. O kernel prende a frequência no
/// mínimo e alinha as acordadas numa grade de até 256 ms; os serviços dormem ~1 s por volta.
pub const H_DEEP_SLEEP: u32 = 1 << 2;
/// C27.6: alguém está usando a tela agora (dedo, rolagem, animação): o kernel segura a frequência garantida até passar.
pub const H_ACTIVE: u32 = 1 << 3;
/// Modo de energia nos bits 4..5.
pub const H_PROFILE_SHIFT: u32 = 4;
pub const PROFILE_BALANCED: u32 = 0;
pub const PROFILE_PERFORMANCE: u32 = 1;
pub const PROFILE_SAVER: u32 = 2;
/// Bits que fazem sentido (o resto é recusado pela syscall).
pub const H_VALID: u32 = H_SCREEN_OFF | H_ON_BATTERY | H_DEEP_SLEEP | H_ACTIVE | (3 << H_PROFILE_SHIFT);

pub const fn profile(h: u32) -> u32 { (h >> H_PROFILE_SHIFT) & 3 }
pub const fn encode(screen_off: bool, on_battery: bool, profile: u32) -> u32 {
    (screen_off as u32) * H_SCREEN_OFF | (on_battery as u32) * H_ON_BATTERY | ((profile & 3) << H_PROFILE_SHIFT)
}
pub const fn screen_off(h: u32) -> bool { h & H_SCREEN_OFF != 0 }
/// C26: o sono profundo vale só com a tela apagada.
pub const fn deep_sleep(h: u32) -> bool { h & H_DEEP_SLEEP != 0 && h & H_SCREEN_OFF != 0 }
/// C27.6: a tela está sendo usada (com a tela apagada não vale).
pub const fn active(h: u32) -> bool { h & H_ACTIVE != 0 && h & H_SCREEN_OFF == 0 }
