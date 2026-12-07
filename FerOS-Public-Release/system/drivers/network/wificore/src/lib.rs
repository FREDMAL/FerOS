//! Wi-Fi Marvell 88W8897 (PCIe 11AB:2B38, o do Surface Go 1) — **estágio 1: somente leitura**.
//!
//! O que existe: ler os registradores "scratch" e de interrupção da BAR0 (os mesmos que o driver `mwifiex_pcie` do Linux consulta)
//! e dizer, em texto, em que estado o chip está: desligado, esperando o firmware, ou com o firmware rodando.
//!
//! O que NÃO existe (e por quê): varredura de redes, conexão e tráfego. Isso exige, nesta ordem: (1) o arquivo de firmware
//! proprietário da Marvell (`pcie8897_uapsta.bin`; agora guardado em `firmware/`, mas ainda não usado), (2) DMA/bus-master para o chip
//! (a lista de PCI do kernel ainda tem `dma:false` para ele), (3) filas de descritores TX/RX/eventos/comandos, (4) o protocolo de
//! comandos do firmware (scan, associate) e (5) WPA2/WPA3 (4-way handshake) no próprio Fer. Nada disso foi escrito ainda,
//! e não dá para validar no QEMU: só o aparelho responde. Os offsets vêm do `pcie.h` do Linux; o decodificador é testado com um
//! arquivo de registradores simulado.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod fw;
pub mod ring;
pub mod sha256;

use alloc::{format, string::String, vec::Vec};

pub const VENDOR: u16 = 0x11AB;
pub const DEVICE: u16 = 0x2B38;
pub const BAR0_LEN: usize = 2 * 1024 * 1024;
/// Nome do arquivo de firmware que o driver do Linux pede (fica em /lib/firmware/mrvl/).
pub const FIRMWARE_NAME: &str = "mrvl/pcie8897_uapsta.bin";
/// Onde o Fer procura o firmware, se o usuário o colocar no disco.
pub const FIRMWARE_PATHS: [&str; 2] = ["/downloads/pcie8897_uapsta.bin", "/downloads/mrvl/pcie8897_uapsta.bin"];

// Registradores da BAR0 (offsets do pcie.h do mwifiex).
pub const SCRATCH_0: usize = 0xC10; // cmd_addr_lo
pub const SCRATCH_1: usize = 0xC14; // cmd_addr_hi
pub const CPU_INT_EVENT: usize = 0xC18;
pub const CPU_INT_STATUS: usize = 0xC1C;
pub const HOST_INT_STATUS: usize = 0xC30;
pub const HOST_INT_MASK: usize = 0xC34;
pub const HOST_INT_STATUS_MASK: usize = 0xC3C;
pub const SCRATCH_2: usize = 0xC40; // cmd_size
pub const SCRATCH_3: usize = 0xC44; // fw_status
pub const SCRATCH_12: usize = 0xCF0; // drv_rdy
pub const SCRATCH_13: usize = 0xCF4;
pub const SCRATCH_14: usize = 0xCF8;
pub const SCRATCH_15: usize = 0xCFC;
/// Valor de `fw_status` com o firmware pronto (`FIRMWARE_READY_PCIE` no Linux; o byte baixo varia).
pub const FW_READY_PREFIX: u32 = 0xFEDC_BA00;

pub trait Mmio {
    fn rd(&mut self, off: usize) -> u32;
}

