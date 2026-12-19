//! Plataforma vista pelo runtime: tabelas ACPI e janelas permitidas, dispositivos para as syscalls
//! (PCI/MMIO/DMA/IRQ), subida SMP, autoteste MSI, janela do framebuffer e vídeo Intel.

use super::*;

/// Tabelas ACPI achadas no boot (so leitura) e as regioes ACPI realmente mapeadas.
pub(super) static ACPI_TABLES: Global<[crate::platform::acpi::Table; crate::platform::acpi::MAX_TABLES]> = Global::new([crate::platform::acpi::Table::EMPTY; crate::platform::acpi::MAX_TABLES]);
pub(super) static ACPI_N: Global<usize> = Global::new(0);
/// C3.125: registradores de energia da FADT (para desligar/reiniciar de verdade).
pub(super) static POWER_REGS: Global<Option<crate::platform::power::PowerRegs>> = Global::new(None);
pub(super) static ACPI_FIXED: Global<crate::platform::acpi::Fixed> = Global::new(crate::platform::acpi::Fixed { smi_cmd: 0, acpi_en: 0, acpi_dis: 0, pm1_cnt: 0, pm1a: 0, pm1b: 0, pm1_len: 0, gpe0: 0, gpe0_len: 0, gpe1: 0, gpe1_len: 0 });
/// C27.4: timer de energia do ACPI `(porta, mascara)`.
static PM_TIMER: Global<Option<(u16, u32)>> = Global::new(None);
pub fn pm_timer() -> Option<(u16, u32)> { unsafe { *PM_TIMER.get() } }
pub(super) static ACPI_MMIO_OK: Global<bool> = Global::new(false);
pub(super) static ACPI_RO_OK: Global<bool> = Global::new(false);
pub(super) static ACPI_REGIONS: Global<([(u64, u64); 16], usize)> = Global::new(([(0, 0); 16], 0));
pub(super) struct KernelPhys;
impl crate::platform::acpi::PhysRead for KernelPhys {
    fn read(&self, addr: u64, out: &mut [u8]) { unsafe { core::ptr::copy_nonoverlapping(addr as *const u8, out.as_mut_ptr(), out.len()) } }
}

