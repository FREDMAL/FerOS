//! Subida do QCA6174 ate a ROM aceitar BMI: traducao direta de `ath10k/pci.c` do Linux 6.12
//! (`ath10k_pci_hif_power_up` -> `ath10k_pci_qca6174_chip_reset` -> `ath10k_pci_init_pipes` -> `ath10k_pci_init_config` ->
//! `ath10k_pci_wake_target_cpu`).
//!
//! Diferencas para as etapas de diagnostico 3b-1..3b-4 (em que a ROM NAO sinalizou "inicializado" no Surface Go):
//!  * quem chama liga o bus-master ANTES (o Linux faz `pci_set_master` no `ath10k_pci_claim`, antes de qualquer reset);
//!  * o warm reset e o completo (SI0, CPU, aneis, LF timer, CE, CPU, aneis), nao so o bit da CPU;
//!  * durante a espera pela ROM o Linux, em modo INTx (sem MSI, como o Fer), REESCREVE `PCIE_INTR_ENABLE` a cada 10 ms
//!    ("Fix potential race by repeating CORE_BASE writes"); as etapas antigas nunca escreveram esse registrador.
//! Nada disto foi confirmado no aparelho: cada passo e registrado por `Hw::log` antes de ser feito.
use crate::hw::*;
use crate::pipe::{Ce, CeError};
use alloc::format;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootError {
    /// Leituras 0xFFFFFFFF: o chip sumiu do barramento.
    Gone,
    /// `RTC_STATE` nao chegou a "ligado" depois de `PCIE_SOC_WAKE`.
    WakeTimeout,
    /// A ROM nao sinalizou `FW_IND_INITIALIZED` em 3 s (valor final do indicador).
    TargetTimeout(u32),
    /// A ROM sinalizou `FW_IND_EVENT_PENDING` (travou) durante a subida.
    TargetCrashed(u32),
    /// Falha nos copy engines (janela de diagnostico).
    Ce(CeError),
    /// A area "host interest" do alvo devolveu ponteiro nulo.
    BadPcieState(&'static str),
}
impl From<CeError> for BootError { fn from(e: CeError) -> Self { BootError::Ce(e) } }

fn alive(v: u32) -> bool { v != 0xFFFF_FFFF }

/// `ath10k_pci_wake` + `ath10k_pci_wake_wait`: pede para o SoC acordar e espera `RTC_STATE` = ligado.
pub fn wake<H: Hw + ?Sized>(h: &mut H) -> Result<(), BootError> {
    h.wr(SOC_WAKE, 1);
    let t0 = h.now_ms();
    loop {
        for _ in 0..256 {
            let s = h.rd(RTC_STATE);
            if alive(s) && s & RTC_STATE_V_MASK == RTC_STATE_V_ON { return Ok(()); }
        }
        // 30 ms no Linux; aqui com folga porque o relogio anda de 10 em 10 ms
        if h.now_ms().saturating_sub(t0) > 100 { return Err(BootError::WakeTimeout); }
        h.sleep_ms(1);
    }
}

/// `ath10k_pci_enable_intx_irq`.
fn enable_intx<H: Hw + ?Sized>(h: &mut H) {
    h.wr(PCIE_INTR_ENABLE, PCIE_INTR_FIRMWARE_MASK | PCIE_INTR_CE_MASK_ALL);
    let _ = h.rd(PCIE_INTR_ENABLE); // "this extra read transaction is required to flush the posted write buffer"
}

/// `ath10k_pci_disable_and_clear_intx_irq`: o driver trabalha por sondagem, as interrupcoes do chip ficam desligadas.
pub fn disable_and_clear_intx<H: Hw + ?Sized>(h: &mut H) {
    h.wr(PCIE_INTR_ENABLE, 0);
    h.wr(PCIE_INTR_CLR, PCIE_INTR_FIRMWARE_MASK | PCIE_INTR_CE_MASK_ALL);
    let _ = h.rd(PCIE_INTR_ENABLE);
}

/// `ath10k_pci_irq_msi_fw_mask` (QCA6174).
fn msi_fw_mask<H: Hw + ?Sized>(h: &mut H) {
    let v = h.rd(CORE_CTRL);
    h.wr(CORE_CTRL, v & !CORE_CTRL_PCIE_REG_31_MASK);
}

/// `ath10k_pci_irq_disable`.
pub fn irq_disable<H: Hw + ?Sized>(h: &mut H) {
    Ce::disable_interrupts(h);
    disable_and_clear_intx(h);
    msi_fw_mask(h);
}

/// `ath10k_pci_wait_for_target_init`.
pub fn wait_for_target_init<H: Hw + ?Sized>(h: &mut H) -> Result<(), BootError> {
    let t0 = h.now_ms();
    let mut val;
    loop {
        val = h.rd(FW_INDICATOR);
        if alive(val) {
            if val & FW_IND_EVENT_PENDING != 0 || val & FW_IND_INITIALIZED != 0 { break; }
            // modo INTx: "Fix potential race by repeating CORE_BASE writes"
            enable_intx(h);
        }
        if h.now_ms().saturating_sub(t0) > TARGET_WAIT_MS { break; }
        h.sleep_ms(10);
    }
    disable_and_clear_intx(h);
    msi_fw_mask(h);
    if !alive(val) { return Err(BootError::Gone); }
    if val & FW_IND_EVENT_PENDING != 0 { return Err(BootError::TargetCrashed(val)); }
    if val & FW_IND_INITIALIZED == 0 { return Err(BootError::TargetTimeout(val)); }
    Ok(())
}

/// `ath10k_pci_cold_reset`.
fn cold_reset<H: Hw + ?Sized>(h: &mut H) {
    let val = h.rd(SOC_GLOBAL_RESET);
    h.wr(SOC_GLOBAL_RESET, val | 1);
    // "pcie may not be stable for any immediate pcie register access and cause bus error"
    h.sleep_ms(20);
    h.wr(SOC_GLOBAL_RESET, val & !1);
    h.sleep_ms(20);
}

fn warm_reset_si0<H: Hw + ?Sized>(h: &mut H) {
    let v = h.rd(SOC_RESET_CONTROL);
    h.wr(SOC_RESET_CONTROL, v | SOC_RESET_CONTROL_SI0_RST_MASK);
    let _ = h.rd(SOC_RESET_CONTROL);
    h.sleep_ms(10);
    let v = h.rd(SOC_RESET_CONTROL);
    h.wr(SOC_RESET_CONTROL, v & !SOC_RESET_CONTROL_SI0_RST_MASK);
    let _ = h.rd(SOC_RESET_CONTROL);
    h.sleep_ms(10);
}
fn warm_reset_cpu<H: Hw + ?Sized>(h: &mut H) {
    h.wr(FW_INDICATOR, 0);
    let v = h.rd(SOC_RESET_CONTROL);
    h.wr(SOC_RESET_CONTROL, v | SOC_RESET_CONTROL_CPU_WARM_RST_MASK);
}
fn warm_reset_ce<H: Hw + ?Sized>(h: &mut H) {
    let v = h.rd(SOC_RESET_CONTROL);
    h.wr(SOC_RESET_CONTROL, v | SOC_RESET_CONTROL_CE_RST_MASK);
    h.sleep_ms(10);
    h.wr(SOC_RESET_CONTROL, v & !SOC_RESET_CONTROL_CE_RST_MASK);
}
fn warm_reset_clear_lf<H: Hw + ?Sized>(h: &mut H) {
    let v = h.rd(SOC_LF_TIMER_CONTROL0);
    h.wr(SOC_LF_TIMER_CONTROL0, v & !SOC_LF_TIMER_CONTROL0_ENABLE_MASK);
}

/// `ath10k_pci_warm_reset`.
fn warm_reset<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce) -> Result<(), BootError> {
    irq_disable(h);
    warm_reset_si0(h);
    warm_reset_cpu(h);
    ce.init_pipes(h);
    let first = wait_for_target_init(h); // o Linux ignora este resultado
    let fi = h.rd(FW_INDICATOR);
    h.log(&format!("warm reset 1/2: {:?} (fw_indicator {:#x})", first, fi));
    warm_reset_clear_lf(h);
    warm_reset_ce(h);
    warm_reset_cpu(h);
    ce.init_pipes(h);
    wait_for_target_init(h)
}

