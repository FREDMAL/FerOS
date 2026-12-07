//! Energia: reinício e desligamento pela ACPI (registradores GAS da FADT, tipo S5 da DSDT ou
//! informado pela GUI) com as portas de emulador como último recurso.

use super::*;

/// Espera curta sem relogio (as interrupcoes estao desligadas dentro da syscall): ~1 us por escrita na porta 0x80.
pub(super) unsafe fn io_delay(n: u32) { unsafe { for _ in 0..n { arch::outb(0x80, 0); } }}

/// Escreve `v` no registrador descrito por um GAS da ACPI (E/S, configuracao PCI do barramento 0, ou memoria no
/// primeiro GiB, que o kernel mapeia em identidade). `false` se o espaco nao e suportado.
pub(super) unsafe fn gas_write(g: &crate::platform::power::Gas, v: u64) -> bool { unsafe {
    use crate::platform::power::{pci_cf8, SPACE_IO, SPACE_MEM, SPACE_PCI};
    match g.space {
        SPACE_IO if g.addr < 0x1_0000 => {
            let port = g.addr as u16;
            match g.bit_width { 16 => arch::outw(port, v as u16), 32 => arch::outl(port, v as u32), _ => arch::outb(port, v as u8) }
            true
        }
        SPACE_PCI => { arch::outl(0xCF8, pci_cf8(g.addr)); arch::outb(0xCFC + (g.addr & 3) as u16, v as u8); true }
        SPACE_MEM if g.addr != 0 && g.addr < (1 << 30) => { core::ptr::write_volatile(g.addr as *mut u8, v as u8); true }
        _ => false,
    }
}}

/// C3.125: reinicia. RESET_REG da FADT -> 0xCF9 do PCH (0x06 reset do sistema, 0x0E reset completo) -> 8042 -> triple fault.
pub fn acpi_reboot() -> ! {
    unsafe {
        if let Some((g, v)) = (*POWER_REGS.get()).and_then(|p| p.reset) {
            kprintln!("[POWER] reiniciar: RESET_REG ({:#x} <- {:#x})", g.addr, v);
            if gas_write(&g, v as u64) { io_delay(100_000); }
        }
        kprintln!("[POWER] reiniciar: registrador 0xCF9");
        arch::outb(0xCF9, 0x02);
        io_delay(1_000);
        arch::outb(0xCF9, 0x06);
        io_delay(100_000);
        arch::outb(0xCF9, 0x0E);
        io_delay(100_000);
    }
    kprintln!("[POWER] reiniciar: 8042 e triple fault");
    arch::reboot()
}

/// C3.125: desliga pelo estado S5 da ACPI. Sem S5 conhecido (ou se a maquina nao desligar), cai nas portas de emulador.
pub fn acpi_power_off() -> ! {
    use crate::platform::power::{pm1_sleep_value, sleep_ctrl_value};
    unsafe {
        match (*POWER_REGS.get(), crate::platform::power::s5_choice()) {
            (Some(p), Some((a, b))) => {
                kprintln!("[POWER] desligar: S5 SLP_TYPa={} SLP_TYPb={} ({})", a, b, if crate::platform::power::decode_s5(crate::platform::power::S5_HINT.load(core::sync::atomic::Ordering::Relaxed)).is_some() { "AML da GUI" } else { "DSDT" });
                if p.hw_reduced() {
                    if let Some(g) = p.sleep_ctrl { gas_write(&g, sleep_ctrl_value(a) as u64); io_delay(200_000); }
                } else if p.pm1a_cnt != 0 && p.pm1a_cnt < 0x1_0000 {
                    let pa = p.pm1a_cnt as u16;
                    // modo ACPI (SCI_EN) ligado antes de pedir o sono
                    if arch::inw(pa) & 1 == 0 && p.smi_cmd != 0 && p.smi_cmd < 0x1_0000 && p.acpi_en != 0 {
                        arch::outb(p.smi_cmd as u16, p.acpi_en);
                        for _ in 0..300 { if arch::inw(pa) & 1 != 0 { break; } io_delay(1_000); }
                    }
                    // limpa os status de despertar (WAK_STS etc.) para nada acordar a maquina no meio
                    let evt = (*ACPI_FIXED.get()).pm1a;
                    if evt != 0 && evt < 0x1_0000 { arch::outw(evt as u16, 0xFFFF); }
                    let pb = (p.pm1b_cnt != 0 && p.pm1b_cnt < 0x1_0000).then_some(p.pm1b_cnt as u16);
                    // como o Linux: 1a escrita so com SLP_TYP, 2a com SLP_TYP | SLP_EN
                    let only_typ = |cur: u16, t: u8| pm1_sleep_value(cur, t) & !(1 << 13);
                    arch::outw(pa, only_typ(arch::inw(pa), a));
                    if let Some(pb) = pb { arch::outw(pb, only_typ(arch::inw(pb), b)); }
                    arch::outw(pa, pm1_sleep_value(arch::inw(pa), a));
                    if let Some(pb) = pb { arch::outw(pb, pm1_sleep_value(arch::inw(pb), b)); }
                    io_delay(200_000);
                }
                kprintln!("[POWER] o S5 nao desligou a maquina; tentando as portas de emulador");
            }
            (_, None) => kprintln!("[POWER] desligar: tipo S5 desconhecido (sem _S5_ na DSDT e sem aviso da GUI); portas de emulador"),
            (None, _) => kprintln!("[POWER] desligar: sem FADT; portas de emulador"),
        }
    }
    arch::power_off()
}
