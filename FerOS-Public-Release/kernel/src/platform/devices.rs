//! Minimal polling drivers for the legacy PC devices used by the QEMU `pc` machine.
#[cfg(target_os = "none")]
pub fn keyboard_read_scancode() -> Option<u8> {
    unsafe {
        let status: u8;
        core::arch::asm!("in al, dx", in("dx") 0x64u16, out("al") status, options(nomem, nostack));
        if status & 1 == 0 { return None; }
        let value: u8;
        core::arch::asm!("in al, dx", in("dx") 0x60u16, out("al") value, options(nomem, nostack));
        Some(value)
    }
}

#[cfg(target_os = "none")]
pub fn vga_clear() {
    let buffer = 0xb8000 as *mut u16;
    for i in 0..(80 * 25) { unsafe { buffer.add(i).write_volatile(0x0f20); } }
}

#[cfg(target_os = "none")]
pub fn vga_write_at(row: usize, col: usize, text: &str, attr: u8) {
    if row >= 25 || col >= 80 { return; }
    let buffer = 0xb8000 as *mut u16;
    for (i, byte) in text.bytes().take(80 - col).enumerate() {
        unsafe { buffer.add(row * 80 + col + i).write_volatile(((attr as u16) << 8) | byte as u16); }
    }
}