/// Despeja as duas janelas de registradores usadas nos diagnosticos anteriores (para comparar com os logs 3b-3).
fn dump_window<H: Hw + ?Sized>(h: &mut H, tag: &str) {
    let a = [h.rd(0x800), h.rd(0x804), h.rd(0x808), h.rd(0x850), h.rd(SOC_CHIP_ID)];
    let b = [h.rd(0x3a000), h.rd(0x3a008), h.rd(0x3a00c), h.rd(0x3a014), h.rd(0x3a020), h.rd(0x3a024), h.rd(0x3a028), h.rd(0x3a02c), h.rd(0x3a030), h.rd(0x3a034)];
    let rtc = h.rd(RTC_STATE);
    h.log(&format!("{}: RTC {:#x} · 0x800..: {:x?} · 0x3a000/08/0c/14/20..34: {:x?}", tag, rtc, a, b));
}

/// `ath10k_pci_qca6174_chip_reset`: "QCA6174 requires cold + warm reset to work".
pub fn chip_reset<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce) -> Result<(), BootError> {
    h.log("reset a frio (SOC_GLOBAL_RESET bit 0, 20 ms + 20 ms)");
    cold_reset(h);
    if let Err(e) = wake(h) { h.log(&format!("depois do reset a frio o SoC nao acordou: {:?} (sigo assim mesmo)", e)); }
    let after_cold = wait_for_target_init(h);
    dump_window(h, "apos reset a frio");
    h.log(&format!("ROM apos o reset a frio: {:?}", after_cold));
    // O Linux desiste aqui se a ROM nao subiu. No Surface Go ela NAO subiu so com o reset a frio nas etapas 3b: tento o warm reset
    // completo assim mesmo (e so ele decide), em vez de parar num resultado que ja conheco.
    if let Err(BootError::Gone) = after_cold { return Err(BootError::Gone); }
    h.log("warm reset completo (SI0, CPU, aneis, LF timer, CE, CPU, aneis)");
    let r = warm_reset(h, ce);
    dump_window(h, "apos warm reset");
    r
}