/// Acha as tabelas ACPI (RSDP vem da copia do GRUB). So leitura; qualquer inconsistencia apenas deixa a lista vazia.
/// Chamar DEPOIS de `mm::init_kernel_paging` (mapeia as regioes ACPI acima de 1 GiB, sem cache).
pub unsafe fn init_acpi(info: Option<&[u8]>) { unsafe {
    use crate::mem::paging::HUGE_2M;
    let Some(info) = info else { return };
    let Some(rsdp) = crate::boot::mbinfo::acpi_rsdp(info) else { kprintln!("[ACPI] sem RSDP valido nas tags do GRUB"); return };
    let mut raw = [(0u64, 0u64); 16];
    let nr = crate::boot::mbinfo::acpi_regions(info, &mut raw);
    let mut all = [(0u64, 0u64, 0u32); 24];
    let na = crate::boot::mbinfo::mmap_entries(info, &mut all);
    for &(b, l, t) in &all[..na] { kprintln!("[ACPI] mapa: {:#x} +{:#x} tipo {}", b, l, t); }
    let regs = ACPI_REGIONS.get();
    let mut add = |s: u64, e: u64| { if s < e && regs.1 < regs.0.len() { regs.0[regs.1] = (s, e); regs.1 += 1; } };
    for &(s, e) in &raw[..nr] {
        let gib = 1u64 << 30;
        if s < gib { add(s, e.min(gib)); }
        let (hs, he) = (s.max(gib), e.min(4 * gib));
        if hs < he {
            let (mut a, end) = (hs / HUGE_2M * HUGE_2M, he.div_ceil(HUGE_2M) * HUGE_2M);
            let mut ok = true;
            while a < end { if !crate::mem::kernel_space::map_kernel_ro_2m(a) { ok = false; break; } a += HUGE_2M; }
            if ok { add(hs, he); } else { kprintln!("[ACPI] nao consegui mapear {:#x}..{:#x}; regiao ignorada", hs, he); }
        }
    }
    let n = crate::platform::acpi::discover(&KernelPhys, rsdp, &regs.0[..regs.1], ACPI_TABLES.get());
    *ACPI_N.get() = n;
    // C22: mapa do IOMMU (VT-d) para a etapa 6 do isolamento: só leitura e relatório
    for t in &ACPI_TABLES.get()[..n] {
        if &t.sig != b"DMAR" || t.len < 48 || t.len > 4096 { continue; }
        let mut b = [0u8; 4096];
        let got = crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut b[..t.len as usize]);
        match crate::platform::dmar::parse(&b[..got]) {
            Some(m) => {
                *super::iommu::DMAR_MAP.get() = Some(m);
                kprintln!("[IOMMU] DMAR: {} unidade(s) VT-d, {} dispositivo(s) com unidade propria, {} regiao(oes) RMRR, enderecos de {} bits, remapeamento de interrupcoes {}{}",
                    m.n_units, m.n_scopes, m.n_rmrr, m.haw, if m.intr_remap { "pedido" } else { "nao pedido" }, if m.truncated { " (MAPA INCOMPLETO)" } else { "" });
                for u in &m.units[..m.n_units] { kprintln!("[IOMMU]   unidade em {:#x} segmento {}{} ({} escopo(s))", u.base, u.segment, if u.include_all { " cobre todos os outros dispositivos" } else { "" }, u.scopes); }
                for s in &m.scopes[..m.n_scopes] { kprintln!("[IOMMU]   {:02x}:{:02x}.{} {} -> unidade {}", s.bus, s.dev, s.func, match s.kind { 1 => "dispositivo PCI", 2 => "ponte PCI", 3 => "IOAPIC", 4 => "HPET", _ => "outro" }, s.unit); }
                for r in &m.rmrr[..m.n_rmrr] { kprintln!("[IOMMU]   RMRR {:#x}..{:#x} para {:02x}:{:02x}.{} (fica 1:1 quando a traducao ligar)", r.base, r.limit, r.bus, r.dev, r.func); }
                kprintln!("[IOMMU] traducao DESLIGADA ate fer.iommu=1 (C22.8: cada dispositivo so enxerga as paginas de DMA do seu driver)");
            }
            None => kprintln!("[IOMMU] DMAR invalida (soma ou tamanhos): IOMMU ignorado"),
        }
    }
    // FADT -> portas PM1/GPE que o motor ACPI do Ring 3 pode usar; janela MMIO dos GPIO (uma pagina de 2 MiB, so e tocada pelo syscall filtrado).
    for t in &ACPI_TABLES.get()[..n] {
        if &t.sig == b"FACP" { let mut b = [0u8; 96]; if t.len >= 96 { crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut b); if let Some(f) = crate::platform::acpi::parse_fadt(&b) { *ACPI_FIXED.get() = f; } } }
    }
    // C3.125: registradores de energia (RESET_REG, PM1a/b_CNT, SLEEP_CONTROL) e o S5 da DSDT, para desligar/reiniciar de verdade
    for t in &ACPI_TABLES.get()[..n] {
        if &t.sig == b"FACP" {
            let mut b = [0u8; 276];
            let got = crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut b);
            *POWER_REGS.get() = crate::platform::power::parse_fadt_power(&b[..got]);
            *PM_TIMER.get() = crate::platform::power::parse_pm_timer(&b[..got]);
        }
        if &t.sig == b"DSDT" {
            // varre a DSDT em janelas de 4 KiB com 64 bytes de sobreposicao (o padrao do _S5_ tem ~14 bytes)
            let mut buf = [0u8; 4096];
            let mut off = 0u32;
            while off < t.len {
                let got = crate::platform::acpi::read_table(&KernelPhys, t, off, &mut buf);
                if got == 0 { break; }
                if let Some((a, b)) = crate::platform::power::find_s5(&buf[..got]) {
                    crate::platform::power::S5_DSDT.store(crate::platform::power::encode_s5(a, b), core::sync::atomic::Ordering::Relaxed);
                    break;
                }
                if got < buf.len() { break; }
                off += (got - 64) as u32;
            }
        }
    }
    match *POWER_REGS.get() {
        Some(p) => {
            kprintln!("[ACPI] energia: FADT rev {} ({}), PM1a_CNT {:#x}, PM1b_CNT {:#x}, SLEEP_CONTROL {}", p.revision,
                if p.hw_reduced() { "hardware-reduced" } else { "classica" }, p.pm1a_cnt, p.pm1b_cnt, if p.sleep_ctrl.is_some() { "presente" } else { "ausente" });
            match p.reset {
                Some((g, v)) => kprintln!("[ACPI] reiniciar: RESET_REG espaco {} endereco {:#x} valor {:#x} (depois 0xCF9, 8042 e triple fault)", g.space, g.addr, v),
                None => kprintln!("[ACPI] reiniciar: sem RESET_REG na FADT; usa 0xCF9, 8042 e triple fault"),
            }
        }
        None => kprintln!("[ACPI] energia: FADT ausente; desligar so em emuladores, reiniciar por 0xCF9/8042"),
    }
    match crate::platform::power::decode_s5(crate::platform::power::S5_DSDT.load(core::sync::atomic::Ordering::Relaxed)) {
        Some((a, b)) => kprintln!("[ACPI] desligar: S5 da DSDT SLP_TYPa={} SLP_TYPb={}", a, b),
        None => kprintln!("[ACPI] desligar: _S5_ nao achado na DSDT pela busca simples (a GUI avalia pelo motor AML)"),
    }
    *ACPI_MMIO_OK.get() = crate::mem::kernel_space::map_kernel_rw_2m(crate::platform::acpi::MMIO_PAGE);
    *ACPI_RO_OK.get() = crate::mem::kernel_space::map_kernel_ro_2m(crate::platform::acpi::RO_PAGE);
    kprintln!("[ACPI] RSDP rev {} · {} regiao(oes) · {} tabela(s) listada(s)", rsdp.revision, regs.1, n);
    // C3.125: o volume pelo GPIO (modo ACPI) depende desta janela; sem ela a GUI deixa o volume com o teclado do firmware
    kprintln!("[ACPI] janela GPIO dos botoes {:#x}..{:#x}: {}", crate::platform::acpi::MMIO_BASE, crate::platform::acpi::MMIO_END, if *ACPI_MMIO_OK.get() { "mapeada" } else { "NAO mapeada (volume so pelo teclado do firmware)" });
}}