const REGS: [(&str, usize); 12] = [
    ("SCRATCH_0 (cmd_addr_lo)", SCRATCH_0), ("SCRATCH_1 (cmd_addr_hi)", SCRATCH_1), ("CPU_INT_EVENT", CPU_INT_EVENT),
    ("CPU_INT_STATUS", CPU_INT_STATUS), ("HOST_INT_STATUS", HOST_INT_STATUS), ("HOST_INT_MASK", HOST_INT_MASK),
    ("HOST_INT_STATUS_MASK", HOST_INT_STATUS_MASK), ("SCRATCH_2 (cmd_size)", SCRATCH_2), ("SCRATCH_3 (fw_status)", SCRATCH_3),
    ("SCRATCH_12 (drv_ready)", SCRATCH_12), ("SCRATCH_13", SCRATCH_13), ("SCRATCH_14", SCRATCH_14),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwState {
    /// Todas as leituras deram 0xFFFFFFFF: o chip não responde (desligado, em D3 ou fora do barramento).
    NoResponse,
    /// `fw_status` é 0: o chip está vivo e espera o firmware ser baixado pelo host.
    WaitingForFirmware,
    /// `fw_status` com o padrão de "firmware pronto".
    Ready,
    /// Responde, mas com um valor que este decodificador não conhece (mostrado cru).
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub regs: Vec<(&'static str, usize, u32)>,
    pub fw_status: u32,
    pub state: FwState,
}

pub fn probe(m: &mut dyn Mmio) -> Report {
    let regs: Vec<(&'static str, usize, u32)> = REGS.iter().map(|&(n, o)| (n, o, m.rd(o))).collect();
    let fw_status = regs.iter().find(|r| r.1 == SCRATCH_3).map(|r| r.2).unwrap_or(0);
    let state = if regs.iter().all(|r| r.2 == 0xFFFF_FFFF) { FwState::NoResponse }
        else if fw_status == 0 { FwState::WaitingForFirmware }
        else if fw_status & 0xFFFF_FF00 == FW_READY_PREFIX { FwState::Ready }
        else { FwState::Unknown };
    Report { regs, fw_status, state }
}

impl Report {
    pub fn summary(&self) -> String {
        match self.state {
            FwState::NoResponse => "chip não responde na BAR0 (0xFFFFFFFF): desligado/em repouso — sem driver ainda".into(),
            FwState::WaitingForFirmware => "chip vivo, esperando o firmware (fw_status=0) — o driver de download ainda não existe".into(),
            FwState::Ready => format!("firmware já rodando (fw_status={:08x}) — o driver de comandos ainda não existe", self.fw_status),
            FwState::Unknown => format!("chip responde com fw_status={:08x}, estado desconhecido para este decodificador", self.fw_status),
        }
    }
    pub fn lines(&self) -> Vec<String> {
        let mut v: Vec<String> = self.regs.iter().map(|&(n, o, x)| format!("BAR0+{:04x} {:<24} = {:08x}", o, n, x)).collect();
        v.push(format!("estado: {}", self.summary()));
        v
    }
}

/// Decodifica o registrador de comando/status do PCI (offset 4).
pub fn pci_command(cmd: u32) -> String {
    format!("io {} · memória {} · bus-master {} · int-disable {}", on(cmd & 1), on(cmd & 2), on(cmd & 4), on(cmd & 0x400))
}
fn on(b: u32) -> &'static str { if b != 0 { "sim" } else { "não" } }

/// O que falta para o Wi-Fi funcionar de verdade, na ordem em que precisa ser feito.
pub fn roadmap(firmware_size: Option<usize>) -> Vec<String> {
    alloc::vec![
        format!("[1] ler o chip (somente leitura) — FEITO (este diagnóstico)"),
        match firmware_size {
            Some(n) => format!("[2] arquivo de firmware {} — ENCONTRADO ({} bytes); ainda não é enviado ao chip", FIRMWARE_NAME, n),
            None => format!("[2] arquivo de firmware {} — NÃO ENCONTRADO; copie-o para /downloads (a Marvell não permite redistribuí-lo)", FIRMWARE_NAME),
        },
        "[3] liberar DMA/bus-master para o 88W8897 no kernel (hoje dma:false) — A FAZER".into(),
        "[4] baixar o firmware e iniciar as filas de descritores (comando, resposta, eventos, TX, RX) — A FAZER".into(),
        "[5] comandos do firmware: ligar o rádio, varrer redes (scan), associar — A FAZER".into(),
        "[6] WPA2-PSK (PBKDF2 + 4-way handshake + AES-CCMP) e pilha IP sobre o Wi-Fi — A FAZER".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    struct Fake(BTreeMap<usize, u32>, u32);
    impl Mmio for Fake {
        fn rd(&mut self, off: usize) -> u32 { *self.0.get(&off).unwrap_or(&self.1) }
    }
    #[test]
    fn dead_chip_reads_all_ones() {
        let r = probe(&mut Fake(BTreeMap::new(), 0xFFFF_FFFF));
        assert_eq!(r.state, FwState::NoResponse);
        assert!(r.summary().contains("não responde"));
    }
    #[test]
    fn waiting_ready_and_unknown() {
        assert_eq!(probe(&mut Fake(BTreeMap::new(), 0)).state, FwState::WaitingForFirmware);
        let mut m = BTreeMap::new();
        m.insert(SCRATCH_3, 0xFEDC_BA00);
        assert_eq!(probe(&mut Fake(m.clone(), 0)).state, FwState::Ready);
        m.insert(SCRATCH_3, 0x1234_5678);
        let r = probe(&mut Fake(m, 0));
        assert_eq!(r.state, FwState::Unknown);
        assert!(r.lines().iter().any(|l| l.contains("12345678")));
    }
    #[test]
    fn offsets_match_linux_pcie_h() {
        let names: Vec<_> = REGS.iter().map(|r| r.1).collect();
        assert_eq!(names[..4], [0xC10, 0xC14, 0xC18, 0xC1C]);
        assert!(names.contains(&0xC44) && names.contains(&0xCF0));
    }
    #[test]
    fn pci_command_and_roadmap() {
        assert!(pci_command(0x0006).contains("memória sim") && pci_command(0x0006).contains("bus-master sim"));
        assert!(roadmap(None)[1].contains("NÃO ENCONTRADO"));
        assert!(roadmap(Some(10))[1].contains("ENCONTRADO (10 bytes)"));
    }
}
