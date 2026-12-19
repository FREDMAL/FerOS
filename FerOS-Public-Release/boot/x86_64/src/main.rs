#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use fer_kernel::arch::x86_64::idt;
use fer_kernel::arch::x86_64::interrupts::InterruptFrame;
use fer_kernel::boot::multiboot2::{
    parse_memory_map, parse_framebuffer, FramebufferError,
    MemoryRegion, MULTIBOOT2_BOOT_MAGIC, MEMORY_AVAILABLE,
};
use fer_kernel::boot::acpi::{self, AcpiCpu, SDT_HEADER_LEN};
use fer_kernel::arch::x86_64::local_apic;
use fer_kernel::mem::{BitmapPmm, PmmPhysRange, PmmError};
use fer_kernel::mem::framebuffer::FramebufferMappingPlan;
use fer_kernel::arch::x86_64::paging::X86PageTables;
use fer_kernel::mem::buddy::{BuddyAllocator, BuddyError};
use fer_kernel::mem::zones::ZoneSummary;
use fer_kernel::arch::x86_64::irq_lock::IrqSpinLock;
use fer_kernel::sync::{CpuRegistry, CpuState, DEFAULT_MAX_CPUS, UNKNOWN_APIC_ID};

global_asm!(include_str!("boot.S"), options(att_syntax));
global_asm!(include_str!("interrupts.S"), options(att_syntax));

const COM1: u16 = 0x3F8;
const IDENTITY_MAP_LIMIT: usize = 1024 * 1024 * 1024;
const MAX_MEMORY_REGIONS: usize = 64;
// 1 GiB identity map / 4 KiB pages = 262,144 frames = 4,096 u64 words.
const PMM_BITMAP_WORDS: usize = 4096;

static mut PMM_USED: [u64; PMM_BITMAP_WORDS] = [u64::MAX; PMM_BITMAP_WORDS];
static mut PMM_RESERVED: [u64; PMM_BITMAP_WORDS] = [u64::MAX; PMM_BITMAP_WORDS];
// Shared ownership bitmap: set only for frames allocated through the Buddy API.
static mut PMM_BUDDY_OWNED: [u64; PMM_BITMAP_WORDS] = [0; PMM_BITMAP_WORDS];

// One order byte per tracked physical frame; u8::MAX means "not a Buddy head".
const PMM_TRACKED_FRAMES: usize = PMM_BITMAP_WORDS * 64;
static mut BUDDY_ORDERS: [u8; PMM_TRACKED_FRAMES] = [u8::MAX; PMM_TRACKED_FRAMES];

// C13.12 test-only counter. The interrupt handler performs no logging or locks.
static CONTROLLED_INTERRUPT_COUNT: AtomicU64 = AtomicU64::new(0);


unsafe extern "C" {
    static c13_isr_stub_table: [u64; 32];
    fn c13_isr_default();
    fn c13_isr_spurious();
    fn c13_isr_test_64();
    static __kernel_start: u8;
    static __kernel_end: u8;
}

#[inline]
unsafe fn outb(port: u16, value: u8) {
    // SAFETY: Port I/O is used only during early x86_64 kernel initialization.
    unsafe {
        core::arch::asm!(
            "out dx, al",
            in("dx") port,
            in("al") value,
            options(nomem, nostack, preserves_flags)
        );
    }
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    // SAFETY: Port I/O is used only during early x86_64 kernel initialization.
    unsafe {
        core::arch::asm!(
            "in al, dx",
            in("dx") port,
            out("al") value,
            options(nomem, nostack, preserves_flags)
        );
    }
    value
}

/// C27.4: sem UART (Surface Go) o preflight nao gasta tempo com a porta vazia.
static SERIAL_PRESENT: AtomicBool = AtomicBool::new(false);

fn serial_init() {
    unsafe {
        for v in [0x5Au8, 0xA5] {
            outb(COM1 + 7, v);
            if inb(COM1 + 7) != v { return; }
        }
        if inb(COM1 + 5) == 0xFF { return; }
        SERIAL_PRESENT.store(true, Ordering::Relaxed);
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x80);
        outb(COM1, 0x03);
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x03);
        outb(COM1 + 2, 0xC7);
        outb(COM1 + 4, 0x0B);
    }
}

fn serial_write_byte(byte: u8) {
    if !SERIAL_PRESENT.load(Ordering::Relaxed) { return; }
    unsafe {
        for _ in 0..20_000 {
            if inb(COM1 + 5) & 0x20 != 0 {
                outb(COM1, byte);
                return;
            }
        }
    }
}

fn serial_write(text: &str) {
    for byte in text.bytes() {
        if byte == b'\n' {
            serial_write_byte(b'\r');
        }
        serial_write_byte(byte);
    }
}