pub(super) struct KernelDevices;
/// Configuracao PCI pelo mecanismo 1 (portas 0xCF8/0xCFC). Single-core e sem IRQs: nao ha corrida entre as duas portas.
impl crate::platform::pci::PciCfg for KernelDevices {
    fn cfg_read(&mut self, bdf: u16, off: u16) -> u32 {
        unsafe { arch::outl(0xCF8, 0x8000_0000 | (bdf as u32) << 8 | (off as u32 & 0xFC)); arch::inl(0xCFC) }
    }
    fn cfg_write(&mut self, bdf: u16, off: u16, value: u32) {
        unsafe { arch::outl(0xCF8, 0x8000_0000 | (bdf as u32) << 8 | (off as u32 & 0xFC)); arch::outl(0xCFC, value) }
    }
}

/// C17: erro de armazenamento -> errno do `blk_io`.
fn storage_errno(e: StorageError) -> i64 {
    match e { StorageError::Busy => -16, StorageError::OutOfRange => -22, StorageError::DeviceNotReady => -19, StorageError::Timeout => -110, _ => -5 }
}

impl Devices for KernelDevices {
    fn fb(&self) -> Option<FbDesc> {
        // O kernel so mapeia o framebuffer em processos com CAP_FB, sempre em FB_BASE.
        framebuffer().map(|f| FbDesc { addr: image::FB_BASE, width: f.width, height: f.height, pitch: f.pitch, bpp: f.bpp,
            red_pos: f.red_pos, green_pos: f.green_pos, blue_pos: f.blue_pos, // bit 0: animacao ja mostrada; bits 12..51: endereco FISICO do framebuffer (alinhado a 4 KiB), para o diagnostico de video; bits 52..63: MiB da janela da abertura grafica mapeada em FB_BASE
            flags: crate::platform::bootfx::was_shown() as u64 | (f.addr & 0x000F_FFFF_FFFF_F000)
                | ((crate::mem::paging::FB_WINDOW.load(core::sync::atomic::Ordering::Relaxed) >> 20) << 52) })
    }
    fn poll_input(&mut self, out: &mut [Event]) -> usize {
        let _g = INPUT_LOCK.lock();
        unsafe { crate::io::input::hw::poll(INPUT.get()); }
        let q = unsafe { &mut INPUT.get().queue };
        let mut n = 0;
        while n < out.len() { match q.pop() { Some(e) => { out[n] = e; n += 1; } None => break } }
        n
    }
    fn now_ms(&self) -> u64 { now_ms() }
    fn acpi_table(&self, i: usize) -> Option<(u32, u32)> {
        let t = unsafe { ACPI_TABLES.get() };
        (i < unsafe { *ACPI_N.get() }).then(|| (u32::from_le_bytes(t[i].sig), t[i].len))
    }
    fn acpi_read(&self, i: usize, off: u32, out: &mut [u8]) -> usize {
        let (t, regs) = unsafe { (ACPI_TABLES.get(), ACPI_REGIONS.get()) };
        if i >= unsafe { *ACPI_N.get() } { return 0; }
        let _ = regs;
        crate::platform::acpi::read_table(&KernelPhys, &t[i], off, out)
    }
    fn acpi_mem(&self, addr: u64, out: &mut [u8]) -> bool {
        let regs = unsafe { ACPI_REGIONS.get() };
        if !crate::platform::acpi::inside(&regs.0[..regs.1], addr, out.len() as u64) { return false; }
        crate::platform::acpi::PhysRead::read(&KernelPhys, addr, out);
        true
    }
    fn acpi_fixed(&self) -> crate::platform::acpi::Fixed { unsafe { *ACPI_FIXED.get() } }
    fn acpi_io(&mut self, port: u16, width: u8, write: Option<u32>) -> u32 {
        unsafe {
            match (width, write) {
                (1, None) => arch::inb(port) as u32, (2, None) => arch::inw(port) as u32, (_, None) => arch::inl(port),
                (1, Some(v)) => { arch::outb(port, v as u8); 0 } (2, Some(v)) => { arch::outw(port, v as u16); 0 } (_, Some(v)) => { arch::outl(port, v); 0 }
            }
        }
    }
    fn acpi_mmio(&mut self, addr: u64, width: u8, write: Option<u32>) -> Option<u32> {
        let ro = (crate::platform::acpi::EMEM_BASE..crate::platform::acpi::EMEM_END).contains(&addr);
        if !unsafe { if ro { *ACPI_RO_OK.get() } else { *ACPI_MMIO_OK.get() } } { return None; }
        unsafe {
            match write {
                None => Some(match width { 1 => core::ptr::read_volatile(addr as *const u8) as u32, 2 => core::ptr::read_volatile(addr as *const u16) as u32, _ => core::ptr::read_volatile(addr as *const u32) }),
                Some(v) => { core::ptr::write_volatile(addr as *mut u32, v); Some(0) }
            }
        }
    }
    fn vtd_register_read(&mut self, selector: u64) -> Option<u64> {
        // Selector whitelist: VER(32), CAP(64), ECAP(64), GCMD(32), GSTS(32), RTADDR(64), CCMD(64), FSTS(32).
        let (off, width) = match selector { 0 => (0x000u64, 4u8), 1 => (0x008, 8), 2 => (0x010, 8), 3 => (0x018, 4), 4 => (0x01c, 4), 5 => (0x020, 8), 6 => (0x028, 8), 7 => (0x034, 4), _ => return None };
        let n = unsafe { *ACPI_N.get() };
        let tables = unsafe { ACPI_TABLES.get() };
        let mut chosen: Option<u64> = None;
        let mut dmar_count = 0usize;
        for t in tables.iter().take(n) {
            if &t.sig != b"DMAR" { continue; }
            dmar_count += 1;
            if t.len < 48 || t.len > 4096 { return None; }
            let mut bytes = [0u8; 4096];
            if crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut bytes[..t.len as usize]) != t.len as usize { return None; }
            if bytes[..t.len as usize].iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 { return None; }
            let mut pos = 48usize;
            while pos < t.len as usize {
                if pos + 4 > t.len as usize { return None; }
                let typ = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
                let len = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
                if len < 4 || pos.checked_add(len).map_or(true, |end| end > t.len as usize) { return None; }
                if typ == 0 {
                    if len < 16 { return None; }
                    let flags = bytes[pos + 4];
                    let segment = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]);
                    let base = u64::from_le_bytes(bytes[pos + 8..pos + 16].try_into().ok()?);
                    if flags & 1 != 0 && segment == 0 {
                        if chosen.is_some() { return None; } // ambiguo: falhar fechado
                        chosen = Some(base);
                    }
                }
                pos += len;
            }
        }
        if dmar_count != 1 { return None; }
        let base = chosen?;
        if base == 0 || base & 0xfff != 0 || base < (1u64 << 30) || base >= (4u64 << 30) { return None; }
        let addr = base.checked_add(off)?;
        if addr.checked_add(width as u64)? > base + 0x1000 { return None; }
        let map_base = base & !((2u64 * 1024 * 1024) - 1);
        // Mapeia a janela de 2 MiB no espaço supervisor do kernel, PCD/PWT, NX e sem WRITE.
        if !unsafe { crate::mem::kernel_space::map_kernel_ro_2m(map_base) } { return None; }
        unsafe { Some(if width == 8 { core::ptr::read_volatile(addr as *const u64) } else { core::ptr::read_volatile(addr as *const u32) as u64 }) }
    }
    fn vtd_unit_register_read(&mut self, unit_index: u64, selector: u64) -> Option<u64> {
        // C3.93: acesso RO por indice a qualquer DRHD do segmento 0. Nunca escreve registradores.
        let (off, width) = match selector { 0 => (0x000u64, 4u8), 1 => (0x008, 8), 2 => (0x010, 8), 3 => (0x018, 4), 4 => (0x01c, 4), 5 => (0x020, 8), 6 => (0x028, 8), 7 => (0x034, 4), _ => return None };
        if unit_index > 15 { return None; }
        let n = unsafe { *ACPI_N.get() };
        let tables = unsafe { ACPI_TABLES.get() };
        let mut dmar: Option<(usize, usize)> = None;
        for (i, t) in tables.iter().take(n).enumerate() {
            if &t.sig != b"DMAR" { continue; }
            if dmar.is_some() || t.len < 48 || t.len > 4096 { return None; }
            dmar = Some((i, t.len as usize));
        }
        let (ti, len) = dmar?;
        let t = &tables[ti];
        let mut bytes = [0u8; 4096];
        if crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut bytes[..len]) != len { return None; }
        if bytes[..len].iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 { return None; }
        let mut pos = 48usize;
        let mut seen = 0u64;
        let mut chosen = None;
        while pos < len {
            if pos + 4 > len { return None; }
            let typ = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            let size = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |end| end > len) { return None; }
            if typ == 0 {
                if size < 16 { return None; }
                let segment = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]);
                if segment == 0 {
                    if seen == unit_index {
                        chosen = Some(u64::from_le_bytes(bytes[pos + 8..pos + 16].try_into().ok()?));
                    }
                    seen += 1;
                }
            }
            pos += size;
        }
        let base = chosen?;
        if base == 0 || base & 0xfff != 0 || base < (1u64 << 30) || base >= (4u64 << 30) { return None; }
        let addr = base.checked_add(off)?;
        if addr.checked_add(width as u64)? > base + 0x1000 { return None; }
        let map_base = base & !((2u64 * 1024 * 1024) - 1);
        if !unsafe { crate::mem::kernel_space::map_kernel_ro_2m(map_base) } { return None; }
        unsafe { Some(if width == 8 { core::ptr::read_volatile(addr as *const u64) } else { core::ptr::read_volatile(addr as *const u32) as u64 }) }
    }
    fn wall_time(&self) -> Option<u64> { unsafe { crate::platform::rtc::hw::read() }.and_then(|r| crate::platform::rtc::to_unix(&r)) }
    // So chega aqui o que `syscall::io_port_allowed` ja aprovou (porta e largura).
    fn io_in(&mut self, port: u16, width: u8) -> u32 {
        unsafe { if width == 2 { arch::inw(port) as u32 } else { arch::inb(port) as u32 } }
    }
    fn io_out(&mut self, port: u16, width: u8, value: u32) {
        unsafe { if width == 2 { arch::outw(port, value as u16) } else { arch::outb(port, value as u8) } }
    }
    fn io_ins16(&mut self, port: u16, buf: &mut [u8]) {
        // SEGURANCA: `buf` é memória do kernel com `len / 2` palavras; DF = 0 pela ABI
        unsafe { core::arch::asm!("rep insw", in("dx") port, inout("rdi") buf.as_mut_ptr() => _, inout("rcx") buf.len() / 2 => _, options(nostack)); }
    }
    fn io_outs16(&mut self, port: u16, buf: &[u8]) {
        // SEGURANCA: `buf` é memória do kernel com `len / 2` palavras; DF = 0 pela ABI
        unsafe { core::arch::asm!("rep outsw", in("dx") port, inout("rsi") buf.as_ptr() => _, inout("rcx") buf.len() / 2 => _, options(nostack, readonly)); }
    }
    // ---- C17: discos inteiros, boot e modulos para o Instalador ----
    fn blk_info(&mut self, dev: u32) -> Option<(u64, [u8; 40], bool)> {
        let d = blk_dev(dev)?;
        let root = unsafe { *ROOT_RANGE.get() }.is_some_and(|(r, _, _)| r == dev);
        Some((d.sectors as u64, d.model, root))
    }
    fn blk_rw(&mut self, dev: u32, write: bool, lba: u64, buf: &mut [u8]) -> Result<(), i64> {
        blk_rw(dev, write, lba, buf).map_err(storage_errno)
    }
    fn blk_flush(&mut self, dev: u32) -> Result<(), i64> { blk_flush(dev).map_err(storage_errno) }
    fn boot_info(&self, out: &mut [u8]) -> usize { bootinfo::write_info(out, unsafe { *ROOT_DESC.get() }) }
    fn lat_read(&self, out: &mut [u8], since: u64) -> usize { unsafe { LAT_RING.get() }.read(out, since) }
    fn module_info(&self, i: usize, name: &mut [u8]) -> Option<(u64, usize)> {
        let m = bootinfo::module(i)?;
        let n = (m.name_len as usize).min(name.len());
        name[..n].copy_from_slice(&m.name[..n]);
        Some(((m.end - m.start) as u64, n))
    }
    fn module_bytes(&self, i: usize) -> Option<&'static [u8]> {
        let m = bootinfo::module(i)?;
        // SEGURANCA: modulos do GRUB estao na identidade do kernel (conferido em `record`) e fora do pool de frames.
        Some(unsafe { core::slice::from_raw_parts(m.start as usize as *const u8, (m.end - m.start) as usize) })
    }
}

