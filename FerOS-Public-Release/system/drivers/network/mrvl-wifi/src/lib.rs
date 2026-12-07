//! Driver de Wi-Fi do Surface Go — **somente identificação e contrato; não há rádio funcionando.**
//!
//! O Surface Go (1ª geração) usa o **Marvell Avastar 88W8897** (PCIe 11ab:2b38; Wi-Fi 802.11ac 2x2 + Bluetooth 4.1),
//! e não um chip Intel. Fazer esse chip funcionar exige, no mínimo:
//!   1. mapear a BAR do dispositivo (o kernel do Fer ainda não dá MMIO/PCI ao Ring 3);
//!   2. **carregar o firmware proprietário** da Marvell (`mrvl/pcie8897_uapsta.bin` no Linux), que **não tenho nem posso
//!      distribuir** neste projeto, e fazer o handshake de boot do firmware;
//!   3. uma pilha 802.11 (varredura, associação, WPA2/WPA3, DHCP, TCP/IP) que o Fer também ainda não tem.
//!
//! Por isso este crate só oferece: reconhecer o chip, informar o **estado honesto** (`NeedsFirmware`) e uma interface
//! (`WifiOps`) cujas operações devolvem `Err(Unsupported)`/`Err(NoFirmware)` em vez de fingir que funcionam. Quando houver
//! um driver real, ele implementa `WifiOps` sem mudar quem usa (ex.: a página Wi-Fi das Configurações).
//! Bluetooth (mesmo chip, outro driver) está fora deste crate.
#![no_std]
#[cfg(test)]
extern crate std;

pub const MARVELL_VENDOR: u16 = 0x11AB;
pub const W8897_DEVICE: u16 = 0x2B38;
pub const FIRMWARE_NAME: &str = "mrvl/pcie8897_uapsta.bin";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciId { pub vendor: u16, pub device: u16 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotThisChip,
    /// Sem o firmware do fabricante o chip não liga o rádio.
    NoFirmware,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Chip encontrado no PCI, mas nada foi inicializado.
    NeedsFirmware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ssid { pub len: u8, pub bytes: [u8; 32] }

/// Contrato que qualquer driver de Wi-Fi do Fer deve cumprir.
pub trait WifiOps {
    fn state(&self) -> State;
    /// Faz uma varredura e chama `found(ssid, intensidade_dbm)` por rede.
    fn scan(&mut self, found: &mut dyn FnMut(Ssid, i8)) -> Result<(), Error>;
    fn connect(&mut self, ssid: &[u8], passphrase: &[u8]) -> Result<(), Error>;
}

pub struct Marvell8897 { _priv: () }

/// Reconhece o chip; devolve um driver no estado `NeedsFirmware`.
pub fn probe(id: PciId) -> Result<Marvell8897, Error> {
    if id.vendor == MARVELL_VENDOR && id.device == W8897_DEVICE { Ok(Marvell8897 { _priv: () }) } else { Err(Error::NotThisChip) }
}

impl WifiOps for Marvell8897 {
    fn state(&self) -> State { State::NeedsFirmware }
    fn scan(&mut self, _: &mut dyn FnMut(Ssid, i8)) -> Result<(), Error> { Err(Error::NoFirmware) }
    fn connect(&mut self, _: &[u8], _: &[u8]) -> Result<(), Error> { Err(Error::NoFirmware) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_88w8897_is_recognised() {
        assert!(probe(PciId { vendor: 0x11AB, device: 0x2B38 }).is_ok());
        assert_eq!(probe(PciId { vendor: 0x8086, device: 0x2B38 }).err(), Some(Error::NotThisChip));
        assert_eq!(probe(PciId { vendor: 0x11AB, device: 0x2B36 }).err(), Some(Error::NotThisChip));
    }

    #[test]
    fn without_firmware_nothing_pretends_to_work() {
        let mut w = probe(PciId { vendor: MARVELL_VENDOR, device: W8897_DEVICE }).unwrap();
        assert_eq!(w.state(), State::NeedsFirmware);
        let mut n = 0;
        assert_eq!(w.scan(&mut |_, _| n += 1), Err(Error::NoFirmware));
        assert_eq!(n, 0, "nenhuma rede inventada");
        assert_eq!(w.connect(b"casa", b"senha"), Err(Error::NoFirmware));
    }
}