/// `ath10k_pci_init_config`: entrega ao alvo a configuracao dos pipes e o mapa servico->pipe pela janela de diagnostico (CE7).
pub fn init_config<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce, chip_id: u32) -> Result<(), BootError> {
    let pcie_state = ce.diag_read32(h, hi(HI_INTERCONNECT_STATE))?;
    if pcie_state == 0 { return Err(BootError::BadPcieState("pcie_state")); }
    let pipe_cfg = ce.diag_read32(h, pcie_state + PCIE_STATE_PIPE_CFG)?;
    if pipe_cfg == 0 { return Err(BootError::BadPcieState("pipe_cfg")); }
    ce.diag_write(h, pipe_cfg, &pipe_config_bytes())?;
    let svc_map = ce.diag_read32(h, pcie_state + PCIE_STATE_SVC_MAP)?;
    if svc_map == 0 { return Err(BootError::BadPcieState("svc_to_pipe_map")); }
    ce.diag_write(h, svc_map, &service_map_bytes())?;
    let flags = ce.diag_read32(h, pcie_state + PCIE_STATE_CONFIG_FLAGS)?;
    ce.diag_write32(h, pcie_state + PCIE_STATE_CONFIG_FLAGS, flags & !PCIE_CONFIG_FLAG_ENABLE_L1)?;
    // "configure early allocation": o primeiro banco vira IRAM
    let mut ealloc = ce.diag_read32(h, hi(HI_EARLY_ALLOC))?;
    ealloc |= (HI_EARLY_ALLOC_MAGIC << HI_EARLY_ALLOC_MAGIC_SHIFT) & HI_EARLY_ALLOC_MAGIC_MASK;
    ealloc |= (num_banks(chip_id) << HI_EARLY_ALLOC_IRAM_BANKS_SHIFT) & HI_EARLY_ALLOC_IRAM_BANKS_MASK;
    ce.diag_write32(h, hi(HI_EARLY_ALLOC), ealloc)?;
    // "Tell Target to proceed with initialization"
    let flag2 = ce.diag_read32(h, hi(HI_OPTION_FLAG2))?;
    ce.diag_write32(h, hi(HI_OPTION_FLAG2), flag2 | HI_OPTION_EARLY_CFG_DONE)?;
    Ok(())
}