/// Procura um dispositivo PCI (so para o autoteste).
/// No boot (depois de `set_framebuffer`): se o framebuffer do GRUB e a abertura grafica da HD 615, o Ring 3 com CAP_FB ganha 16 MiB.
/// Devolve os bytes da janela (0 = nada). So leitura da configuracao PCI.
/// C3.129: liga os outros processadores. Le a MADT (tabela "APIC"), escolhe a pagina do trampolim abaixo de 1 MiB
/// (RAM livre, fora da MBI, dos modulos e do EFI Runtime) e chama `smp_hw::start`. `fer.smp=0` desliga.
pub unsafe fn init_smp(info: Option<&'static [u8]>, info_addr: u64) -> usize { unsafe {
    let want = crate::sched::smp::cpus_wanted(|w| info.is_some_and(|m| crate::boot::mbinfo::cmdline_has(m, w)));
    // C22.9 (teste): `fer.test.apic_off=1` desliga a APIC local pelo IA32_APIC_BASE antes, como alguns firmwares deixam
    // (o CPUID passa a dizer "sem APIC"); o kernel tem que religar e ligar os outros processadores mesmo assim
    if info.is_some_and(|m| crate::boot::mbinfo::cmdline_has(m, "fer.test.apic_off=1")) {
        let b = crate::arch::x86_64::cpu::rdmsr(0x1B);
        crate::arch::x86_64::cpu::wrmsr(0x1B, b & !((1 << 11) | (1 << 10)));
        kprintln!("[APIC] teste: APIC local desligada pelo IA32_APIC_BASE (era {:#x}); CPUID.01H:EDX[9] = {}", b, (core::arch::x86_64::__cpuid(1).edx >> 9) & 1);
    }
    if info.is_some_and(|m| crate::boot::mbinfo::cmdline_has(m, "fer.test.lint0_mask=1")) {
        crate::arch::x86_64::smp_hw::TEST_MASK_LINT0.store(true, Ordering::Relaxed);
    }
    // C27.4: nada do que a UEFI deixou ligado nos IOAPICs chega ao kernel
    let mut tbl = [0u8; 4096];
    for t in &ACPI_TABLES.get()[..*ACPI_N.get()] {
        if &t.sig != b"APIC" { continue; }
        let n = crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut tbl[..(t.len as usize).min(4096)]);
        let (seen, masked) = crate::arch::x86_64::smp_hw::quiet_ioapics(&tbl[..n]);
        if masked > 0 { kprintln!("[APIC] {} IOAPIC(s): {} entrada(s) deixada(s) ligada(s) pelo firmware, mascaradas", seen, masked); }
    }
    // C3.130: a APIC local liga sempre (a MSI dos dispositivos chega por ela), mesmo com 1 processador
    if crate::arch::x86_64::smp_hw::init_lapic() { msi_selftest(); }
    let st = crate::arch::x86_64::smp_hw::set_smp_status;
    if want <= 1 { kprintln!("[SMP] desligado pela linha do kernel (fer.smp): so o processador de boot"); st(2, 0, want, 0); return 1; }
    let Some(info) = info else { st(3, 0, want, 0); return 1 };
    let mut buf = [0u8; 4096];
    let mut madt = None;
    for t in &ACPI_TABLES.get()[..*ACPI_N.get()] {
        if &t.sig == b"APIC" {
            let n = crate::platform::acpi::read_table(&KernelPhys, t, 0, &mut buf[..(t.len as usize).min(4096)]);
            madt = crate::sched::smp::parse_madt(&buf[..n]);
        }
    }
    let Some(madt) = madt else { kprintln!("[SMP] sem MADT valida no ACPI: so o processador de boot"); st(4, 0, want, 0); return 1; };
    kprintln!("[SMP] MADT: {} processador(es) habilitado(s) {:?}, {} slot(s) vazio(s){}", madt.n, &madt.ids[..madt.n], madt.disabled,
        if madt.over_cap > 0 { " (alem do teto ignorados)" } else { "" });
    if madt.n < 2 { st(5, madt.n, want, 0); return 1; }
    let (mut ram, mut res) = ([(0u64, 0u64); 64], [(0u64, 0u64); 96]);
    let nr = crate::boot::mbinfo::ram_regions(info, &mut ram);
    res[0] = (info_addr, info_addr + info.len() as u64);
    res[1] = (0x10_0000, mm::kernel_end()); // o kernel (por garantia; comeca em 1 MiB)
    let nm = crate::boot::mbinfo::module_ranges(info, &mut res[2..34]);
    let nrt = crate::boot::mbinfo::efi_runtime_regions(info, &mut res[2 + nm..]).unwrap_or(0);
    let Some(page) = crate::sched::smp::pick_trampoline(&ram[..nr], &res[..2 + nm + nrt]) else {
        kprintln!("[SMP] nenhuma pagina livre abaixo de 1 MiB para o trampolim: so o processador de boot");
        st(6, madt.n, want, 0);
        return 1;
    };
    let n = crate::arch::x86_64::smp_hw::start(&madt, want, page);
    let preempt = crate::sched::engine::PREEMPT_ENABLED.load(Ordering::Relaxed);
    kprintln!("[SMP] {} de {} processador(es) trabalhando (trampolim em {:#x}){}", n, madt.n, page,
        if preempt { "" } else { "; ATENCAO: sem preempcao" });
    n
}}

