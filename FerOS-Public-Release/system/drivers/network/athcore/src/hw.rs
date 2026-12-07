//! Constantes do QCA6174 hw3.2 e a interface com o hardware usada pelo driver (etapas 3c em diante).
//!
//! TODOS os valores abaixo foram copiados do `ath10k` do Linux 6.12 (`hw.c`: `qca6174_regs`, `qca6174_values`, `qcax_ce_regs`;
//! `hw.h`, `pci.c`, `pci.h`, `ce.h`, `targaddrs.h`, `bmi.h`, `htc.h`, `wmi-tlv.h`) — nada aqui foi escrito de memoria.
//! Enderecos de registrador sao relativos a BAR0.

// ───────────── blocos de registradores ─────────────
pub const PCIE_LOCAL_BASE: usize = 0x0008_0000;
pub const RTC_STATE: usize = PCIE_LOCAL_BASE + 0x0;          // RTC_STATE_ADDRESS
pub const SOC_WAKE: usize = PCIE_LOCAL_BASE + 0x4;           // PCIE_SOC_WAKE_ADDRESS
pub const SOC_GLOBAL_RESET: usize = PCIE_LOCAL_BASE + 0x8;   // SOC_GLOBAL_RESET_ADDRESS (bit 0 = alvo + PCIe em reset)
pub const RTC_STATE_V_MASK: u32 = 0x7;
pub const RTC_STATE_V_ON: u32 = 3;                           // qca6174_values.rtc_state_val_on
pub const PCIE_WAKE_TIMEOUT_MS: u64 = 30;

pub const RTC_SOC_BASE: usize = 0x0000_0800;
pub const SOC_RESET_CONTROL: usize = RTC_SOC_BASE + 0x0;
pub const SOC_RESET_CONTROL_SI0_RST_MASK: u32 = 0x0;         // qca6174: 0 (o passo existe, mas nao muda nada)
pub const SOC_RESET_CONTROL_CE_RST_MASK: u32 = 0x1;
pub const SOC_RESET_CONTROL_CPU_WARM_RST_MASK: u32 = 0x40;
pub const SOC_LF_TIMER_CONTROL0: usize = RTC_SOC_BASE + 0x50;
pub const SOC_LF_TIMER_CONTROL0_ENABLE_MASK: u32 = 0x4;
pub const SOC_CHIP_ID: usize = RTC_SOC_BASE + 0xF0;

pub const SOC_CORE_BASE: usize = 0x0003_A000;
pub const CORE_CTRL: usize = SOC_CORE_BASE + 0x0;
pub const CORE_CTRL_CPU_INTR_MASK: u32 = 0x2000;             // "acorda a CPU do alvo"
pub const CORE_CTRL_PCIE_REG_31_MASK: u32 = 0x800;
pub const PCIE_INTR_ENABLE: usize = SOC_CORE_BASE + 0x8;
pub const PCIE_INTR_CLR: usize = SOC_CORE_BASE + 0x14;       // qca6174_regs.pcie_intr_clr_address
pub const PCIE_INTR_FIRMWARE_MASK: u32 = 0x0000_0400;
pub const PCIE_INTR_CE_MASK_ALL: u32 = 0x0007_F800;
pub const FW_INDICATOR: usize = 0x0003_A028;
pub const FW_IND_EVENT_PENDING: u32 = 1;                     // o alvo travou
pub const FW_IND_INITIALIZED: u32 = 2;
pub const TARGET_WAIT_MS: u64 = 3000;                        // ATH10K_PCI_TARGET_WAIT

