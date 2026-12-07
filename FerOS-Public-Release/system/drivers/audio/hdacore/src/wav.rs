//! Leitor mínimo de WAV PCM (8/16 bits, 1/2 canais), sem alocar: aponta para os bytes originais.

#[derive(Clone, Copy, Debug)]
pub struct Wav<'a> {
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
    pub data: &'a [u8],
}

fn le16(b: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?])) }
fn le32(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?])) }

pub fn parse(b: &[u8]) -> Result<Wav<'_>, &'static str> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" { return Err("nao e um arquivo WAV (RIFF/WAVE)"); }
    let (mut o, mut fmt, mut data) = (12usize, None, None);
    while o + 8 <= b.len() {
        let id = &b[o..o + 4];
        let sz = le32(b, o + 4).ok_or("chunk truncado")? as usize;
        let body = o + 8;
        let end = body.saturating_add(sz).min(b.len());
        if id == b"fmt " { fmt = Some((body, end)); }
        if id == b"data" { data = Some(&b[body.min(b.len())..end]); break; }
        o = body.saturating_add(sz).saturating_add(sz & 1);
    }
    let (fo, fe) = fmt.ok_or("WAV sem chunk fmt")?;
    let data = data.ok_or("WAV sem chunk data")?;
    if fe - fo < 16 { return Err("chunk fmt curto"); }
    let tag = le16(b, fo).ok_or("fmt")?;
    let channels = le16(b, fo + 2).ok_or("fmt")?;
    let rate = le32(b, fo + 4).ok_or("fmt")?;
    let bits = le16(b, fo + 14).ok_or("fmt")?;
    if tag != 1 && tag != 0xFFFE { return Err("WAV nao e PCM"); }
    if !(1..=2).contains(&channels) { return Err("so 1 ou 2 canais"); }
    if bits != 8 && bits != 16 { return Err("so 8 ou 16 bits"); }
    if !(4000..=192_000).contains(&rate) { return Err("taxa de amostragem fora de 4..192 kHz"); }
    Ok(Wav { rate, channels: channels as u8, bits: bits as u8, data })
}

impl<'a> Wav<'a> {
    pub fn frame_bytes(&self) -> usize { self.channels as usize * (self.bits as usize / 8) }
    pub fn frames(&self) -> usize { self.data.len() / self.frame_bytes() }
    pub fn seconds(&self) -> f32 { self.frames() as f32 / self.rate as f32 }
    /// Amostra (esquerda, direita) de 16 bits do quadro `i` (mono duplica; 8 bits expande). Fora do fim: silêncio.
    pub fn frame(&self, i: usize) -> (i32, i32) {
        if i >= self.frames() { return (0, 0); }
        let fb = self.frame_bytes();
        let o = i * fb;
        let s = |k: usize| -> i32 {
            if self.bits == 16 { i16::from_le_bytes([self.data[o + 2 * k], self.data[o + 2 * k + 1]]) as i32 } else { (self.data[o + k] as i32 - 128) << 8 }
        };
        let l = s(0);
        (l, if self.channels == 2 { s(1) } else { l })
    }
}