/// Linha de diagnostico do paralelismo e da prioridade (fim de grupo e, no grupo da GUI, a cada 30 s).
pub(super) fn smp_stats_line() {
    let (cpus, kicks, waits) = crate::arch::x86_64::smp_hw::stats();
    let mut runs = [0u64; MAX_CPUS];
    for (r, a) in runs.iter_mut().zip(RUNS.iter()) { *r = a.load(Ordering::Relaxed); }
    kprintln!("[SMP] ate aqui: entradas em Ring 3 por processador {:?}; esperas pela trava global {}; acordes {}; preempcoes {} (pela interface {}); syscalls sem trava {} (rapidas {} + leves {}); travas finas: esperas serial {} frames {} entrada {}; migracoes entre filas {}; relogio {} (disparos {}, maior atraso {} ms)",
        &runs[..cpus.max(1)], waits, kicks, crate::sched::engine::total_preemptions(), IA_PREEMPTS.load(Ordering::Relaxed),
        FAST_SYSCALLS.load(Ordering::Relaxed) + LITE_SYSCALLS.load(Ordering::Relaxed), FAST_SYSCALLS.load(Ordering::Relaxed), LITE_SYSCALLS.load(Ordering::Relaxed),
        crate::platform::serial::SERIAL_LOCK.contended(), crate::mem::kernel_space::frames_contended(), INPUT_LOCK.contended(), STEALS_DONE.load(Ordering::Relaxed) + unsafe { GROUP.get() }.sched.steals,
        crate::arch::x86_64::smp_hw::tick_mode_name(), crate::arch::x86_64::smp_hw::arms(), crate::arch::x86_64::smp_hw::max_late_ms());
}

