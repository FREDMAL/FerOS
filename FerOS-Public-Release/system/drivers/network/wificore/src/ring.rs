//! ETAPA 4 — anéis de descritores (TX/RX/eventos), SÓ a estrutura de dados, testada no host. Nada é escrito no chip.
//!
//! O layout do descritor (endereço físico de 64 bits, tamanho, flags) e o tamanho de 16 bytes por entrada vêm da MEMÓRIA do
//! `mwifiex_pcie_buf_desc` do Linux e **não foram confirmados**: ficam como constantes para corrigir na etapa 5, em frente ao chip.
use alloc::vec::Vec;

pub const DESC_SIZE: usize = 16;

/// Uma entrada do anel, como o chip a veria na memória.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Desc { pub paddr: u64, pub len: u16, pub flags: u16 }

impl Desc {
    pub fn to_bytes(self) -> [u8; DESC_SIZE] {
        let mut b = [0u8; DESC_SIZE];
        b[0..8].copy_from_slice(&self.paddr.to_le_bytes());
        b[8..10].copy_from_slice(&self.len.to_le_bytes());
        b[10..12].copy_from_slice(&self.flags.to_le_bytes());
        b
    }
    pub fn from_bytes(b: &[u8; DESC_SIZE]) -> Desc {
        Desc { paddr: u64::from_le_bytes(b[0..8].try_into().unwrap()), len: u16::from_le_bytes([b[8], b[9]]), flags: u16::from_le_bytes([b[10], b[11]]) }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RingError { Full, Empty, BadSize, Unaligned }

/// Anel produtor/consumidor de `n` entradas (potência de 2). `head` = próxima a preencher, `tail` = próxima a consumir;
/// os índices contam voltas (0..2n) para distinguir cheio de vazio.
pub struct Ring { mem: Vec<u8>, n: usize, head: usize, tail: usize }

impl Ring {
    pub fn new(n: usize) -> Result<Ring, RingError> {
        if n == 0 || !n.is_power_of_two() || n > 4096 { return Err(RingError::BadSize); }
        Ok(Ring { mem: alloc::vec![0; n * DESC_SIZE], n, head: 0, tail: 0 })
    }
    pub fn len(&self) -> usize { (self.head + 2 * self.n - self.tail) % (2 * self.n) }
    pub fn is_empty(&self) -> bool { self.head == self.tail }
    pub fn is_full(&self) -> bool { self.len() == self.n }
    pub fn capacity(&self) -> usize { self.n }
    /// Bytes que o chip leria (o endereço físico desta área é o que iria para o registrador de base do anel).
    pub fn memory(&self) -> &[u8] { &self.mem }
    fn slot(&self, i: usize) -> core::ops::Range<usize> { let s = (i % self.n) * DESC_SIZE; s..s + DESC_SIZE }

    /// O host entrega um buffer ao chip. Recusa buffer não alinhado a 8 bytes ou de tamanho zero.
    pub fn push(&mut self, d: Desc) -> Result<usize, RingError> {
        if d.paddr % 8 != 0 || d.len == 0 { return Err(RingError::Unaligned); }
        if self.is_full() { return Err(RingError::Full); }
        let r = self.slot(self.head);
        self.mem[r].copy_from_slice(&d.to_bytes());
        self.head = (self.head + 1) % (2 * self.n);
        Ok(self.head)
    }
    /// O host recolhe a entrada mais antiga já usada pelo chip.
    pub fn pop(&mut self) -> Result<Desc, RingError> {
        if self.is_empty() { return Err(RingError::Empty); }
        let r = self.slot(self.tail);
        let d = Desc::from_bytes(self.mem[r].try_into().unwrap());
        self.tail = (self.tail + 1) % (2 * self.n);
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(i: u64) -> Desc { Desc { paddr: 0x1000 + i * 0x800, len: 1500, flags: 3 } }
    #[test]
    fn descriptor_roundtrip_is_little_endian() {
        let x = Desc { paddr: 0x1122_3344_5566_7788, len: 0xABCD, flags: 0x0102 };
        let b = x.to_bytes();
        assert_eq!(&b[..8], &[0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
        assert_eq!(Desc::from_bytes(&b), x);
    }
    #[test]
    fn rejects_bad_sizes() {
        for n in [0, 3, 6, 8192] { assert_eq!(Ring::new(n).err(), Some(RingError::BadSize)); }
        assert!(Ring::new(8).is_ok());
    }
    #[test]
    fn fills_wraps_and_drains_in_order() {
        let mut r = Ring::new(4).unwrap();
        assert!(r.is_empty());
        for i in 0..4 { r.push(d(i)).unwrap(); }
        assert!(r.is_full());
        assert_eq!(r.push(d(9)), Err(RingError::Full));
        assert_eq!(r.pop().unwrap(), d(0));
        r.push(d(4)).unwrap(); // dá a volta
        for i in 1..5 { assert_eq!(r.pop().unwrap(), d(i)); }
        assert_eq!(r.pop(), Err(RingError::Empty));
        assert_eq!(r.len(), 0);
        for k in 0..50 { r.push(d(k)).unwrap(); assert_eq!(r.pop().unwrap(), d(k)); }
    }
    #[test]
    fn refuses_unaligned_or_empty_buffers() {
        let mut r = Ring::new(2).unwrap();
        assert_eq!(r.push(Desc { paddr: 0x1001, len: 10, flags: 0 }), Err(RingError::Unaligned));
        assert_eq!(r.push(Desc { paddr: 0x1000, len: 0, flags: 0 }), Err(RingError::Unaligned));
        assert!(r.is_empty());
    }
    #[test]
    fn memory_holds_the_descriptors_the_chip_would_read() {
        let mut r = Ring::new(2).unwrap();
        r.push(d(1)).unwrap();
        assert_eq!(r.memory().len(), 2 * DESC_SIZE);
        assert_eq!(Desc::from_bytes(r.memory()[..16].try_into().unwrap()), d(1));
    }
}
