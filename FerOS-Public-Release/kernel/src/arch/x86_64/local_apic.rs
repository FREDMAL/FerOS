//! Local APIC capability discovery and guarded read-only xAPIC MMIO access.
//! The bootstrap maps only the architectural 4 KiB xAPIC page as UC; this
//! module never enables the APIC, writes registers, programs timers, or sends IPIs.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalApicError {
    CpuFeatureUnavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalApicInfo {
    pub apic_supported: bool,
    pub x2apic_supported: bool,
    pub apic_enabled: bool,
    pub x2apic_enabled: bool,
    pub bootstrap_processor: bool,
    pub physical_base: u64,
    pub raw_msr: u64,
}

const IA32_APIC_BASE: u32 = 0x1B;
const APIC_BASE_ADDRESS_MASK: u64 = 0x0000_000F_FFFF_F000;
const APIC_BASE_BSP: u64 = 1 << 8;
const APIC_BASE_X2APIC: u64 = 1 << 10;
const APIC_BASE_ENABLE: u64 = 1 << 11;

/// Reads CPUID and IA32_APIC_BASE. Must run at ring 0 on x86_64.
/// No MSR is written and no APIC MMIO address is dereferenced.
pub unsafe fn detect() -> Result<LocalApicInfo, LocalApicError> {
    // SAFETY: CPUID is available on the x86_64 architectural baseline.
    let features = core::arch::x86_64::__cpuid(1);
    let apic_supported = (features.edx & (1 << 9)) != 0;
    let x2apic_supported = (features.ecx & (1 << 21)) != 0;
    if !apic_supported {
        return Err(LocalApicError::CpuFeatureUnavailable);
    }

    let low: u32;
    let high: u32;
    // SAFETY: caller guarantees ring 0; reading IA32_APIC_BASE is non-mutating.
    unsafe {
        core::arch::asm!(
            "rdmsr",
            in("ecx") IA32_APIC_BASE,
            out("eax") low,
            out("edx") high,
            options(nomem, nostack)
        );
    }
    let raw_msr = ((high as u64) << 32) | low as u64;
    Ok(LocalApicInfo {
        apic_supported,
        x2apic_supported,
        apic_enabled: (raw_msr & APIC_BASE_ENABLE) != 0,
        x2apic_enabled: (raw_msr & APIC_BASE_X2APIC) != 0,
        bootstrap_processor: (raw_msr & APIC_BASE_BSP) != 0,
        physical_base: raw_msr & APIC_BASE_ADDRESS_MASK,
        raw_msr,
    })
}