/// C27.4: interrupcoes sem dono e NMIs, se houve alguma (no aparelho, sinal de algo que o firmware deixou ligado).
pub(super) fn stray_line() {
    let (s, n) = (super::exceptions::STRAYS.load(Ordering::Relaxed), super::exceptions::NMIS.load(Ordering::Relaxed));
    if s + n > 0 { kprintln!("[IRQ] interrupcoes sem dono: {} (ultimo vetor {:#x}); NMI: {}", s, super::exceptions::STRAY_LAST.load(Ordering::Relaxed), n); }
}

/// C16: o mecanismo visto pelos modelos C3-C7 (mesma hora da linha `[SMP]`, com a trava global). Prova que os tipos dos
/// modelos descrevem o que roda: estados de thread do `Sched`, fila de prontos, ciclo de vida conferido e a tabela de
/// processos montada sem pid repetido.
pub(super) fn model_stats_line() {
    use crate::sched::thread::ThreadState as T;
    use core::sync::atomic::Ordering::Relaxed;
    let g = unsafe { GROUP.get() };
    let census = g.sched.model_census();
    let ready0 = g.sched.ready_queue(0).len();
    let table = crate::proc::task::model_table::<{ crate::sched::engine::MAX_PROCESSES }>(unsafe { PROCS.get() }.iter().flatten());
    let (ok, rejected, last) = (crate::proc::task::LIFECYCLE_TRANSITIONS.load(Relaxed), crate::proc::task::LIFECYCLE_REJECTED.load(Relaxed), crate::proc::task::LIFECYCLE_LAST_REJECTED.load(Relaxed));
    kprintln!("[MODELO] escalonador {:?} fatia {} ms (relogio {} Hz): threads prontas {} rodando {} bloqueadas {} dormindo {} terminadas {}; fila de prontos da CPU 0: {}; ciclo de vida: {} transicoes, {} fora do modelo{}; tabela de processos: {}",
        crate::sched::engine::ENGINE_POLICY, crate::sched::engine::ENGINE_TIME_SLICE.0 / 1_000_000, crate::sched::engine::ENGINE_CLOCK.frequency_hz(),
        census[T::Ready as usize], census[T::Running as usize], census[T::Blocked as usize], census[T::Sleeping as usize], census[T::Terminated as usize],
        ready0, ok, rejected,
        LastRejected(if rejected == 0 { 0 } else { last }),
        match &table { Ok(t) => TableReport::Ok(t.len()), Err(e) => TableReport::Err(*e) });
}