// ───────────── copy engines ─────────────
pub const CE_COUNT: usize = 8;                               // qca6174_values.ce_count
pub const CE0_BASE: usize = 0x0003_4400;
pub const CE_STRIDE: usize = 0x400;
pub fn ce_base(id: usize) -> usize { CE0_BASE + id * CE_STRIDE }
pub const CE_SR_BA: usize = 0x00;
pub const CE_SR_SIZE: usize = 0x04;
pub const CE_DR_BA: usize = 0x08;
pub const CE_DR_SIZE: usize = 0x0c;
pub const CE_CTRL1: usize = 0x10;                            // dmax 15:0, byte swap src 16, dst 17
pub const CE_HOST_IE: usize = 0x2c;
pub const CE_MISC_IE: usize = 0x34;
pub const CE_SR_WR_INDEX: usize = 0x3c;
pub const CE_DST_WR_INDEX: usize = 0x40;
pub const CE_CURRENT_SRRI: usize = 0x44;
pub const CE_CURRENT_DRRI: usize = 0x48;
pub const CE_SRC_WATERMARK: usize = 0x4c;                    // baixo 31:16, alto 15:0
pub const CE_DST_WATERMARK: usize = 0x50;
pub const CE_CTRL1_DMAX_MASK: u32 = 0xFFFF;
pub const CE_CTRL1_SRC_SWAP: u32 = 1 << 16;
pub const CE_CTRL1_DST_SWAP: u32 = 1 << 17;
pub const CE_HOST_IE_COPY_COMPLETE: u32 = 0x1;
pub const CE_HOST_IE_WM_MASK: u32 = 0x1E;
pub const CE_MISC_IE_ERR_MASK: u32 = 0x7E0;
/// CE_DESC_FLAGS_META_DATA (mascara 0xFFFC, a partir do bit 2).
pub fn desc_meta(transfer_id: u32) -> u16 { ((transfer_id << 2) & 0xFFFC) as u16 }
pub const DIAG_CE: usize = 7;
pub const DIAG_TRANSFER_LIMIT: usize = 2048;

/// Configuracao dos aneis do LADO DO HOST (o tamanho do anel do host e escolha do host: os do Linux sao maiores — 512 no CE1,
/// 8192 no CE4 — e aqui usam 32 para caber em poucas paginas de DMA; o alvo recebe a SUA configuracao em `TARGET_CE_CONFIG`).
/// (src_entradas, dst_entradas, maior transferencia)
pub const HOST_CE_CONFIG: [(u32, u32, u32); CE_COUNT] = [
    (16, 0, 256),     // CE0: host->alvo, controle HTC e BMI
    (0, 32, 2048),    // CE1: alvo->host, HTT + controle HTC (e respostas do BMI)
    (0, 32, 2048),    // CE2: alvo->host, WMI
    (32, 0, 2048),    // CE3: host->alvo, WMI
    (32, 0, 256),     // CE4: host->alvo, HTT
    (0, 0, 0),        // CE5: desligado no QCA6174 (`ath10k_pci_override_ce_config`: o HTT do alvo para o host vem pelo CE1)
    (0, 0, 0),        // CE6: memcpy autonomo do alvo
    (2, 2, 2048),     // CE7: janela de diagnostico (sondado, sem interrupcao)
];

pub const PIPEDIR_IN: u32 = 1;
pub const PIPEDIR_OUT: u32 = 2;
pub const PIPEDIR_INOUT: u32 = 3;
/// `pci_target_ce_config_wlan` (so os 7 primeiros vao para o alvo: `num_target_ce_config_wlan` = 7). (pipe, dir, entradas, maximo, flags)
pub const TARGET_CE_CONFIG: [(u32, u32, u32, u32, u32); 7] = [
    (0, PIPEDIR_OUT, 32, 256, 0),
    (1, PIPEDIR_IN, 32, 2048, 0),
    (2, PIPEDIR_IN, 64, 2048, 0),
    (3, PIPEDIR_OUT, 32, 2048, 0),
    (4, PIPEDIR_OUT, 256, 256, 0),
    (5, PIPEDIR_OUT, 32, 2048, 0), // override do QCA6174 (`ath10k_pci_override_ce_config`)
    (6, PIPEDIR_INOUT, 32, 4096, 0),
];

