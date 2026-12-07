//! Leitor de bits para cabeçalhos de vídeo (H.264/HEVC): Exp-Golomb e remoção dos bytes de prevenção de emulação
//! (`00 00 03`). As posições contam bits **depois** da remoção (o domínio RBSP), que é como o VA-API e o MFX da Intel
//! medem o começo dos dados do slice (`slice_data_bit_offset`).
use alloc::vec::Vec;

/// Tira os bytes de prevenção de emulação de uma NAL (cabeçalho incluído).
pub fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 { zeros = 0; continue; }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    out
}

#[derive(Clone)]
pub struct Bits<'a> { d: &'a [u8], pos: usize }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Eof;

impl<'a> Bits<'a> {
    pub fn new(d: &'a [u8]) -> Self { Bits { d, pos: 0 } }
    /// Bits já lidos.
    pub fn pos(&self) -> usize { self.pos }
    pub fn left(&self) -> usize { (self.d.len() * 8).saturating_sub(self.pos) }
    pub fn u1(&mut self) -> Result<bool, Eof> {
        let byte = *self.d.get(self.pos / 8).ok_or(Eof)?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(b != 0)
    }
    pub fn u(&mut self, n: u32) -> Result<u32, Eof> {
        let mut v = 0u32;
        for _ in 0..n { v = (v << 1) | self.u1()? as u32; }
        Ok(v)
    }
    pub fn skip(&mut self, n: usize) -> Result<(), Eof> {
        if self.left() < n { return Err(Eof); }
        self.pos += n;
        Ok(())
    }
    /// ue(v)
    pub fn ue(&mut self) -> Result<u32, Eof> {
        let mut zeros = 0;
        while !self.u1()? { zeros += 1; if zeros > 31 { return Err(Eof); } }
        if zeros == 0 { return Ok(0); }
        Ok(((1u64 << zeros) - 1 + self.u(zeros)? as u64) as u32)
    }
    /// se(v)
    pub fn se(&mut self) -> Result<i32, Eof> {
        let k = self.ue()? as i64;
        Ok(if k & 1 == 1 { (k + 1) / 2 } else { -(k / 2) } as i32)
    }
    pub fn byte_aligned(&self) -> bool { self.pos % 8 == 0 }
    /// Há dados além do bit de parada (`more_rbsp_data`)?
    pub fn more_rbsp_data(&self) -> bool {
        if self.pos >= self.d.len() * 8 { return false; }
        // último bit 1 do buffer = rbsp_stop_one_bit
        let Some(last) = self.d.iter().rposition(|&b| b != 0) else { return false };
        let stop = last * 8 + 7 - self.d[last].trailing_zeros() as usize;
        self.pos < stop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_golomb_and_emulation_prevention() {
        // 1 | 010 | 011 | 00100 | 00101 -> 0,1,2,3,4 ; se: 1 -> 0, 010 -> 1, 011 -> -1
        let d = [0b1010_0110, 0b0100_0010, 0b1000_0000];
        let mut b = Bits::new(&d);
        assert_eq!((b.ue(), b.ue(), b.ue(), b.ue(), b.ue()), (Ok(0), Ok(1), Ok(2), Ok(3), Ok(4)));
        assert_eq!(b.pos(), 1 + 3 + 3 + 5 + 5);
        let mut s = Bits::new(&[0b1010_0110]);
        assert_eq!((s.se(), s.se(), s.se()), (Ok(0), Ok(1), Ok(-1)));
        assert_eq!(unescape(&[0x65, 0, 0, 3, 1, 0, 0, 3, 0, 3]), alloc::vec![0x65, 0, 0, 1, 0, 0, 0, 3]);
        assert!(Bits::new(&[0x80]).more_rbsp_data() == false);
        let mut m = Bits::new(&[0b1100_0000]);
        assert!(m.more_rbsp_data());
        m.u1().unwrap();
        assert!(!m.more_rbsp_data(), "só falta o bit de parada");
    }
}
