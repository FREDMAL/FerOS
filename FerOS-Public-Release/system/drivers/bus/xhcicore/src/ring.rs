//! TRBs e aneis (comando e transferencia) na memoria de DMA.
use crate::hw::*;

pub const TRB_SIZE: usize = 16;

// Tipos de TRB.
pub const T_NORMAL: u32 = 1;
pub const T_SETUP: u32 = 2;
pub const T_DATA: u32 = 3;
pub const T_STATUS: u32 = 4;
pub const T_LINK: u32 = 6;
pub const C_ENABLE_SLOT: u32 = 9;
pub const C_DISABLE_SLOT: u32 = 10;
pub const C_ADDRESS: u32 = 11;
pub const C_CONFIGURE: u32 = 12;
pub const C_EVALUATE: u32 = 13;
pub const C_RESET_EP: u32 = 14;
pub const C_STOP_EP: u32 = 15;
pub const C_SET_TR_DEQ: u32 = 16;
pub const C_NOOP: u32 = 23;
pub const E_TRANSFER: u32 = 32;
pub const E_COMMAND: u32 = 33;
pub const E_PORT: u32 = 34;

pub const CC_SUCCESS: u8 = 1;
pub const CC_STALL: u8 = 6;
pub const CC_SHORT: u8 = 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Trb { pub param: u64, pub status: u32, pub control: u32 }

impl Trb {
    pub fn kind(&self) -> u32 { self.control >> 10 & 0x3F }
    pub fn cycle(&self) -> bool { self.control & 1 != 0 }
    pub fn code(&self) -> u8 { (self.status >> 24) as u8 }
    pub fn slot(&self) -> u8 { (self.control >> 24) as u8 }
}

pub fn read_trb(h: &dyn Hw, off: usize) -> Trb {
    // O xHC publica o dword de controle/cycle por ultimo. Leia-o primeiro e
    // adquira a barreira antes de consumir os demais campos do evento.
    let mut ctl = [0u8; 4];
    h.dma_read(off + 12, &mut ctl);
    dma_rmb();
    let mut b = [0u8; 12];
    h.dma_read(off, &mut b);
    Trb { param: u64::from_le_bytes(b[0..8].try_into().unwrap()), status: u32::from_le_bytes(b[8..12].try_into().unwrap()), control: u32::from_le_bytes(ctl) }
}
/// Escreve o TRB com o dword de controle (que tem o bit de ciclo) por ultimo, para o xHC nunca ver um TRB pela metade.
pub fn write_trb(h: &mut dyn Hw, off: usize, t: Trb) {
    let mut b = [0u8; 12];
    b[0..8].copy_from_slice(&t.param.to_le_bytes());
    b[8..12].copy_from_slice(&t.status.to_le_bytes());
    h.dma_write(off, &b);
    dma_wmb();
    h.dma_write(off + 12, &t.control.to_le_bytes());
}

/// Anel de producao (comandos ou transferencias): `cap` TRBs, o ultimo e um Link de volta ao inicio.
#[derive(Clone, Debug)]
pub struct Ring { pub off: usize, pub cap: usize, pub enq: usize, pub cycle: bool }

impl Ring {
    pub fn new(h: &mut dyn Hw, off: usize, cap: usize) -> Ring {
        dma_zero(h, off, cap * TRB_SIZE);
        Ring { off, cap, enq: 0, cycle: true }
    }
    pub fn phys(&self, base: u64) -> u64 { base + self.off as u64 }
    /// Endereco fisico do proximo TRB a ser escrito (valor de `TR Dequeue Pointer` apos um reset do endpoint).
    pub fn enq_phys(&self, h: &dyn Hw) -> u64 { h.dma_phys() + (self.off + self.enq * TRB_SIZE) as u64 }
    /// Empilha um TRB (o bit de ciclo e posto aqui). Devolve o endereco fisico dele, que volta no evento.
    pub fn push(&mut self, h: &mut dyn Hw, param: u64, status: u32, control: u32) -> u64 {
        let at = self.off + self.enq * TRB_SIZE;
        let ctl = (control & !1) | self.cycle as u32;
        write_trb(h, at, Trb { param, status, control: ctl });
        let base = h.dma_phys();
        let phys = base + at as u64;
        self.enq += 1;
        if self.enq == self.cap - 1 {
            let link = self.off + self.enq * TRB_SIZE;
            write_trb(h, link, Trb { param: self.phys(base), status: 0, control: T_LINK << 10 | 1 << 1 | self.cycle as u32 });
            self.enq = 0;
            self.cycle = !self.cycle;
        }
        phys
    }
}
