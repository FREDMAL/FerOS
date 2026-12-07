//! WAV PCM em fluxo (8/16/24/32 bits inteiros, 1 ou 2 canais, qualquer taxa): lê do `Source` aos poucos, sem carregar o arquivo.
use crate::{Meta, Source};
use alloc::{vec, vec::Vec};

pub struct WavStream {
    data_off: u64,
    data_len: u64,
    /// posição em bytes dentro do bloco `data`
    pos: u64,
    pub rate: u32,
    pub channels: u8,
    bits: u16,
    align: u64,
    pub secs: f32,
}

fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> bool {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => return false, Ok(n) => got += n }
    }
    true
}

/// Abre um WAV PCM. `None` se não for RIFF/WAVE, não for PCM inteiro, ou for um formato que o player não entende.
pub fn open(s: &mut dyn Source) -> Option<(Meta, WavStream)> {
    let len = s.len();
    let mut h = [0u8; 12];
    if !rd(s, 0, &mut h) || &h[..4] != b"RIFF" || &h[8..12] != b"WAVE" { return None; }
    let mut off = 12u64;
    let mut fmt: Option<(u16, u16, u32, u16, u16)> = None;
    let mut guard = 0;
    while off + 8 <= len && guard < 64 {
        guard += 1;
        let mut c = [0u8; 8];
        if !rd(s, off, &mut c) { return None; }
        let sz = u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as u64;
        match &c[..4] {
            b"fmt " if sz >= 16 => {
                let mut f = [0u8; 16];
                if !rd(s, off + 8, &mut f) { return None; }
                let tag = u16::from_le_bytes([f[0], f[1]]);
                let ch = u16::from_le_bytes([f[2], f[3]]);
                let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                let align = u16::from_le_bytes([f[12], f[13]]);
                let bits = u16::from_le_bytes([f[14], f[15]]);
                // 1 = PCM; 0xFFFE (extensível) é aceito se for PCM de fato (o caso comum de 24 bits)
                if tag != 1 && tag != 0xFFFE { return None; }
                fmt = Some((tag, ch, rate, align, bits));
            }
            b"data" => {
                let (_, ch, rate, align, bits) = fmt?;
                if !(1..=2).contains(&ch) || !matches!(bits, 8 | 16 | 24 | 32) || rate < 4000 || rate > 192_000 { return None; }
                let need = ch as u64 * (bits as u64 / 8);
                if align as u64 != need { return None; }
                let start = off + 8;
                // WAV gravado em fluxo pode ter tamanho 0 ou 0xFFFFFFFF: vale até o fim do arquivo
                let avail = len.saturating_sub(start);
                let dl = if sz == 0 || sz > avail { avail } else { sz } / need * need;
                let secs = dl as f32 / (need * rate as u64) as f32;
                let m = Meta { secs, sample_rate: rate, channels: ch as u8, bitrate_kbps: rate * need as u32 * 8 / 1000, ..Meta::default() };
                return Some((m, WavStream { data_off: start, data_len: dl, pos: 0, rate, channels: ch as u8, bits, align: need, secs }));
            }
            _ => {}
        }
        off += 8 + sz + (sz & 1);
    }
    None
}

impl WavStream {
    pub fn seek(&mut self, secs: f32) {
        let f = (secs.max(0.0) as f64 * self.rate as f64) as u64;
        self.pos = (f * self.align).min(self.data_len);
    }
    pub fn ended(&self) -> bool { self.pos >= self.data_len }
    /// Acrescenta até `want` quadros estéreo (L,R em i16) a `out`; devolve quantos (0 = fim ou erro de leitura).
    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        let frames = want.min(4096).min(((self.data_len - self.pos) / self.align) as usize);
        if frames == 0 { return 0; }
        let mut buf = vec![0u8; frames * self.align as usize];
        if !rd(s, self.data_off + self.pos, &mut buf) { self.pos = self.data_len; return 0; }
        self.pos += buf.len() as u64;
        let step = (self.bits / 8) as usize;
        let sample = |b: &[u8]| -> i16 {
            match step {
                1 => ((b[0] as i16) - 128) << 8,
                2 => i16::from_le_bytes([b[0], b[1]]),
                3 => i16::from_le_bytes([b[1], b[2]]),
                _ => i16::from_le_bytes([b[2], b[3]]),
            }
        };
        for fr in buf.chunks_exact(self.align as usize) {
            let l = sample(&fr[..step]);
            let r = if self.channels == 2 { sample(&fr[step..2 * step]) } else { l };
            out.push(l);
            out.push(r);
        }
        frames
    }
}

/// Pico do ponto `i` de `n` (50 ms de áudio nesse ponto, escala de raiz quadrada como a do MP3).
pub fn peak_at(s: &mut dyn Source, st: &WavStream, i: usize, n: usize) -> u8 {
    let win = (st.rate as u64 / 20).max(1);
    let total = st.data_len / st.align;
    let mut tmp = st.clone_at(0);
    let start = total.saturating_sub(win) * i as u64 / n.max(1) as u64;
    tmp.pos = start * st.align;
    let mut pcm = Vec::new();
    tmp.read(s, &mut pcm, win as usize);
    let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
}
/// `n` picos (0..255).
pub fn peaks(s: &mut dyn Source, st: &WavStream, n: usize) -> Vec<u8> { (0..n).map(|i| peak_at(s, st, i, n)).collect() }

impl WavStream {
    fn clone_at(&self, pos: u64) -> WavStream {
        WavStream { data_off: self.data_off, data_len: self.data_len, pos, rate: self.rate, channels: self.channels, bits: self.bits, align: self.align, secs: self.secs }
    }
}