/// Ultima transicao recusada pelo modelo C6 (`(de << 8) | para`; 0 = nenhuma, nada e escrito).
struct LastRejected(u32);
impl core::fmt::Display for LastRejected {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.0 == 0 { return Ok(()); }
        write!(f, " (ultima: {} -> {})", self.0 >> 8, self.0 & 0xFF)
    }
}
enum TableReport { Ok(usize), Err(crate::proc::table::ProcessTableError) }
impl core::fmt::Display for TableReport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self { Self::Ok(n) => write!(f, "{} processo(s), pids unicos", n), Self::Err(e) => write!(f, "ERRO {:?}", e) }
    }
}

/// C3.130: autoteste da MSI no QEMU (`-device edu`: 1234:11e8 tem MSI e um registrador que dispara a interrupcao).
/// Sem o dispositivo, nao faz nada. Prova o caminho inteiro: capability, mensagem para a APIC, vetor na IDT e EOI.
pub(super) unsafe fn msi_selftest() { unsafe {
    let Some(bdf) = crate::platform::pci::find(&mut KernelDevices, 0x1234, 0x11E8, 0) else { return };
    let bar = KernelDevices.cfg_read(bdf, 0x10) as u64 & !0xF;
    if bar < (1 << 30) || bar >= (4u64 << 30) || !crate::mem::kernel_space::map_kernel_rw_2m(bar & !0x1F_FFFF) { kprintln!("[MSI] autoteste: BAR do edu fora do alcance ({:#x})", bar); return; }
    let cmd = KernelDevices.cfg_read(bdf, 0x04);
    KernelDevices.cfg_write(bdf, 0x04, (cmd & 0xFFFF) | 6); // memoria + bus-master (a MSI e uma escrita do dispositivo na memoria)
    let Some(_) = crate::arch::x86_64::msi::enable(&mut KernelDevices, bdf, arch::apic_id_of(0), crate::arch::x86_64::msi::VEC_DEVICE) else { kprintln!("[MSI] autoteste: edu sem capability MSI"); return; };
    let before = IRQ_COUNT.load(Ordering::Relaxed);
    let t0 = ticks();
    core::ptr::write_volatile((bar + 0x60) as *mut u32, 1); // dispara
    while IRQ_COUNT.load(Ordering::Relaxed) == before && ticks().wrapping_sub(t0) < 50 { arch::idle_once(); }
    let got = IRQ_COUNT.load(Ordering::Relaxed) > before;
    core::ptr::write_volatile((bar + 0x64) as *mut u32, 1); // reconhece no dispositivo
    crate::arch::x86_64::msi::disable(&mut KernelDevices, bdf);
    IRQ_PENDING.store(false, Ordering::Release);
    IRQ_WAKE.store(false, Ordering::Release);
    if got { kprintln!("[MSI] autoteste (QEMU edu): interrupcao recebida em {} ms: OK", ticks().wrapping_sub(t0)); }
    else { kprintln!("[MSI] autoteste (QEMU edu): interrupcao NAO chegou em 50 ms: FALHOU"); }
}}