/// `struct ce_pipe_config` x 7 (pipenum, pipedir, nentries, nbytes_max, flags, reserved), little-endian.
pub fn pipe_config_bytes() -> alloc::vec::Vec<u8> {
    let mut v = alloc::vec::Vec::with_capacity(TARGET_CE_CONFIG.len() * 24);
    for &(pipe, dir, n, max, flags) in TARGET_CE_CONFIG.iter() {
        for w in [pipe, dir, n, max, flags, 0] { v.extend_from_slice(&w.to_le_bytes()); }
    }
    v
}
/// `struct ce_service_to_pipe` x 17 (service_id, pipedir, pipenum), terminado por zeros.
pub fn service_map_bytes() -> alloc::vec::Vec<u8> {
    let mut v = alloc::vec::Vec::with_capacity(SERVICE_TO_PIPE.len() * 12);
    for &(svc, dir, pipe) in SERVICE_TO_PIPE.iter() {
        for w in [svc, dir, pipe] { v.extend_from_slice(&w.to_le_bytes()); }
    }
    v
}

/// `ath10k_pci_hif_power_up`. Quem chama ja desligou o ASPM do enlace e ligou o bus-master. Devolve o ID do chip.
pub fn power_up<H: Hw + ?Sized>(h: &mut H, ce: &mut Ce) -> Result<u32, BootError> {
    if !alive(h.rd(RTC_STATE)) { return Err(BootError::Gone); }
    wake(h)?;
    let chip_id = h.rd(SOC_CHIP_ID);
    let fi = h.rd(FW_INDICATOR);
    h.log(&format!("SoC acordado; chip_id {:#010x} (revisao {}), fw_indicator {:#x}", chip_id, (chip_id >> 8) & 0xF, fi));
    dump_window(h, "antes do reset");
    Ce::deinit(h);
    irq_disable(h);
    chip_reset(h, ce)?;
    h.log("ROM do alvo inicializada (FW_IND_INITIALIZED)");
    ce.init_pipes(h);
    h.log("aneis dos copy engines programados; configurando o alvo pela janela de diagnostico (CE7)");
    init_config(h, ce, chip_id)?;
    // `ath10k_pci_wake_target_cpu`
    let v = h.rd(CORE_CTRL);
    h.wr(CORE_CTRL, v | CORE_CTRL_CPU_INTR_MASK);
    h.log("configuracao entregue; CPU do alvo acordada (CORE_CTRL_CPU_INTR)");
    Ok(chip_id)
}

/// `ath10k_pci_hif_stop`/`power_down` resumidos: para tudo e deixa o chip em reset limpo (sem DMA pendente).
pub fn power_down<H: Hw + ?Sized>(h: &mut H) {
    if !alive(h.rd(RTC_STATE)) { return; }
    irq_disable(h);
    // `ath10k_pci_safe_chip_reset` = warm reset: a CPU do alvo para e os CEs sao zerados.
    warm_reset_cpu(h);
    warm_reset_ce(h);
    Ce::deinit(h);
    h.wr(SOC_WAKE, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tables_sent_to_the_target_have_the_linux_layout() {
        let p = pipe_config_bytes();
        assert_eq!(p.len(), 7 * 24);
        // CE5 com o override do QCA6174: pipenum 5, PIPEDIR_OUT (2), 32 entradas, 2048 bytes
        assert_eq!(&p[5 * 24..5 * 24 + 16], &[5, 0, 0, 0, 2, 0, 0, 0, 32, 0, 0, 0, 0, 8, 0, 0]);
        let m = service_map_bytes();
        assert_eq!(m.len(), 17 * 12);
        assert_eq!(&m[16 * 12..], &[0u8; 12], "terminador");
        // entrada 15: HTT_DATA_MSG (0x0300), PIPEDIR_IN, pipe 1 (override do QCA6174)
        assert_eq!(&m[15 * 12..16 * 12], &[0, 3, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    }
}
