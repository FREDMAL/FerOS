//! C18: as ultimas linhas `[LAT]` (latencias que passaram do limite: trabalhador de arquivos, trava global, semaforos e
//! portas) guardadas na memoria, para a interface gravar em `/downloads/latencias.txt`. No aparelho nao ha serial: sem
//! isto as medicoes so existiam no QEMU.

use core::fmt::Write;

pub const SLOTS: usize = 64;
pub const LINE: usize = 200;

pub struct LatRing {
    lines: [[u8; LINE]; SLOTS],
    lens: [u8; SLOTS],
    /// Numero de cada linha (1, 2, 3...; 0 = vazia).
    seqs: [u64; SLOTS],
    next: u64,
}

struct Cut<'a> { b: &'a mut [u8; LINE], n: usize }
impl Write for Cut<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        // caractere por caractere: nunca corta um caractere UTF-8 no meio
        for c in s.chars() {
            let c = if c == '\n' || c == '\t' { ' ' } else { c }; // uma linha por registro
            let mut tmp = [0u8; 4];
            let e = c.encode_utf8(&mut tmp).as_bytes();
            if self.n + e.len() > LINE { break; }
            self.b[self.n..self.n + e.len()].copy_from_slice(e);
            self.n += e.len();
        }
        Ok(())
    }
}

impl LatRing {
    pub const fn new() -> Self { Self { lines: [[0; LINE]; SLOTS], lens: [0; SLOTS], seqs: [0; SLOTS], next: 0 } }
    /// Guarda uma linha (cortada em `LINE` bytes); a mais antiga sai quando enche. Devolve o numero dela.
    pub fn push(&mut self, args: core::fmt::Arguments) -> u64 {
        let i = (self.next % SLOTS as u64) as usize;
        let mut w = Cut { b: &mut self.lines[i], n: 0 };
        let _ = w.write_fmt(args);
        self.lens[i] = w.n.min(255) as u8;
        self.next += 1;
        self.seqs[i] = self.next;
        self.next
    }
    /// Copia para `out` as linhas de numero maior que `since`, da mais antiga para a mais nova, no formato
    /// `numero<TAB>texto\n`. Para no que couber inteiro. Devolve os bytes escritos.
    pub fn read(&self, out: &mut [u8], since: u64) -> usize {
        let mut order: [(u64, usize); SLOTS] = [(0, 0); SLOTS];
        let mut k = 0;
        for i in 0..SLOTS { if self.seqs[i] > since { order[k] = (self.seqs[i], i); k += 1; } }
        order[..k].sort_unstable();
        let mut n = 0;
        for &(seq, i) in &order[..k] {
            let mut num = [0u8; 20];
            let mut d = 0;
            let mut v = seq;
            loop { num[19 - d] = b'0' + (v % 10) as u8; d += 1; v /= 10; if v == 0 { break; } }
            let text = &self.lines[i][..self.lens[i] as usize];
            let need = d + 1 + text.len() + 1;
            if n + need > out.len() { break; }
            out[n..n + d].copy_from_slice(&num[20 - d..]);
            out[n + d] = b'\t';
            out[n + d + 1..n + d + 1 + text.len()].copy_from_slice(text);
            out[n + need - 1] = b'\n';
            n += need;
        }
        n
    }
}

impl Default for LatRing { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;

    #[test]
    fn keeps_the_last_lines_in_order_and_reads_only_the_new_ones() {
        let mut r = LatRing::new();
        for i in 0..70u32 { r.push(format_args!("[LAT] linha {}", i)); }
        let mut b = [0u8; 8192];
        let n = r.read(&mut b, 0);
        let t = core::str::from_utf8(&b[..n]).unwrap();
        let lines: std::vec::Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), SLOTS, "so as 64 mais novas");
        assert_eq!(lines[0], "7\t[LAT] linha 6");
        assert_eq!(lines[63], "70\t[LAT] linha 69");
        let n = r.read(&mut b, 68);
        assert_eq!(core::str::from_utf8(&b[..n]).unwrap(), "69\t[LAT] linha 68\n70\t[LAT] linha 69\n");
        assert_eq!(r.read(&mut b, 70), 0);
        // buffer pequeno: so linhas inteiras
        let n = r.read(&mut b[..30], 60);
        assert_eq!(core::str::from_utf8(&b[..n]).unwrap(), "61\t[LAT] linha 60\n");
    }

    #[test]
    fn long_lines_are_cut_without_breaking_utf8_and_newlines_become_spaces() {
        let mut r = LatRing::new();
        let long: std::string::String = core::iter::repeat("ç").take(150).collect(); // 300 bytes
        r.push(format_args!("a\nb {}", long));
        let mut b = [0u8; 512];
        let n = r.read(&mut b, 0);
        let t = core::str::from_utf8(&b[..n]).expect("UTF-8 valido");
        assert!(t.starts_with("1\ta b ç"));
        assert!(t.len() <= LINE + 3);
    }
}