pub fn init_fb_window() -> u64 {
    let w = framebuffer().map_or(0, |f| crate::platform::pci::fb_aperture_window(&mut KernelDevices, f.addr));
    crate::mem::paging::FB_WINDOW.store(w, core::sync::atomic::Ordering::Relaxed);
    w
}
pub fn pci_find(vendor: u16, device: u16) -> Option<u16> { crate::platform::pci::find(&mut KernelDevices, vendor, device, 0) }

/// C3.171: sonda somente leitura da Intel HD Graphics 615. Nao altera BARs, clocks, pipes ou links eDP.
pub fn intel_display_probe() {
    // C3.172: primeiro enumera controladores VGA/display em todos os 256 barramentos.
    // Leitura PCI somente; nao mede BAR escrevendo mascara e nao habilita decodificacao.
    let mut displays = 0u32;
    for bus in 0..crate::platform::pci::MAX_BUS {
        for dev in 0..32u16 {
            let f0 = crate::platform::pci::bdf(bus, dev, 0);
            if crate::platform::pci::id_of(&mut KernelDevices, f0).is_none() { continue; }
            let multi = KernelDevices.cfg_read(f0, 0x0C) >> 16 & 0x80 != 0;
            for func in 0..if multi { 8u16 } else { 1u16 } {
                let bdf = crate::platform::pci::bdf(bus, dev, func);
                let Some((vendor, device)) = crate::platform::pci::id_of(&mut KernelDevices, bdf) else { continue; };
                let class = KernelDevices.cfg_read(bdf, 0x08);
                if class >> 24 == 0x03 {
                    displays += 1;
                    kprintln!("[DISPLAY-PCI] {:02x}:{:02x}.{} {:04x}:{:04x} class={:02x}:{:02x}:{:02x}",
                        bus, dev, func, vendor, device, class >> 24, (class >> 16) & 0xff, (class >> 8) & 0xff);
                }
            }
        }
    }
    kprintln!("[DISPLAY-PCI] controladores de video encontrados: {} (varredura 0..255)", displays);
    let Some(bdf) = crate::platform::pci::find(&mut KernelDevices, 0x8086, 0x591E, 0) else {
        kprintln!("[INTEL-DISPLAY] Intel HD 615 8086:591E nao encontrada; framebuffer do firmware preservado");
        return;
    };
    let class = KernelDevices.cfg_read(bdf, 0x08);
    let command = KernelDevices.cfg_read(bdf, 0x04) as u16;
    let bar0 = KernelDevices.cfg_read(bdf, 0x10);
    let bar1 = KernelDevices.cfg_read(bdf, 0x14);
    let bar2 = KernelDevices.cfg_read(bdf, 0x18);
    let (bar3, bar4, bar5) = (KernelDevices.cfg_read(bdf, 0x1C), KernelDevices.cfg_read(bdf, 0x20), KernelDevices.cfg_read(bdf, 0x24));
    let gmch = KernelDevices.cfg_read(bdf, 0x50);
    kprintln!("[INTEL-DISPLAY] Intel HD Graphics 615 8086:591E em {:02x}:{:02x}.{}", bdf >> 8, (bdf >> 3) & 31, bdf & 7);
    kprintln!("[INTEL-DISPLAY] class={:02x}:{:02x}:{:02x} command={:#06x}", class >> 24, (class >> 16) & 0xff, (class >> 8) & 0xff, command);
    kprintln!("[INTEL-DISPLAY] BAR0={:#010x} BAR1={:#010x} BAR2={:#010x} (somente leitura)", bar0, bar1, bar2);
    // C3.173: validacao das BARs (somente leitura: nada e medido nem escrito)
    let chk = crate::platform::intel_display::check_bars([bar0, bar1, bar2, bar3, bar4, bar5], command);
    kprintln!("[INTEL-DISPLAY] BARs {}: GTTMMADR={:#x} GMADR={:#x} IOBAR={:#x} decodificacao de memoria {} | GMCH_CTL={:#010x} (memoria roubada {} MiB)",
        if chk.ok { "validas" } else { "INVALIDAS" }, chk.gttmmadr.unwrap_or(0), chk.gmadr.unwrap_or(0), chk.iobar.unwrap_or(0),
        if chk.mem_decode { "ligada" } else { "DESLIGADA" }, gmch, ((gmch >> 8) & 0xFF) * 32);
    kprintln!("[INTEL-DISPLAY] PCI detectada; driver de memoria/GT e AUX/eDP ainda nao inicializados pelo kernel: o driver de exibicao (AUX, EDID, enlace, modeset) roda em Ring 3 (gpucore/fer-gui)");
}