/// Bootstrap maps this single xAPIC MMIO page with PWT+PCD (uncached).
/// The mapping is deliberately fixed to the architectural default address;
/// a different MADT/MSR base is rejected rather than dereferenced.
pub const BOOTSTRAP_XAPIC_MMIO_BASE: u64 = 0xFEE0_0000;
pub const XAPIC_MMIO_PAGE_SIZE: u64 = 4096;
const APIC_ID_REGISTER: u64 = 0x020;
const APIC_VERSION_REGISTER: u64 = 0x030;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MmioReadError {
    Disabled,
    X2ApicMode,
    UnexpectedPhysicalBase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalApicRegisters {
    pub apic_id_register: u32,
    pub version_register: u32,
}

impl LocalApicRegisters {
    pub const fn apic_id(self) -> u8 { (self.apic_id_register >> 24) as u8 }
    pub const fn version(self) -> u8 { (self.version_register & 0xFF) as u8 }
    pub const fn max_lvt_entry(self) -> u8 { ((self.version_register >> 16) & 0xFF) as u8 }
}

/// Reads only the APIC ID and Version registers through the bootstrap's
/// 4 KiB identity MMIO mapping. No APIC register is written.
/// Must run at ring 0 after the bootstrap page tables are active.
pub unsafe fn read_mmio_registers(info: &LocalApicInfo) -> Result<LocalApicRegisters, MmioReadError> {
    if !info.apic_enabled { return Err(MmioReadError::Disabled); }
    if info.x2apic_enabled { return Err(MmioReadError::X2ApicMode); }
    if info.physical_base != BOOTSTRAP_XAPIC_MMIO_BASE {
        return Err(MmioReadError::UnexpectedPhysicalBase);
    }

    let base = BOOTSTRAP_XAPIC_MMIO_BASE as *const u8;
    // SAFETY: the boot assembly installs a present, writable, UC 4 KiB mapping
    // for this exact physical page before entering Rust; offsets are in-page.
    let apic_id_register = unsafe {
        core::ptr::read_volatile(base.add(APIC_ID_REGISTER as usize) as *const u32)
    };
    // SAFETY: same validated MMIO mapping; APIC Version is a read-only register.
    let version_register = unsafe {
        core::ptr::read_volatile(base.add(APIC_VERSION_REGISTER as usize) as *const u32)
    };
    Ok(LocalApicRegisters { apic_id_register, version_register })
}


/// Register offsets used by the architectural xAPIC local controller.
const APIC_TPR: usize = 0x080;
const APIC_SVR: usize = 0x0F0;
const APIC_LVT_TIMER: usize = 0x320;
const APIC_LVT_THERMAL: usize = 0x330;
const APIC_LVT_PERFORMANCE: usize = 0x340;
const APIC_LVT_LINT0: usize = 0x350;
const APIC_LVT_LINT1: usize = 0x360;
const APIC_LVT_ERROR: usize = 0x370;
const APIC_LVT_MASKED: u32 = 1 << 16;
const APIC_SVR_SOFTWARE_ENABLE: u32 = 1 << 8;
const APIC_SPURIOUS_VECTOR: u32 = 0xFF;

const KNOWN_LVT_REGISTERS: [usize; 6] = [
    APIC_LVT_TIMER,
    APIC_LVT_THERMAL,
    APIC_LVT_PERFORMANCE,
    APIC_LVT_LINT0,
    APIC_LVT_LINT1,
    APIC_LVT_ERROR,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuiescentInitError {
    Disabled,
    X2ApicMode,
    UnexpectedPhysicalBase,
    InvalidVersion,
    NotBootstrapProcessor,
    InterruptsEnabled,
    RegisterReadbackMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuiescentInitReport {
    pub task_priority: u32,
    pub spurious_vector: u8,
    pub software_enabled: bool,
    pub lvt_entries_masked: u8,
}

#[inline]
unsafe fn mmio_read(base: *const u8, offset: usize) -> u32 {
    // SAFETY: caller validates the fixed 4 KiB UC xAPIC mapping and in-page offset.
    unsafe { core::ptr::read_volatile(base.add(offset).cast::<u32>()) }
}

#[inline]
unsafe fn mmio_write(base: *mut u8, offset: usize, value: u32) {
    // SAFETY: caller validates the fixed 4 KiB UC xAPIC mapping and in-page offset.
    unsafe { core::ptr::write_volatile(base.add(offset).cast::<u32>(), value) }
}

/// Put the BSP's xAPIC into a deliberately quiescent configuration.
///
/// This routine writes only the local APIC's SVR, TPR and known LVT registers.
/// It clears the SVR software-enable bit, blocks all task priorities, and masks
/// every LVT entry reported by the version register (up to the six legacy
/// entries understood here). It does NOT execute STI, enable SVR delivery,
/// configure the timer, issue EOI, or send any IPI/INIT/SIPI.
///
/// # Safety
/// Must run at ring 0 with the bootstrap's fixed 4 KiB UC mapping active, while
/// local CPU interrupts remain disabled. `info` must describe the current BSP.
pub unsafe fn initialize_quiescent(
    info: &LocalApicInfo,
    registers: &LocalApicRegisters,
) -> Result<QuiescentInitReport, QuiescentInitError> {
    if !info.apic_enabled {
        return Err(QuiescentInitError::Disabled);
    }
    if !info.bootstrap_processor {
        return Err(QuiescentInitError::NotBootstrapProcessor);
    }
    let rflags: u64;
    // SAFETY: PUSHFQ/POP only reads the current privilege-level flags.
    unsafe { core::arch::asm!("pushfq", "pop {}", out(reg) rflags); }
    if (rflags & (1 << 9)) != 0 {
        return Err(QuiescentInitError::InterruptsEnabled);
    }
    if info.x2apic_enabled {
        return Err(QuiescentInitError::X2ApicMode);
    }
    if info.physical_base != BOOTSTRAP_XAPIC_MMIO_BASE {
        return Err(QuiescentInitError::UnexpectedPhysicalBase);
    }
    let max_lvt = registers.max_lvt_entry();
    if max_lvt > 5 {
        // Unknown/newer LVT layouts are not modified by this early backend.
        return Err(QuiescentInitError::InvalidVersion);
    }

    let base = BOOTSTRAP_XAPIC_MMIO_BASE as *mut u8;

    // First disable software delivery and select a valid spurious vector.
    // IF is still clear in RFLAGS, so no maskable CPU interrupt can run here.
    let svr = (unsafe { mmio_read(base.cast_const(), APIC_SVR) }
        & !APIC_SVR_SOFTWARE_ENABLE
        & !0xFF)
        | APIC_SPURIOUS_VECTOR;
    unsafe { mmio_write(base, APIC_SVR, svr) };

    // Raise TPR to its maximum: no fixed-priority interrupt class is accepted.
    unsafe { mmio_write(base, APIC_TPR, 0xFF) };

    // Mask each LVT entry that the version register says exists.
    let lvt_count = (max_lvt as usize) + 1;
    for offset in KNOWN_LVT_REGISTERS.iter().copied().take(lvt_count) {
        let value = unsafe { mmio_read(base.cast_const(), offset) } | APIC_LVT_MASKED;
        unsafe { mmio_write(base, offset, value) };
    }

    // Read back every modified register. A mismatch leaves the APIC quiescent
    // (software delivery disabled and TPR at maximum) and reports failure.
    let svr_after = unsafe { mmio_read(base.cast_const(), APIC_SVR) };
    let tpr_after = unsafe { mmio_read(base.cast_const(), APIC_TPR) };
    if (svr_after & APIC_SVR_SOFTWARE_ENABLE) != 0
        || (svr_after & 0xFF) != APIC_SPURIOUS_VECTOR
        || tpr_after != 0xFF
    {
        return Err(QuiescentInitError::RegisterReadbackMismatch);
    }
    for offset in KNOWN_LVT_REGISTERS.iter().copied().take(lvt_count) {
        if (unsafe { mmio_read(base.cast_const(), offset) } & APIC_LVT_MASKED) == 0 {
            return Err(QuiescentInitError::RegisterReadbackMismatch);
        }
    }

    Ok(QuiescentInitReport {
        task_priority: tpr_after,
        spurious_vector: (svr_after & 0xFF) as u8,
        software_enabled: (svr_after & APIC_SVR_SOFTWARE_ENABLE) != 0,
        lvt_entries_masked: lvt_count as u8,
    })
}


#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SoftwareEnableError {
    Disabled,
    X2ApicMode,
    UnexpectedPhysicalBase,
    NotBootstrapProcessor,
    InterruptsEnabled,
    InvalidVersion,
    NotQuiescent,
    RegisterReadbackMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SoftwareEnableReport {
    pub spurious_vector: u8,
    pub software_enabled: bool,
    pub task_priority: u32,
    pub lvt_entries_masked: u8,
}

/// Enable the BSP Local APIC's software-enable bit while keeping the controller
/// quiescent. This does not execute STI, unmask any LVT, configure a timer, send
/// an IPI, or start an application processor. With IF=0 and TPR=0xFF, the BSP
/// remains unable to service maskable external/local APIC interrupts.
///
/// The function refuses to proceed unless `initialize_quiescent` has already
/// left the SVR vector at 0xFF with software-enable clear, TPR at 0xFF, and all
/// implemented legacy LVT entries masked.
///
/// # Safety
/// Must run at ring 0 on the current BSP, with local interrupts disabled and
/// the fixed 4 KiB UC xAPIC MMIO mapping active. `info` and `registers` must
/// describe the current BSP and its APIC version.
pub unsafe fn enable_software_quiescent(
    info: &LocalApicInfo,
    registers: &LocalApicRegisters,
) -> Result<SoftwareEnableReport, SoftwareEnableError> {
    if !info.apic_enabled { return Err(SoftwareEnableError::Disabled); }
    if info.x2apic_enabled { return Err(SoftwareEnableError::X2ApicMode); }
    if !info.bootstrap_processor { return Err(SoftwareEnableError::NotBootstrapProcessor); }
    if info.physical_base != BOOTSTRAP_XAPIC_MMIO_BASE {
        return Err(SoftwareEnableError::UnexpectedPhysicalBase);
    }
    let rflags: u64;
    // SAFETY: PUSHFQ/POP reads RFLAGS at the current privilege level.
    unsafe { core::arch::asm!("pushfq", "pop {}", out(reg) rflags); }
    if (rflags & (1 << 9)) != 0 { return Err(SoftwareEnableError::InterruptsEnabled); }

    let max_lvt = registers.max_lvt_entry();
    if max_lvt > 5 { return Err(SoftwareEnableError::InvalidVersion); }
    let lvt_count = (max_lvt as usize) + 1;
    let base = BOOTSTRAP_XAPIC_MMIO_BASE as *mut u8;
    let svr_before = unsafe { mmio_read(base.cast_const(), APIC_SVR) };
    let tpr_before = unsafe { mmio_read(base.cast_const(), APIC_TPR) };

    // Require the exact C13.9 quiescent state before changing a single bit.
    if (svr_before & 0xFF) != APIC_SPURIOUS_VECTOR
        || (svr_before & APIC_SVR_SOFTWARE_ENABLE) != 0
        || tpr_before != 0xFF
    {
        return Err(SoftwareEnableError::NotQuiescent);
    }
    for offset in KNOWN_LVT_REGISTERS.iter().copied().take(lvt_count) {
        if (unsafe { mmio_read(base.cast_const(), offset) } & APIC_LVT_MASKED) == 0 {
            return Err(SoftwareEnableError::NotQuiescent);
        }
    }

    // Enable only the APIC software bit. Preserve the vector and all other SVR
    // fields. Interrupt flag remains clear and every LVT remains masked.
    unsafe { mmio_write(base, APIC_SVR, svr_before | APIC_SVR_SOFTWARE_ENABLE) };
    let svr_after = unsafe { mmio_read(base.cast_const(), APIC_SVR) };
    let tpr_after = unsafe { mmio_read(base.cast_const(), APIC_TPR) };
    let lvt_still_masked = KNOWN_LVT_REGISTERS.iter().copied().take(lvt_count).all(|offset| {
        (unsafe { mmio_read(base.cast_const(), offset) } & APIC_LVT_MASKED) != 0
    });

    if (svr_after & APIC_SVR_SOFTWARE_ENABLE) == 0
        || (svr_after & 0xFF) != APIC_SPURIOUS_VECTOR
        || tpr_after != 0xFF
        || !lvt_still_masked
    {
        // Best-effort rollback: preserve vector, clear software-enable, keep
        // maximum TPR, and leave all LVTs masked.
        unsafe { mmio_write(base, APIC_SVR, svr_before) };
        unsafe { mmio_write(base, APIC_TPR, 0xFF) };
        for offset in KNOWN_LVT_REGISTERS.iter().copied().take(lvt_count) {
            let value = unsafe { mmio_read(base.cast_const(), offset) } | APIC_LVT_MASKED;
            unsafe { mmio_write(base, offset, value) };
        }
        return Err(SoftwareEnableError::RegisterReadbackMismatch);
    }

    Ok(SoftwareEnableReport {
        spurious_vector: (svr_after & 0xFF) as u8,
        software_enabled: true,
        task_priority: tpr_after,
        lvt_entries_masked: lvt_count as u8,
    })
}

/// Estado dos registradores da xAPIC alterados pelo preflight C13
/// (`initialize_quiescent` / `enable_software_quiescent`).
///
/// C14: o preflight roda antes do kernel completo, que espera encontrar a APIC
/// como o firmware deixou (LINT0 em ExtINT entregando o PIC, TPR e SVR do
/// firmware) para calibrar o timer da APIC contra o PIT e ligar os APs. O
/// preflight tira este snapshot antes de aquietar a APIC e o devolve no fim.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ApicHandoffSnapshot {
    pub task_priority: u32,
    pub spurious: u32,
    /// Timer, térmico, desempenho, LINT0, LINT1 e erro (ordem de `KNOWN_LVT_REGISTERS`).
    pub lvt: [u32; 6],
    /// Quantas entradas LVT existem neste APIC (as demais não são tocadas).
    pub lvt_count: u8,
}

fn implemented_lvt(registers: &LocalApicRegisters) -> usize {
    // Max LVT entry N => N+1 entradas; timer, LINT0/1 e erro sempre existem.
    let max = registers.max_lvt_entry() as usize + 1;
    max.clamp(4, KNOWN_LVT_REGISTERS.len())
}

fn lvt_present(index: usize, count: usize) -> bool {
    // Térmico (índice 1) e desempenho (índice 2) só existem com 5+/6+ entradas.
    match index {
        1 => count >= 6,
        2 => count >= 5,
        _ => true,
    }
}

/// Lê o estado de handoff do firmware antes de o preflight alterar a APIC.
///
/// # Safety
/// Mesmas condições de [`initialize_quiescent`]: BSP, IF=0, mapeamento UC da
/// página xAPIC validado e modo xAPIC.
pub unsafe fn snapshot_handoff(
    info: &LocalApicInfo,
    registers: &LocalApicRegisters,
) -> Result<ApicHandoffSnapshot, QuiescentInitError> {
    if !info.apic_enabled {
        return Err(QuiescentInitError::Disabled);
    }
    if info.x2apic_enabled {
        return Err(QuiescentInitError::X2ApicMode);
    }
    if info.physical_base != BOOTSTRAP_XAPIC_MMIO_BASE {
        return Err(QuiescentInitError::UnexpectedPhysicalBase);
    }
    let base = BOOTSTRAP_XAPIC_MMIO_BASE as *const u8;
    let count = implemented_lvt(registers);
    let mut snapshot = ApicHandoffSnapshot { lvt_count: count as u8, ..Default::default() };
    // SAFETY: página UC validada pelo chamador; offsets arquiteturais dentro da página.
    unsafe {
        snapshot.task_priority = mmio_read(base, APIC_TPR);
        snapshot.spurious = mmio_read(base, APIC_SVR);
        for (index, offset) in KNOWN_LVT_REGISTERS.iter().enumerate() {
            if lvt_present(index, count) {
                snapshot.lvt[index] = mmio_read(base, *offset);
            }
        }
    }
    Ok(snapshot)
}

/// Devolve à APIC o estado lido por [`snapshot_handoff`] e confere a leitura de volta.
///
/// C27.2: ordem **SVR primeiro** (ainda com TPR alto e IF=0, nada é entregue), depois as LVT e por fim o TPR. Com a APIC
/// desligada por software (o estado quiescente), o processador IGNORA a escrita que desmascara uma LVT (manual da Intel,
/// "Local APIC State After It Has Been Software Disabled"). A ordem antiga (LVT antes do SVR) funcionava no QEMU sem KVM,
/// que não impõe isso, mas no KVM a LINT0 ficava mascarada: o PIT nunca chegava e o kernel parava para sempre na
/// calibração do timer, logo depois da linha "[APIC] ... refeita sem cache".
///
/// # Safety
/// Mesmas condições de [`snapshot_handoff`]; `snapshot` deve vir deste mesmo CPU.
pub unsafe fn restore_handoff(snapshot: &ApicHandoffSnapshot) -> Result<(), QuiescentInitError> {
    let base = BOOTSTRAP_XAPIC_MMIO_BASE as *mut u8;
    let (writes, n) = handoff_writes(snapshot);
    // SAFETY: página UC validada pelo chamador; offsets arquiteturais dentro da página.
    unsafe {
        for &(offset, value) in &writes[..n] { mmio_write(base, offset, value); }
        let svr_ok = mmio_read(base.cast_const(), APIC_SVR) & 0x1FF == snapshot.spurious & 0x1FF;
        let tpr_ok = mmio_read(base.cast_const(), APIC_TPR) & 0xFF == snapshot.task_priority & 0xFF;
        let lint0_ok = mmio_read(base.cast_const(), APIC_LVT_LINT0) & 0x1_07FF
            == snapshot.lvt[3] & 0x1_07FF;
        if svr_ok && tpr_ok && lint0_ok { Ok(()) } else { Err(QuiescentInitError::RegisterReadbackMismatch) }
    }
}

/// C27.2: as escritas da devolução, na ordem certa (SVR, LVT presentes, TPR). Pura, para o teste com o modelo estrito.
pub fn handoff_writes(snapshot: &ApicHandoffSnapshot) -> ([(usize, u32); 8], usize) {
    let mut w = [(0usize, 0u32); 8];
    let mut n = 0;
    w[n] = (APIC_SVR, snapshot.spurious); n += 1;
    for (index, offset) in KNOWN_LVT_REGISTERS.iter().enumerate() {
        // Bits de status (delivery status, remote IRR) são somente leitura.
        if lvt_present(index, snapshot.lvt_count as usize) { w[n] = (*offset, snapshot.lvt[index]); n += 1; }
    }
    w[n] = (APIC_TPR, snapshot.task_priority); n += 1;
    (w, n)
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    /// APIC como o hardware e o KVM: desligada por software, a LVT escrita fica mascarada; desligar mascara todas.
    struct Strict { svr: u32, tpr: u32, lvt: [u32; 6] }
    impl Strict {
        fn write(&mut self, off: usize, v: u32) {
            match off {
                APIC_SVR => { self.svr = v; if v & APIC_SVR_SOFTWARE_ENABLE == 0 { for l in self.lvt.iter_mut() { *l |= APIC_LVT_MASKED; } } }
                APIC_TPR => self.tpr = v,
                o => if let Some(i) = KNOWN_LVT_REGISTERS.iter().position(|&k| k == o) {
                    self.lvt[i] = if self.svr & APIC_SVR_SOFTWARE_ENABLE == 0 { v | APIC_LVT_MASKED } else { v };
                },
            }
        }
    }

    /// C27.2: o boot parava no KVM. Depois do estado quiescente (SVR desligado, tudo mascarado), a devolução tem que
    /// deixar a LINT0 do firmware (ExtINT, desmascarada) de verdade: senão o PIT não chega e a calibração espera para sempre.
    #[test]
    fn c27_2_devolucao_da_apic_desmascara_a_lint0_num_processador_estrito() {
        let snap = ApicHandoffSnapshot { lvt_count: 6, spurious: 0x1FF, task_priority: 0, lvt: [0x1_0000, 0x1_0000, 0x1_0000, 0x700, 0x400, 0x1_0000], ..Default::default() };
        let mut apic = Strict { svr: 0xFF, tpr: 0xFF, lvt: [APIC_LVT_MASKED; 6] }; // quiescente
        let (w, n) = handoff_writes(&snap);
        for &(o, v) in &w[..n] { apic.write(o, v); }
        assert_eq!(apic.lvt[3], 0x700, "LINT0 em ExtINT, desmascarada");
        assert_eq!(apic.lvt[4], 0x400, "LINT1 em NMI");
        assert_eq!((apic.svr, apic.tpr), (0x1FF, 0));
        assert_eq!(w[0].0, APIC_SVR, "SVR primeiro");
        assert_eq!(w[n - 1].0, APIC_TPR, "TPR por último: nada é entregue com a configuração pela metade");
        // a ordem antiga (LVT antes do SVR) deixava a LINT0 mascarada no mesmo modelo
        let mut old = Strict { svr: 0xFF, tpr: 0xFF, lvt: [APIC_LVT_MASKED; 6] };
        for (i, o) in KNOWN_LVT_REGISTERS.iter().enumerate() { old.write(*o, snap.lvt[i]); }
        old.write(APIC_SVR, snap.spurious);
        assert_ne!(old.lvt[3] & APIC_LVT_MASKED, 0, "o defeito: a ordem antiga não desmascara");
    }

    #[test]
    fn lvt_presence_follows_max_lvt_entry() {
        // 4 entradas: timer, LINT0, LINT1, erro.
        assert!(lvt_present(0, 4) && lvt_present(3, 4) && lvt_present(4, 4) && lvt_present(5, 4));
        assert!(!lvt_present(1, 4) && !lvt_present(2, 4));
        // 5 entradas adicionam desempenho; 6 adicionam térmico.
        assert!(lvt_present(2, 5) && !lvt_present(1, 5));
        assert!(lvt_present(1, 6) && lvt_present(2, 6));
    }
}