// ───────────── servicos HTC (htc.h) ─────────────
pub const fn svc(group: u16, idx: u16) -> u16 { (group << 8) | idx }
pub const SVC_RSVD_CTRL: u16 = svc(0, 1);
pub const SVC_WMI_CONTROL: u16 = svc(1, 0);
pub const SVC_WMI_DATA_BE: u16 = svc(1, 1);
pub const SVC_WMI_DATA_BK: u16 = svc(1, 2);
pub const SVC_WMI_DATA_VI: u16 = svc(1, 3);
pub const SVC_WMI_DATA_VO: u16 = svc(1, 4);
pub const SVC_HTT_DATA_MSG: u16 = svc(3, 0);
pub const SVC_TEST_RAW_STREAMS: u16 = svc(254, 0);
/// `pci_target_service_to_ce_map_wlan` (servico, direcao, pipe), terminado por zeros.
pub const SERVICE_TO_PIPE: [(u32, u32, u32); 17] = [
    (SVC_WMI_DATA_VO as u32, PIPEDIR_OUT, 3), (SVC_WMI_DATA_VO as u32, PIPEDIR_IN, 2),
    (SVC_WMI_DATA_BK as u32, PIPEDIR_OUT, 3), (SVC_WMI_DATA_BK as u32, PIPEDIR_IN, 2),
    (SVC_WMI_DATA_BE as u32, PIPEDIR_OUT, 3), (SVC_WMI_DATA_BE as u32, PIPEDIR_IN, 2),
    (SVC_WMI_DATA_VI as u32, PIPEDIR_OUT, 3), (SVC_WMI_DATA_VI as u32, PIPEDIR_IN, 2),
    (SVC_WMI_CONTROL as u32, PIPEDIR_OUT, 3), (SVC_WMI_CONTROL as u32, PIPEDIR_IN, 2),
    (SVC_RSVD_CTRL as u32, PIPEDIR_OUT, 0), (SVC_RSVD_CTRL as u32, PIPEDIR_IN, 1),
    (SVC_TEST_RAW_STREAMS as u32, PIPEDIR_OUT, 0), (SVC_TEST_RAW_STREAMS as u32, PIPEDIR_IN, 1),
    (SVC_HTT_DATA_MSG as u32, PIPEDIR_OUT, 4), (SVC_HTT_DATA_MSG as u32, PIPEDIR_IN, 1), // entrada 15: override do QCA6174
    (0, 0, 0),
];
/// Pipe usado para ENVIAR a cada servico (o mesmo mapa visto do host).
pub fn ul_pipe(svc: u16) -> Option<usize> { SERVICE_TO_PIPE.iter().find(|e| e.0 == svc as u32 && e.1 == PIPEDIR_OUT).map(|e| e.2 as usize) }

// ───────────── area "host interest" na RAM do alvo (targaddrs.h) ─────────────
pub const HOST_INTEREST: u32 = 0x0040_0800;                  // QCA988X_HOST_INTEREST_ADDRESS (o ath10k usa a mesma para todos)
pub const HI_APP_HOST_INTEREST: u32 = 0x00;
pub const HI_OPTION_FLAG: u32 = 0x10;
pub const HI_SERIAL_ENABLE: u32 = 0x14;
pub const HI_BE: u32 = 0x44;
pub const HI_BOARD_DATA: u32 = 0x54;
pub const HI_BOARD_DATA_INITIALIZED: u32 = 0x58;
pub const HI_DBG_UART_TXPIN: u32 = 0x80;
pub const HI_BOARD_EXT_DATA: u32 = 0xac;
pub const HI_HCI_UART_PWR_MGMT_PARAMS_EXT: u32 = 0xbc;
pub const HI_OPTION_FLAG2: u32 = 0xcc;
pub const HI_INTERCONNECT_STATE: u32 = 0xf8;
pub const HI_EARLY_ALLOC: u32 = 0x100;
pub const HI_FW_SWAP: u32 = 0x104;
pub fn hi(item: u32) -> u32 { HOST_INTEREST + item }
pub const HI_OPTION_NUM_DEV_SHIFT: u32 = 9;
pub const HI_OPTION_FW_MODE_AP: u32 = 2;
pub const HI_OPTION_FW_MODE_SHIFT: u32 = 12;
pub const HI_OPTION_MAC_ADDR_METHOD_SHIFT: u32 = 3;
pub const HI_OPTION_EARLY_CFG_DONE: u32 = 0x10;
pub const HI_EARLY_ALLOC_MAGIC: u32 = 0x6d8a;
pub const HI_EARLY_ALLOC_MAGIC_SHIFT: u32 = 16;
pub const HI_EARLY_ALLOC_MAGIC_MASK: u32 = 0xffff_0000;
pub const HI_EARLY_ALLOC_IRAM_BANKS_MASK: u32 = 0xf;
pub const HI_EARLY_ALLOC_IRAM_BANKS_SHIFT: u32 = 0;
/// `struct pcie_state`: offsets de pipe_cfg_addr, svc_to_pipe_map e config_flags.
pub const PCIE_STATE_PIPE_CFG: u32 = 0;
pub const PCIE_STATE_SVC_MAP: u32 = 4;
pub const PCIE_STATE_CONFIG_FLAGS: u32 = 32;
pub const PCIE_CONFIG_FLAG_ENABLE_L1: u32 = 1;