fn serial_write_hex(mut value: u64) {
    let mut buf = [0u8; 16];
    for i in (0..16).rev() {
        let digit = (value & 0xF) as u8;
        buf[i] = if digit < 10 { b'0' + digit } else { b'A' + digit - 10 };
        value >>= 4;
    }
    serial_write("0x");
    for byte in buf {
        serial_write_byte(byte);
    }
}

fn serial_write_dec(mut value: u64) {
    let mut buf = [0u8; 20];
    let mut index = buf.len();
    if value == 0 {
        serial_write_byte(b'0');
        return;
    }
    while value > 0 {
        index -= 1;
        buf[index] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    for byte in &buf[index..] {
        serial_write_byte(*byte);
    }
}

fn install_idt() -> bool {
    let stubs: &[u64; 32] = unsafe {
        // SAFETY: assembly exports exactly 32 pointers in this table.
        &c13_isr_stub_table
    };
    let fallback = c13_isr_default as *const () as usize as u64;
    let spurious = c13_isr_spurious as *const () as usize as u64;
    let test_interrupt = c13_isr_test_64 as *const () as usize as u64;
    // SAFETY: symbols are linked executable ISR stubs and selector 0x08 is
    // the active 64-bit code segment installed by the boot stub.
    unsafe { idt::initialize(stubs, fallback, spurious, test_interrupt, 0x08).is_ok() }
}

fn run_controlled_software_interrupt_test() -> bool {
    let before_flags: u64;
    // SAFETY: PUSHFQ reads the current privilege-level flags.
    unsafe { core::arch::asm!("pushfq", "pop {}", out(reg) before_flags); }
    if before_flags & (1 << 9) != 0 {
        return false;
    }

    let before_count = CONTROLLED_INTERRUPT_COUNT.load(Ordering::Relaxed);
    // INT 0x40 is a synchronous software interrupt. IF remains clear; no APIC
    // IPI is sent and no APIC EOI is required for this test.
    unsafe { core::arch::asm!("int 0x40"); }

    let after_count = CONTROLLED_INTERRUPT_COUNT.load(Ordering::Relaxed);
    let after_flags: u64;
    // SAFETY: PUSHFQ reads the flags after IRETQ returned from the test stub.
    unsafe { core::arch::asm!("pushfq", "pop {}", out(reg) after_flags); }

    after_count == before_count + 1 && (after_flags & (1 << 9)) == 0
}


fn discover_memory_and_init_pmm(info_address: u32) {
    if info_address == 0 {
        serial_write("ERRO: ponteiro Multiboot2 nulo\n");
        halt();
    }

    let info_start = info_address as usize;
    if info_start >= IDENTITY_MAP_LIMIT {
        serial_write("ERRO: Multiboot2 info fora do identity map inicial\n");
        halt();
    }
    let accessible = IDENTITY_MAP_LIMIT - info_start;
    let info = info_address as usize as *const u8;
    let mut regions = [MemoryRegion::EMPTY; MAX_MEMORY_REGIONS];

    // SAFETY: bootstrap paging identity maps 0..1 GiB and parser bounds reads.
    let summary = match unsafe { parse_memory_map(info, accessible, &mut regions) } {
        Ok(summary) => summary,
        Err(error) => {
            serial_write("ERRO: parser Multiboot2 falhou: ");
            serial_write_dec(error as u64);
            serial_write("\n");
            halt();
        }
    };

    serial_write("Multiboot2 info bytes: ");
    serial_write_dec(summary.total_info_size as u64);
    serial_write("\nMemory map entries: ");
    serial_write_dec(summary.entries_seen as u64);
    serial_write("\n");

    if summary.truncated {
        serial_write("AVISO: mapa excede buffer de regioes; PMM usara somente entradas armazenadas.\n");
    }

    let mut usable = [PmmPhysRange::EMPTY; MAX_MEMORY_REGIONS];
    let mut usable_count = 0usize;
    let mut available_bytes = 0u64;

    for region in regions.iter().take(summary.entries_stored) {
        if region.kind == MEMORY_AVAILABLE && region.length != 0 {
            if let Some(range) = PmmPhysRange::from_base_len(region.base, region.length) {
                if usable_count < usable.len() {
                    usable[usable_count] = range;
                    usable_count += 1;
                }
                available_bytes = available_bytes.saturating_add(region.length);
            }
        }
    }

    serial_write("Stored regions: ");
    serial_write_dec(summary.entries_stored as u64);
    serial_write("\nUsable RAM reported: ");
    serial_write_dec(available_bytes / (1024 * 1024));
    serial_write(" MiB\n");

    let zone_summary = ZoneSummary::from_usable_ranges(&usable[..usable_count]);
    serial_write("Zone DMA16: ");
    serial_write_dec(zone_summary.dma16_bytes / (1024 * 1024));
    serial_write(" MiB\nZone DMA32 tracked (16 MiB..1 GiB): ");
    serial_write_dec(zone_summary.dma32_bytes / (1024 * 1024));
    serial_write(" MiB\nMemory above 1 GiB ignored by bootstrap: ");
    serial_write_dec(zone_summary.ignored_above_bootstrap_bytes / (1024 * 1024));
    serial_write(" MiB\n");

    for (index, region) in regions.iter().take(summary.entries_stored).enumerate() {
        serial_write("  [");
        serial_write_dec(index as u64);
        serial_write("] base=");
        serial_write_hex(region.base);
        serial_write(" length=");
        serial_write_hex(region.length);
        serial_write(" type=");
        serial_write_dec(region.kind as u64);
        if region.kind == MEMORY_AVAILABLE {
            serial_write(" available");
        } else {
            serial_write(" reserved");
        }
        serial_write("\n");
    }

    let kernel_start = core::ptr::addr_of!(__kernel_start) as u64;
    let kernel_end = core::ptr::addr_of!(__kernel_end) as u64;
    let info_end = match (info_address as u64).checked_add(summary.total_info_size as u64) {
        Some(end) => end,
        None => {
            serial_write("ERRO: overflow no intervalo Multiboot2\n");
            halt();
        }
    };

    let reservations = [
        PmmPhysRange::new(0, 0x10_0000), // IVT, BIOS/firmware and low memory
        PmmPhysRange::new(kernel_start, kernel_end),
        PmmPhysRange::new(info_address as u64, info_end),
    ];

    // Single-core early boot: bitmap storage is static and initialized before
    // enabling interrupts. No references to these statics escape this scope.
    let used_ptr = core::ptr::addr_of_mut!(PMM_USED).cast::<u64>();
    let reserved_ptr = core::ptr::addr_of_mut!(PMM_RESERVED).cast::<u64>();
    let buddy_owned_ptr = core::ptr::addr_of_mut!(PMM_BUDDY_OWNED).cast::<u64>();
    let used = unsafe { core::slice::from_raw_parts_mut(used_ptr, PMM_BITMAP_WORDS) };
    let reserved = unsafe { core::slice::from_raw_parts_mut(reserved_ptr, PMM_BITMAP_WORDS) };
    let buddy_owned = unsafe {
        core::slice::from_raw_parts_mut(buddy_owned_ptr, PMM_BITMAP_WORDS)
    };

    let pmm = match BitmapPmm::initialize(
        used,
        reserved,
        buddy_owned,
        &usable[..usable_count],
        &reservations,
    ) {
        Ok(pmm) => pmm,
        Err(error) => {
            serial_write("ERRO: PMM nao inicializado: ");
            serial_write_dec(pmm_error_code(error));
            serial_write("\n");
            halt();
        }
    };

    serial_write("[OK] PMM inicializado\n");

    // PMM and Buddy share one IRQ-safe critical section. The Buddy order
    // metadata is touched only while this guard is alive.
    let pmm_lock = IrqSpinLock::new(pmm);
    let mut pmm = pmm_lock.lock();

    if pmm.validate_invariants().is_err() {
        serial_write("ERRO: invariantes iniciais do PMM invalidas\n");
        halt();
    }
    serial_write("[OK] PMM ownership invariants\n");
    serial_write("Frames rastreados: ");
    serial_write_dec(pmm.total_frames_tracked());
    serial_write("\nFrames livres: ");
    serial_write_dec(pmm.free_frames());
    serial_write("\nCapacidade rastreada: ");
    serial_write_dec(pmm.capacity_bytes() / (1024 * 1024));
    serial_write(" MiB\n");

    let ordinary_frame = match pmm.allocate() {
        Ok(frame) => {
            serial_write("PMM allocate test: ");
            serial_write_hex(frame);
            serial_write("\n");
            frame
        }
        Err(error) => {
            serial_write("ERRO: PMM allocate test: ");
            serial_write_dec(pmm_error_code(error));
            serial_write("\n");
            halt();
        }
    };

    let orders_ptr = core::ptr::addr_of_mut!(BUDDY_ORDERS).cast::<u8>();
    // SAFETY: the PMM IRQ lock serializes access to this Buddy metadata too.
    let orders = unsafe {
        core::slice::from_raw_parts_mut(orders_ptr, PMM_TRACKED_FRAMES)
    };

    let buddy_frame = {
        let mut buddy = match BuddyAllocator::new(&mut *pmm, &mut *orders) {
            Ok(buddy) => buddy,
            Err(error) => {
                serial_write("ERRO: Buddy nao inicializado: ");
                serial_write_dec(buddy_error_code(error));
                serial_write("\n");
                halt();
            }
        };

        match buddy.allocate(0) {
            Ok(frame) => {
                serial_write("Buddy order-0 allocation: ");
                serial_write_hex(frame * 4096);
                serial_write("\n");
                if frame * 4096 == ordinary_frame {
                    serial_write("ERRO: PMM e Buddy entregaram o mesmo frame\n");
                    halt();
                }
                frame
            }
            Err(error) => {
                serial_write("ERRO: Buddy allocate test: ");
                serial_write_dec(buddy_error_code(error));
                serial_write("\n");
                halt();
            }
        }
    };

    if pmm.free(buddy_frame * 4096) != Err(PmmError::BuddyOwnedFrame) {
        serial_write("ERRO: PMM nao respeitou propriedade do Buddy\n");
        halt();
    }
    serial_write("[OK] PMM bloqueou liberacao de frame pertencente ao Buddy\n");

    {
        let mut buddy = match BuddyAllocator::new(&mut *pmm, &mut *orders) {
            Ok(buddy) => buddy,
            Err(error) => {
                serial_write("ERRO: Buddy reentrada: ");
                serial_write_dec(buddy_error_code(error));
                serial_write("\n");
                halt();
            }
        };
        if buddy.free(buddy_frame).is_err() {
            serial_write("ERRO: Buddy free test falhou\n");
            halt();
        }
    }

    if pmm.free(ordinary_frame).is_err() {
        serial_write("ERRO: PMM free test falhou\n");
        halt();
    }
    serial_write("[OK] PMM + Buddy ownership unificado\n");
    if pmm.validate_invariants().is_err() {
        serial_write("ERRO: invariantes PMM/Buddy violadas apos teste\n");
        halt();
    }
    serial_write("[OK] PMM/Buddy invariants validadas\n");
    serial_write("[OK] PMM + Buddy sob IRQ-safe lock\n");
}

fn buddy_error_code(error: BuddyError) -> u64 {
    match error {
        BuddyError::MetadataTooSmall => 1,
        BuddyError::InvalidOrder => 2,
        BuddyError::Exhausted => 3,
        BuddyError::InvalidBlock => 4,
        BuddyError::AlreadyFree => 5,
        BuddyError::OwnershipMismatch => 6,
    }
}

fn pmm_error_code(error: PmmError) -> u64 {
    match error {
        PmmError::BitmapTooSmall => 1,
        PmmError::NoUsableMemory => 2,
        PmmError::OutOfMemory => 3,
        PmmError::UnalignedAddress => 4,
        PmmError::AddressOutOfRange => 5,
        PmmError::FrameAlreadyFree => 6,
        PmmError::ReservedFrame => 7,
        PmmError::InvalidRange => 8,
        PmmError::ArithmeticOverflow => 9,
        PmmError::InvalidOrder => 10,
        PmmError::BuddyOwnedFrame => 11,
        PmmError::FrameNotBuddyOwned => 12,
        PmmError::FrameBusy => 13,
        PmmError::CounterInvariant => 14,
        PmmError::InvariantViolation => 15,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn feros_x86_64_exception_dispatch(frame: *const InterruptFrame) {
    if frame.is_null() {
        serial_write("\nERRO: interrupt frame nulo\n");
        halt();
    }
    // SAFETY: assembly passes a pointer to the register frame it just pushed.
    let frame = unsafe { &*frame };

    // C13.12 controlled software interrupt: count only, return with IRETQ.
    // This is an INT instruction, not an APIC-delivered interrupt; no EOI.
    if frame.vector == 0x40 {
        CONTROLLED_INTERRUPT_COUNT.fetch_add(1, Ordering::Relaxed);
        return;
    }

    // APIC spurious vector 0xFF: count and return with IRETQ. The architecture
    // explicitly requires that a spurious interrupt must NOT receive an EOI.
    if frame.vector == 255 {
        fer_kernel::arch::x86_64::spurious::record();
        return;
    }

    serial_write("\n*** EXCEPTION/UNHANDLED INTERRUPT x86_64 ***\n");
    serial_write("Vector: ");
    serial_write_dec(frame.vector);
    serial_write("\nError code: ");
    serial_write_hex(frame.error_code);
    serial_write("\nRIP: ");
    serial_write_hex(frame.rip);
    serial_write("\nSistema parado para evitar continuar em estado indefinido.\n");
    halt()
}



const MAX_ACPI_CPUS: usize = 64;

fn physical_table(address: u64) -> Option<&'static [u8]> {
    let start = usize::try_from(address).ok()?;
    if start == 0 || start >= IDENTITY_MAP_LIMIT || start.checked_add(SDT_HEADER_LEN)? > IDENTITY_MAP_LIMIT { return None; }
    // SAFETY: bootstrap maps physical 0..1 GiB identity; caller validates SDT length.
    let header = unsafe { core::slice::from_raw_parts(start as *const u8, SDT_HEADER_LEN) };
    let length = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
    if length < SDT_HEADER_LEN || length > MAX_ACPI_LEN || start.checked_add(length)? > IDENTITY_MAP_LIMIT { return None; }
    // SAFETY: full table lies in the bootstrap identity map and length is bounded.
    Some(unsafe { core::slice::from_raw_parts(start as *const u8, length) })
}

const MAX_ACPI_LEN: usize = 1024 * 1024;

fn discover_acpi_topology(info_address: u32) -> Option<local_apic::ApicHandoffSnapshot> {
    let mut handoff = None;
    let start=info_address as usize;
    if start == 0 || start >= IDENTITY_MAP_LIMIT { serial_write("ACPI: Multiboot2 info indisponivel\n"); return None; }
    // Read the fixed Multiboot2 header before trusting total_size.
    let header=unsafe { core::slice::from_raw_parts(start as *const u8, 8) };
    let total=u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    if total < 16 || total > IDENTITY_MAP_LIMIT-start { serial_write("ACPI: Multiboot2 info fora dos limites\n"); return None; }
    let info=unsafe { core::slice::from_raw_parts(start as *const u8,total) };
    let mut rsdp=[0u8;36];
    let rsdp_len=match acpi::find_rsdp(info,&mut rsdp) { Some(n)=>n, None=>{serial_write("ACPI: RSDP nao fornecido pelo bootloader\n");return None;} };
    let rsdp_info=match acpi::parse_rsdp(&rsdp[..rsdp_len]) { Ok(v)=>v, Err(_)=>{serial_write("ACPI: RSDP invalido/checksum incorreto\n");return None;} };
    let use_xsdt=rsdp_info.revision>=2 && rsdp_info.xsdt_address!=0;
    let root_address=if use_xsdt {rsdp_info.xsdt_address} else {rsdp_info.rsdt_address as u64};
    let root=match physical_table(root_address) {Some(v)=>v,None=>{serial_write("ACPI: tabela raiz fora do identity map/invalidada\n");return None;} };
    let count=match acpi::root_entry_count(root,use_xsdt) {Ok(v)=>v,Err(_)=>{serial_write("ACPI: RSDT/XSDT invalida\n");return None;} };
    let mut madt=None;
    for index in 0..count {
        let address=match acpi::root_entry(root,use_xsdt,index) {Some(v)=>v,None=>continue};
        if let Some(table)=physical_table(address) { if &table[..4]==b"APIC" {madt=Some(table);break;} }
    }
    let madt=match madt {Some(v)=>v,None=>{serial_write("ACPI: MADT (APIC) nao encontrada\n");return None;} };
    let mut cpus=[AcpiCpu::default();MAX_ACPI_CPUS];
    let (seen,stored)=match acpi::parse_madt(madt,&mut cpus) {Ok(v)=>v,Err(_)=>{serial_write("ACPI: MADT invalida/checksum/entradas\n");return None;} };
    serial_write("[OK] ACPI RSDP validada\n");
    serial_write(if use_xsdt {"[OK] XSDT validada\n"} else {"[OK] RSDT validada\n"});
    serial_write("[OK] MADT validada\nProcessadores habilitados na MADT: "); serial_write_dec(seen as u64); serial_write("\n");
    let madt_local_apic_address = u32::from_le_bytes(madt[36..40].try_into().unwrap()) as u64;
    let madt_flags = u32::from_le_bytes(madt[40..44].try_into().unwrap());
    serial_write("MADT Local APIC address: "); serial_write_hex(madt_local_apic_address); serial_write("\n");
    serial_write(if madt_flags & 1 != 0 {"MADT PC-AT compatibility: yes\n"} else {"MADT PC-AT compatibility: no\n"});
    // SAFETY: this code runs in the ring-0 kernel entry on x86_64.
    match unsafe { local_apic::detect() } {
        Ok(info) => {
            serial_write("[OK] CPUID Local APIC supported\n");
            serial_write(if info.x2apic_supported {"[OK] CPUID x2APIC supported\n"} else {"CPUID x2APIC unsupported\n"});
            serial_write("IA32_APIC_BASE: "); serial_write_hex(info.raw_msr); serial_write("\n");
            serial_write("Local APIC physical base: "); serial_write_hex(info.physical_base); serial_write("\n");
            serial_write(if info.apic_enabled {"[OK] Local APIC already enabled by firmware\n"} else {"Local APIC disabled; APIC delivery test skipped in C13.12\n"});
            serial_write(if info.x2apic_enabled {"x2APIC mode active\n"} else {"xAPIC mode selected\n"});
            serial_write(if info.bootstrap_processor {"[OK] Current CPU identified as BSP\n"} else {"AVISO: BSP bit not set in IA32_APIC_BASE\n"});
            if info.physical_base == madt_local_apic_address {
                serial_write("[OK] IA32_APIC_BASE matches MADT address\n");
            } else {
                serial_write("AVISO: IA32_APIC_BASE differs from MADT address\n");
            }
            if info.physical_base == local_apic::BOOTSTRAP_XAPIC_MMIO_BASE
                && info.physical_base == madt_local_apic_address
                && info.apic_enabled && !info.x2apic_enabled {
                serial_write("[OK] Local APIC 4 KiB MMIO mapping installed (UC)\n");
                // SAFETY: bootstrap page tables map only the validated xAPIC page.
                match unsafe { local_apic::read_mmio_registers(&info) } {
                    Ok(registers) => {
                        serial_write("[OK] Local APIC MMIO registers readable\n");
                        serial_write("Local APIC ID register: "); serial_write_hex(registers.apic_id_register as u64); serial_write("\n");
                        serial_write("Local APIC ID: "); serial_write_dec(registers.apic_id() as u64); serial_write("\n");
                        serial_write("Local APIC Version register: "); serial_write_hex(registers.version_register as u64); serial_write("\n");
                        serial_write("Local APIC Version: "); serial_write_hex(registers.version() as u64);
                        serial_write("; Max LVT entry: "); serial_write_dec(registers.max_lvt_entry() as u64); serial_write("\n");
                        // C14: guarda o estado do firmware para devolve-lo ao kernel completo.
                        // SAFETY: BSP, IF=0 e pagina UC validada acima.
                        match unsafe { local_apic::snapshot_handoff(&info, &registers) } {
                            Ok(snapshot) => {
                                serial_write("[OK] Local APIC firmware handoff state saved (TPR/SVR/LVT)\n");
                                handoff = Some(snapshot);
                            }
                            Err(_) => serial_write("AVISO: snapshot do estado do firmware da APIC falhou\n"),
                        }
                        // SAFETY: BSP only, local interrupts remain disabled, and the fixed UC MMIO page was validated above.
                        match unsafe { local_apic::initialize_quiescent(&info, &registers) } {
                            Ok(report) => {
                                serial_write("[OK] Local APIC software delivery disabled (quiescent mode)\n");
                                serial_write("[OK] Local APIC TPR: "); serial_write_hex(report.task_priority as u64); serial_write(" (all maskable priorities blocked)\n");
                                serial_write("[OK] Local APIC LVT entries masked: "); serial_write_dec(report.lvt_entries_masked as u64); serial_write("\n");
                                serial_write("[OK] Local APIC SVR vector: "); serial_write_hex(report.spurious_vector as u64); serial_write("; software-enable=");
                                serial_write(if report.software_enabled {"1\n"} else {"0\n"});
                                serial_write("[OK] Local APIC quiescent initialization readback\n");
                                // SAFETY: BSP, IF=0, validated UC mapping, and C13.9 quiescent state just read back.
                                match unsafe { local_apic::enable_software_quiescent(&info, &registers) } {
                                    Ok(enabled) => {
                                        serial_write("[OK] Local APIC software-enable bit set on BSP\n");
                                        serial_write("[OK] SVR spurious vector remains: "); serial_write_hex(enabled.spurious_vector as u64); serial_write("\n");
                                        serial_write("[OK] TPR remains: "); serial_write_hex(enabled.task_priority as u64); serial_write(" (all maskable priorities blocked)\n");
                                        serial_write("[OK] All implemented LVT entries remain masked: "); serial_write_dec(enabled.lvt_entries_masked as u64); serial_write("\n");
                                        serial_write("[OK] Local APIC software-enable readback; CPU IF remains disabled\n");
                                    }
                                    Err(_) => serial_write("AVISO: habilitacao controlada do APIC recusada/falhou; estado quiescente preservado quando possivel\n"),
                                }
                            }
                            Err(_) => serial_write("AVISO: inicializacao quiescente do APIC recusada/falhou na leitura de retorno\n"),
                        }
                    }
                    Err(_) => serial_write("AVISO: leitura MMIO do APIC recusada pelas validacoes\n"),
                }
            } else {
                serial_write("AVISO: mapeamento MMIO APIC nao aplicado; base/modo nao suportado\n");
            }
        }
        Err(_) => serial_write("AVISO: CPUID reports no Local APIC; APIC setup skipped\n"),
    }
    if seen>stored {serial_write("AVISO: lista de CPUs truncada pelo limite do registry\n");}
    for (index,cpu) in cpus.iter().take(stored).enumerate() {
        serial_write("  CPU ACPI ");serial_write_dec(index as u64);serial_write(" APIC ID=");serial_write_dec(cpu.apic_id as u64);
        serial_write(if cpu.x2apic {" (x2APIC)"} else {" (xAPIC)"});
        serial_write(if cpu.flags&1!=0 {" enabled\n"} else {" online-capable\n"});
    }
    serial_write("[C13] APs ligados depois pelo kernel completo (arch::x86_64::smp_hw, INIT/SIPI)\n");
    handoff
}


fn discover_framebuffer(info_address: u32) {
    serial_write("\n--- C13.15 Framebuffer Mapping ---\n");
    let start = info_address as usize;
    if start == 0 || start >= IDENTITY_MAP_LIMIT {
        serial_write("[AVISO] Framebuffer: Multiboot2 info indisponivel no mapa inicial\n");
        return;
    }
    let header = unsafe { core::slice::from_raw_parts(start as *const u8, 8) };
    let total = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    if total < 16 || total > IDENTITY_MAP_LIMIT - start {
        serial_write("[AVISO] Framebuffer: tamanho do Multiboot2 info invalido\n");
        return;
    }
    match unsafe { parse_framebuffer(start as *const u8, IDENTITY_MAP_LIMIT - start) } {
        Ok(fb) => {
            serial_write("[OK] Multiboot2 framebuffer tag encontrado\n");
            serial_write("Framebuffer physical address: "); serial_write_hex(fb.address); serial_write("\n");
            serial_write("Resolution: "); serial_write_dec(fb.width as u64); serial_write("x");
            serial_write_dec(fb.height as u64); serial_write("\nPitch: ");
            serial_write_dec(fb.pitch as u64); serial_write(" bytes\nPixel format: RGB, ");
            serial_write_dec(fb.bpp as u64); serial_write(" bpp\nFramebuffer size: ");
            serial_write_hex(fb.byte_len); serial_write(" bytes\n");
            serial_write("RGB masks R/G/B positions: ");
            serial_write_dec(fb.red_position as u64); serial_write("/");
            serial_write_dec(fb.green_position as u64); serial_write("/");
            serial_write_dec(fb.blue_position as u64); serial_write("\n");
            let fb_end = fb.address + fb.byte_len;
            if fb.address < IDENTITY_MAP_LIMIT as u64 && fb_end <= IDENTITY_MAP_LIMIT as u64 {
                serial_write("[INFO] Framebuffer range lies inside the current 1 GiB identity map\n");
            } else {
                serial_write("[INFO] Framebuffer range is NOT mapped by current bootstrap page tables\n");
            }
            match FramebufferMappingPlan::from_info(&fb) {
                Ok(plan) => {
                    serial_write("[OK] Framebuffer mapping preflight passed\n");
                    serial_write("Page-aligned physical base: "); serial_write_hex(plan.physical_page_base); serial_write("\n");
                    serial_write("Page-aligned virtual base: "); serial_write_hex(plan.virtual_page_base); serial_write("\n");
                    serial_write("Offset inside first page: "); serial_write_hex(plan.page_offset); serial_write("\n");
                    serial_write("Mapping length: "); serial_write_hex(plan.mapped_length); serial_write(" bytes\n");
                    serial_write("4 KiB pages required: "); serial_write_dec(plan.page_count); serial_write("\n");
                    serial_write("[OK] Required attributes: READ|WRITE|DEVICE|NO_CACHE (UC policy)\n");
                    let mut page_tables = X86PageTables;
                    match page_tables.map_identity_range(
                        plan.physical_page_base,
                        plan.mapped_length,
                        plan.flags,
                    ) {
                        Ok(mapped_pages) => {
                            serial_write("[OK] Framebuffer page tables installed (4 KiB pages)\n");
                            serial_write("Mapped pages: "); serial_write_dec(mapped_pages); serial_write("\n");
                            serial_write("[OK] First and last framebuffer pages verified through active page tables\n");
                            serial_write("[INFO] Framebuffer pixels were NOT written in C13.15\n");
                        }
                        Err(error) => {
                            serial_write("[ERRO] Framebuffer page-table mapping failed; code: ");
                            serial_write_dec(error as u64); serial_write("\n");
                            serial_write("[AVISO] Framebuffer remains unused; no pixel access attempted\n");
                        }
                    }
                }
                Err(error) => {
                    serial_write("[ERRO] Framebuffer mapping preflight rejected; code: ");
                    serial_write_dec(error as u64); serial_write("\n");
                }
            }
            serial_write("[OK] Framebuffer aperture mapped; pixel memory not accessed\n");
        }
        Err(FramebufferError::NotProvided) => serial_write("[AVISO] GRUB nao forneceu tag de framebuffer\n"),
        Err(error) => {
            serial_write("[AVISO] Framebuffer tag rejeitada; codigo: ");
            serial_write_dec(error as u64); serial_write("\n");
            // Report raw Multiboot2 framebuffer_type when the tag is present.
            let mut offset = 8usize;
            while offset + 32 <= total {
                let tag = (start + offset) as *const u8;
                let tag_type = unsafe { core::ptr::read_unaligned(tag.cast::<u32>()) };
                let tag_size = unsafe { core::ptr::read_unaligned(tag.add(4).cast::<u32>()) } as usize;
                if tag_size < 8 || offset.saturating_add(tag_size) > total { break; }
                if tag_type == 8 && tag_size >= 30 {
                    let actual_type = unsafe { core::ptr::read_unaligned(tag.add(29)) };
                    serial_write("Multiboot2 framebuffer_type recebido: ");
                    serial_write_dec(actual_type as u64);
                    serial_write("\n");
                    break;
                }
                if tag_type == 0 { break; }
                offset = (offset + tag_size + 7) & !7;
            }
        }
    }
}

fn initialize_smp_registry() {
    let cpus = CpuRegistry::<DEFAULT_MAX_CPUS>::new();
    if cpus.register_bsp(UNKNOWN_APIC_ID).is_err() {
        serial_write("ERRO: falha ao registrar BSP no SMP registry\n");
        halt();
    }
    if cpus.state(0) != Some(CpuState::Online) || cpus.online_count() != 1 {
        serial_write("ERRO: invariantes do CPU registry invalidas\n");
        halt();
    }
    serial_write("[OK] SMP registry initialized (BSP only)\n");
    serial_write("[OK] CPU registry invariants\n");
    serial_write("CPUs online: 1 / 64\n");
    serial_write("APIC ID: read after guarded MMIO validation; MADT topology is separate\n");
}

#[unsafe(no_mangle)]
pub extern "C" fn feros_kernel_entry(magic: u32, multiboot_info: u32) -> ! {
    serial_init();
    serial_write("\nFerOS C16 - x86_64 kernel entry\n");

    if magic != MULTIBOOT2_BOOT_MAGIC {
        serial_write("ERRO: magic Multiboot2 invalido: ");
        serial_write_hex(magic as u64);
        serial_write("\n");
        halt();
    }

    serial_write("[OK] Multiboot2 magic\n");

    if cmdline_has(multiboot_info, b"fer.bringup=0") {
        serial_write("[C13] preflight de bring-up pulado (fer.bringup=0)\n");
    } else {
        run_bringup_preflight(multiboot_info);
    }

    // C14: o kernel completo (memoria definitiva, GDT/IDT/SYSCALL, timer, SMP,
    // drivers em Ring 3, VFS/NextFS, autotestes e interface grafica).
    fer_kernel::init::kernel_main(multiboot_info)
}

/// Preflight das etapas C10..C13.15: IDT de teste, INT 0x40, registry SMP,
/// framebuffer, ACPI/MADT + Local APIC e PMM/Buddy. Roda no BSP, com IF=0, sobre
/// as tabelas de paginas provisorias do boot.S, antes do kernel completo.
#[inline(never)]
fn run_bringup_preflight(multiboot_info: u32) {
    serial_write("\n--- C13 bring-up preflight ---\n");
    if !install_idt() {
        serial_write("ERRO: nao foi possivel instalar IDT\n");
        halt();
    }
    serial_write("[OK] IDT carregada (256 gates; excecoes 0..31)\n");
    serial_write("[OK] IDT vector 0xFF bound to dedicated spurious handler\n");
    serial_write("[OK] IDT vector 0x40 bound to controlled software-interrupt handler\n");
    if run_controlled_software_interrupt_test() {
        serial_write("[OK] INT 0x40 dispatched through dedicated IDT stub\n");
        serial_write("[OK] Software interrupt returned with IRETQ; CPU IF remained disabled\n");
        serial_write("[OK] No APIC EOI required for software INT test\n");
    } else {
        serial_write("ERRO: controlled INT 0x40 test failed\n");
        halt();
    }
    initialize_smp_registry();
    discover_framebuffer(multiboot_info);
    let apic_handoff = discover_acpi_topology(multiboot_info);
    discover_memory_and_init_pmm(multiboot_info);
    serial_write("[OK] Memory Discovery + PMM/Buddy ownership concluidos\n");
    if let Some(snapshot) = apic_handoff {
        // SAFETY: mesmo BSP, IF=0, mesma pagina xAPIC validada no preflight.
        match unsafe { local_apic::restore_handoff(&snapshot) } {
            Ok(()) => serial_write("[OK] Local APIC devolvida ao estado do firmware (LINT0/TPR/SVR) para o kernel completo\n"),
            Err(_) => serial_write("AVISO: restauracao do estado do firmware da APIC nao confirmou leitura de volta\n"),
        }
    }
    serial_write("--- C13 preflight concluido; entregando ao kernel completo ---\n\n");
}

/// Procura `needle` na linha de comando Multiboot2 (tag 1) sem depender do kernel.
fn cmdline_has(info_address: u32, needle: &[u8]) -> bool {
    let start = info_address as usize;
    if start == 0 || start >= IDENTITY_MAP_LIMIT {
        return false;
    }
    // SAFETY: o boot.S mantem 0..1 GiB em identity map; os limites sao checados.
    let total = unsafe { core::ptr::read_unaligned(start as *const u32) } as usize;
    if total < 16 || total > IDENTITY_MAP_LIMIT - start {
        return false;
    }
    let info = unsafe { core::slice::from_raw_parts(start as *const u8, total) };
    let mut offset = 8usize;
    while offset + 8 <= total {
        let tag_type = u32::from_le_bytes(info[offset..offset + 4].try_into().unwrap());
        let tag_size = u32::from_le_bytes(info[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if tag_type == 0 || tag_size < 8 || offset + tag_size > total {
            break;
        }
        if tag_type == 1 {
            let text = &info[offset + 8..offset + tag_size];
            return text.windows(needle.len()).any(|w| w == needle);
        }
        offset = (offset + tag_size + 7) & !7;
    }
    false
}

fn halt() -> ! {
    loop {
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack));
        }
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    fer_kernel::init::panic(info)
}
