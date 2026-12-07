//! IDT builder for the early x86_64 kernel.
//! Gate installation is real; ISR entry stubs are supplied by the boot target.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    attributes: u8,
    offset_middle: u16,
    offset_high: u32,
    reserved: u32,
}

impl IdtEntry {
    const EMPTY: Self = Self {
        offset_low: 0,
        selector: 0,
        ist: 0,
        attributes: 0,
        offset_middle: 0,
        offset_high: 0,
        reserved: 0,
    };

    pub const fn interrupt_gate(handler: u64, selector: u16, dpl: u8) -> Self {
        Self {
            offset_low: handler as u16,
            selector,
            ist: 0,
            attributes: 0x8E | ((dpl & 3) << 5),
            offset_middle: (handler >> 16) as u16,
            offset_high: (handler >> 32) as u32,
            reserved: 0,
        }
    }
}

#[repr(C, packed)]
struct Idtr {
    limit: u16,
    base: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdtError {
    NullHandler,
    InvalidSelector,
    InvalidDpl,
}

/// Installs all 256 IDT entries. Vectors 0..31 use exception stubs,
/// vector 0x40 uses the controlled software-interrupt test stub, vector 255
/// uses the dedicated spurious stub, and other vectors use the fail-safe stub.
///
/// # Safety
/// All supplied pointers must reference valid executable entry stubs. The code
/// selector must identify the active 64-bit kernel code segment.
pub unsafe fn initialize(
    exception_stubs: &[u64; 32],
    fallback_stub: u64,
    spurious_stub: u64,
    test_interrupt_stub: u64,
    code_selector: u16,
) -> Result<(), IdtError> {
    if fallback_stub == 0
        || spurious_stub == 0
        || test_interrupt_stub == 0
        || exception_stubs.iter().any(|&p| p == 0)
    {
        return Err(IdtError::NullHandler);
    }
    if code_selector == 0 || code_selector & 7 != 0 {
        return Err(IdtError::InvalidSelector);
    }

    static mut IDT: [IdtEntry; 256] = [IdtEntry::EMPTY; 256];

    // Use raw pointers so Rust 2024 does not create references to static mut.
    let table = core::ptr::addr_of_mut!(IDT).cast::<IdtEntry>();
    for index in 0..256 {
        let handler = if index < 32 {
            exception_stubs[index]
        } else if index == 0x40 {
            test_interrupt_stub
        } else if index == 255 {
            spurious_stub
        } else {
            fallback_stub
        };
        // SAFETY: table points to the 256-entry static IDT and index is bounded.
        unsafe {
            table.add(index).write(IdtEntry::interrupt_gate(
                handler,
                code_selector,
                0,
            ));
        }
    }

    let descriptor = Idtr {
        limit: (core::mem::size_of::<IdtEntry>() * 256 - 1) as u16,
        base: table as u64,
    };

    // SAFETY: descriptor references the initialized static IDT.
    unsafe {
        core::arch::asm!(
            "lidt [{}]",
            in(reg) &descriptor,
            options(readonly, nostack, preserves_flags)
        );
    }
    Ok(())
}