// ───────────── QCA6174 hw3.2 (core.c, hw.h) ─────────────
pub const QCA6174_HW_3_2_VERSION: u32 = 0x0503_0000;
pub const QCA6174_HW_3_2_CHIP_ID_REV: u32 = 10;
pub const PATCH_LOAD_ADDR: u32 = 0x1234;                     // QCA6174_HW_3_0_PATCH_LOAD_ADDR
pub const BOARD_DATA_SZ: usize = 8192;                       // QCA6174_BOARD_DATA_SZ
pub const UART_PIN: u32 = 6;
pub const HTC_PROTOCOL_VERSION: u32 = 2;
pub const PCI_DEVICE_ID: u32 = 0x003E;
/// Bancos de IRAM (`ath10k_pci_get_num_banks`): 9 para as revisoes 3.0/3.1/3.2, 3 para 1.0-2.2, 2 para 1.3.
pub fn num_banks(chip_id: u32) -> u32 {
    match (chip_id & 0xF00) >> 8 { 0 | 1 | 3 | 4 => 3, 2 => 2, 5 | 8 | 9 | 10 => 9, _ => 1 }
}
/// Endereco do alvo -> endereco no espaco do copy engine (`ath10k_pci_qca6174_targ_cpu_to_ce_addr`).
pub fn targ_cpu_to_ce_addr(core_ctrl: u32, addr: u32) -> u32 {
    ((core_ctrl & 0x7ff) << 21) | if addr >= 0x100000 { 0x100000 } else { 0 } | (addr & 0xfffff)
}

/// O que o driver precisa do hardware. Na GUI: a BAR0 mapeada + UMA arena de DMA fisicamente contigua; nos testes: o simulador.
pub trait Hw {
    fn rd(&mut self, off: usize) -> u32;
    fn wr(&mut self, off: usize, v: u32);
    /// Espera `ms` milissegundos (0 = so cede a CPU).
    fn sleep_ms(&mut self, ms: u32);
    fn now_ms(&mut self) -> u64;
    /// Endereco FISICO (32 bits: o alvo so enxerga 32) do inicio da arena e seu tamanho.
    fn dma_phys(&self) -> u32;
    fn dma_len(&self) -> usize;
    fn dma_read(&mut self, off: usize, out: &mut [u8]);
    fn dma_write(&mut self, off: usize, data: &[u8]);
    /// Registro de diagnostico (cada passo que mexe no hardware e anotado ANTES de ser feito).
    fn log(&mut self, _msg: &str) {}
    /// Bytes aleatorios para o SNonce do WPA2. A implementacao padrao (xorshift do relogio) so serve para testes: o Fer
    /// sobrescreve com RDRAND.
    fn fill_random(&mut self, out: &mut [u8]) {
        let mut x = self.now_ms() ^ 0x9E37_79B9_7F4A_7C15;
        for b in out.iter_mut() { x ^= x << 13; x ^= x >> 7; x ^= x << 17; *b = x as u8; }
    }
}

pub fn dma_u32<H: Hw + ?Sized>(h: &mut H, off: usize) -> u32 { let mut b = [0u8; 4]; h.dma_read(off, &mut b); u32::from_le_bytes(b) }
pub fn dma_u16<H: Hw + ?Sized>(h: &mut H, off: usize) -> u16 { let mut b = [0u8; 2]; h.dma_read(off, &mut b); u16::from_le_bytes(b) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constants_match_the_linux_tables() {
        assert_eq!(ce_base(7), 0x36000, "qca6174_regs.ce7_base_address");
        assert_eq!(desc_meta(0xFFFF_FFFF), 0xFFFC, "BMI envia transfer_id -1");
        assert_eq!(targ_cpu_to_ce_addr(0x0000_0001, 0x0040_0800), (1 << 21) | 0x100000 | 0x00800);
        assert_eq!(targ_cpu_to_ce_addr(0, 0x1234), 0x1234);
        assert_eq!(num_banks(0x0034_0aff), 9, "chip do Surface Go (rev 0xA = hw3.2)");
        assert_eq!(ul_pipe(SVC_WMI_CONTROL), Some(3));
        assert_eq!(ul_pipe(SVC_HTT_DATA_MSG), Some(4));
        assert_eq!(ul_pipe(SVC_RSVD_CTRL), Some(0));
        assert_eq!(SVC_TEST_RAW_STREAMS, 0xFE00);
        assert_eq!(hi(HI_INTERCONNECT_STATE), 0x4008f8);
        // override do QCA6174: o host nao usa o CE5 e recebe o HTT pelo CE1
        assert_eq!(HOST_CE_CONFIG[5], (0, 0, 0));
        assert_eq!(SERVICE_TO_PIPE[15], (SVC_HTT_DATA_MSG as u32, PIPEDIR_IN, 1));
    }
}
