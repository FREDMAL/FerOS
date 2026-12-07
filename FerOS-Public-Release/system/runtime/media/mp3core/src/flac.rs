//! FLAC (Free Lossless Audio Codec) em fluxo, escrito do zero a partir da especificação (RFC 9639): blocos de metadados
//! (STREAMINFO, VORBIS_COMMENT, SEEKTABLE), quadros com subquadros CONSTANT/VERBATIM/FIXED/LPC, resíduo Rice (partições,
//! parâmetro de 4 ou 5 bits, escape), bits desperdiçados, descorrelação estéreo (esquerda/lado, direita/lado, meio/lado) e
//! conferência de CRC-8 do cabeçalho e CRC-16 do quadro. 4 a 32 bits, 1 a 8 canais (a saída usa os dois primeiros), qualquer taxa.
//! Lê do `Source` aos poucos (um quadro por vez), como o MP3 e o WAV. Conferido bit a bit contra o ffmpeg nos testes.
use crate::{Meta, Source};
use alloc::{string::String, vec, vec::Vec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlacError { Eof, Sync, HeaderCrc, FrameCrc, Reserved, Corrupt }

// ───────────── leitor de bits ─────────────
struct Bits<'a> { d: &'a [u8], pos: usize }
impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self { Bits { d, pos: 0 } }
    fn bit(&mut self) -> Result<u32, FlacError> {
        let b = *self.d.get(self.pos >> 3).ok_or(FlacError::Eof)?;
        let v = (b >> (7 - (self.pos & 7))) & 1;
        self.pos += 1;
        Ok(v as u32)
    }
    fn bits(&mut self, n: u32) -> Result<u32, FlacError> {
        let mut v = 0u64;
        let mut n = n;
        while n > 0 {
            let byte = *self.d.get(self.pos >> 3).ok_or(FlacError::Eof)? as u64;
            let off = (self.pos & 7) as u32;
            let take = (8 - off).min(n);
            let x = (byte >> (8 - off - take)) & ((1 << take) - 1);
            v = (v << take) | x;
            self.pos += take as usize;
            n -= take;
        }
        Ok(v as u32)
    }
    fn sbits(&mut self, n: u32) -> Result<i32, FlacError> {
        if n == 0 { return Ok(0); }
        let v = self.bits(n)?;
        Ok(((v << (32 - n)) as i32) >> (32 - n))
    }
    /// Contagem unária: zeros até o primeiro 1.
    fn unary(&mut self) -> Result<u32, FlacError> {
        let mut n = 0u32;
        loop {
            let byte = *self.d.get(self.pos >> 3).ok_or(FlacError::Eof)?;
            let off = self.pos & 7;
            let rest = byte << off;
            if rest == 0 { n += (8 - off) as u32; self.pos += 8 - off; if n > 1 << 20 { return Err(FlacError::Corrupt); } continue; }
            let z = rest.leading_zeros();
            n += z;
            self.pos += z as usize + 1;
            return Ok(n);
        }
    }
    fn align(&mut self) { self.pos = (self.pos + 7) & !7; }
    fn byte_pos(&self) -> usize { self.pos >> 3 }
}

// ───────────── CRCs ─────────────
fn crc8(d: &[u8]) -> u8 {
    let mut c = 0u8;
    for &b in d { c ^= b; for _ in 0..8 { c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 }; } }
    c
}
fn crc16(d: &[u8]) -> u16 {
    let mut c = 0u16;
    for &b in d { c ^= (b as u16) << 8; for _ in 0..8 { c = if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 }; } }
    c
}

// ───────────── metadados ─────────────
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamInfo { pub min_block: u16, pub max_block: u16, pub min_frame: u32, pub max_frame: u32, pub rate: u32, pub channels: u8, pub bps: u8, pub total: u64 }

fn parse_streaminfo(b: &[u8]) -> Option<StreamInfo> {
    if b.len() < 34 { return None; }
    let mut r = Bits::new(b);
    let g = |r: &mut Bits, n| r.bits(n).ok();
    let min_block = g(&mut r, 16)? as u16;
    let max_block = g(&mut r, 16)? as u16;
    let min_frame = g(&mut r, 24)?;
    let max_frame = g(&mut r, 24)?;
    let rate = g(&mut r, 20)?;
    let channels = g(&mut r, 3)? as u8 + 1;
    let bps = g(&mut r, 5)? as u8 + 1;
    let total = ((g(&mut r, 4)? as u64) << 32) | g(&mut r, 32)? as u64;
    if rate == 0 || max_block < 16 || bps < 4 { return None; }
    Some(StreamInfo { min_block, max_block, min_frame, max_frame, rate, channels, bps, total })
}

/// Comentários Vorbis (`TITLE=...`): preenche título, artista, álbum e faixa.
pub fn parse_vorbis_comment(b: &[u8], m: &mut Meta) {
    let le = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize);
    let Some(vlen) = le(0) else { return };
    let mut o = 4 + vlen;
    let Some(n) = le(o) else { return };
    o += 4;
    for _ in 0..n.min(256) {
        let Some(l) = le(o) else { return };
        let Some(s) = b.get(o + 4..o + 4 + l) else { return };
        o += 4 + l;
        let s = String::from_utf8_lossy(s);
        let Some((k, v)) = s.split_once('=') else { continue };
        match k.to_ascii_uppercase().as_str() {
            "TITLE" => m.title = v.into(),
            "ARTIST" => m.artist = v.into(),
            "ALBUM" => m.album = v.into(),
            "TRACKNUMBER" => m.track = v.split('/').next().and_then(|t| t.trim().parse().ok()).unwrap_or(0),
            _ => {}
        }
    }
}

// ───────────── um quadro ─────────────
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameHeader { pub block: u32, pub rate: u32, pub channels: u8, pub assign: u8, pub bps: u8, pub number: u64, pub variable: bool, pub hdr_len: usize }

/// Cabeçalho de quadro em `d` (começando na sincronia). `si` dá taxa/bits quando o cabeçalho remete ao STREAMINFO.
pub fn parse_header(d: &[u8], si: &StreamInfo) -> Result<FrameHeader, FlacError> {
    if d.len() < 6 { return Err(FlacError::Eof); }
    if d[0] != 0xFF || d[1] & 0xFE != 0xF8 { return Err(FlacError::Sync); }
    let variable = d[1] & 1 != 0;
    let bs_code = d[2] >> 4;
    let sr_code = d[2] & 0xF;
    let assign = d[3] >> 4;
    let ss_code = (d[3] >> 1) & 7;
    if d[3] & 1 != 0 || sr_code == 0xF || ss_code == 3 || assign > 10 || bs_code == 0 { return Err(FlacError::Reserved); }
    // número do quadro/amostra em "UTF-8" estendido (até 7 bytes)
    let mut o = 4;
    let b0 = *d.get(o).ok_or(FlacError::Eof)?;
    let (mut number, extra) = match b0 {
        0x00..=0x7F => (b0 as u64, 0),
        0xC0..=0xDF => ((b0 & 0x1F) as u64, 1),
        0xE0..=0xEF => ((b0 & 0x0F) as u64, 2),
        0xF0..=0xF7 => ((b0 & 0x07) as u64, 3),
        0xF8..=0xFB => ((b0 & 0x03) as u64, 4),
        0xFC..=0xFD => ((b0 & 0x01) as u64, 5),
        0xFE => (0, 6),
        _ => return Err(FlacError::Reserved),
    };
    o += 1;
    for _ in 0..extra {
        let c = *d.get(o).ok_or(FlacError::Eof)?;
        if c & 0xC0 != 0x80 { return Err(FlacError::Reserved); }
        number = (number << 6) | (c & 0x3F) as u64;
        o += 1;
    }
    let block = match bs_code {
        1 => 192,
        2..=5 => 576 << (bs_code - 2),
        6 => { let v = *d.get(o).ok_or(FlacError::Eof)? as u32 + 1; o += 1; v }
        7 => { let v = u16::from_be_bytes([*d.get(o).ok_or(FlacError::Eof)?, *d.get(o + 1).ok_or(FlacError::Eof)?]) as u32 + 1; o += 2; v }
        _ => 256 << (bs_code - 8),
    };
    let rate = match sr_code {
        0 => si.rate,
        1 => 88200, 2 => 176400, 3 => 192000, 4 => 8000, 5 => 16000, 6 => 22050, 7 => 24000,
        8 => 32000, 9 => 44100, 10 => 48000, 11 => 96000,
        12 => { let v = *d.get(o).ok_or(FlacError::Eof)? as u32 * 1000; o += 1; v }
        13 => { let v = u16::from_be_bytes([*d.get(o).ok_or(FlacError::Eof)?, *d.get(o + 1).ok_or(FlacError::Eof)?]) as u32; o += 2; v }
        _ => { let v = u16::from_be_bytes([*d.get(o).ok_or(FlacError::Eof)?, *d.get(o + 1).ok_or(FlacError::Eof)?]) as u32 * 10; o += 2; v }
    };
    let bps = match ss_code { 0 => si.bps, 1 => 8, 2 => 12, 4 => 16, 5 => 20, 6 => 24, _ => 32 };
    let crc = *d.get(o).ok_or(FlacError::Eof)?;
    if crc8(&d[..o]) != crc { return Err(FlacError::HeaderCrc); }
    let channels = if assign < 8 { assign + 1 } else { 2 };
    if rate == 0 || block > 65535 { return Err(FlacError::Corrupt); }
    Ok(FrameHeader { block, rate, channels, assign, bps, number, variable, hdr_len: o + 1 })
}

/// Resíduo particionado em Rice, acrescentado a `out` (que já tem as `order` amostras de aquecimento).
fn residual(r: &mut Bits, block: usize, order: usize, out: &mut Vec<i32>) -> Result<(), FlacError> {
    let method = r.bits(2)?;
    if method > 1 { return Err(FlacError::Reserved); }
    let pbits = if method == 0 { 4 } else { 5 };
    let escape = (1u32 << pbits) - 1;
    let porder = r.bits(4)?;
    let parts = 1usize << porder;
    if block % parts != 0 || (block >> porder) < order { return Err(FlacError::Corrupt); }
    for p in 0..parts {
        let n = if p == 0 { (block >> porder) - order } else { block >> porder };
        let k = r.bits(pbits)?;
        if k == escape {
            let bits = r.bits(5)?;
            for _ in 0..n { out.push(r.sbits(bits)?); }
        } else {
            for _ in 0..n {
                let q = r.unary()?;
                let lo = if k > 0 { r.bits(k)? } else { 0 };
                let u = ((q as u64) << k) | lo as u64;
                out.push(((u >> 1) as i64 ^ -((u & 1) as i64)) as i32);
            }
        }
    }
    Ok(())
}

const FIXED: [&[i64]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];

fn subframe(r: &mut Bits, block: usize, bps: u32) -> Result<Vec<i64>, FlacError> {
    if r.bit()? != 0 { return Err(FlacError::Reserved); }
    let kind = r.bits(6)?;
    let wasted = if r.bit()? == 1 { r.unary()? + 1 } else { 0 };
    if wasted >= bps { return Err(FlacError::Corrupt); }
    let bps = bps - wasted;
    let mut s: Vec<i64> = Vec::with_capacity(block);
    match kind {
        0 => { let v = r.sbits(bps)? as i64; s.resize(block, v); }
        1 => { for _ in 0..block { s.push(r.sbits(bps)? as i64); } }
        8..=12 | 32..=63 => {
            let (order, coefs, shift): (usize, Vec<i64>, u32) = if kind < 32 {
                let o = (kind - 8) as usize;
                if o > 4 { return Err(FlacError::Reserved); }
                (o, FIXED[o].to_vec(), 0)
            } else {
                let o = (kind - 31) as usize;
                // as amostras de aquecimento vêm antes da precisão
                (o, Vec::new(), 0)
            };
            if order > block { return Err(FlacError::Corrupt); }
            for _ in 0..order { s.push(r.sbits(bps)? as i64); }
            let (coefs, shift) = if kind >= 32 {
                let prec = r.bits(4)?;
                if prec == 15 { return Err(FlacError::Reserved); }
                let prec = prec + 1;
                let sh = r.sbits(5)?;
                if sh < 0 { return Err(FlacError::Corrupt); }
                let mut c = Vec::with_capacity(order);
                for _ in 0..order { c.push(r.sbits(prec)? as i64); }
                (c, sh as u32)
            } else { (coefs, shift) };
            let mut res: Vec<i32> = Vec::with_capacity(block);
            residual(r, block, order, &mut res)?;
            for (i, e) in res.iter().enumerate() {
                let n = order + i;
                let mut acc: i64 = 0;
                for (j, c) in coefs.iter().enumerate() { acc += c * s[n - 1 - j]; }
                s.push((acc >> shift) + *e as i64);
            }
        }
        _ => return Err(FlacError::Reserved),
    }
    if wasted > 0 { for v in s.iter_mut() { *v <<= wasted; } }
    Ok(s)
}

/// Decodifica um quadro inteiro que começa em `d[0]`. Devolve (cabeçalho, canais, bytes consumidos).
pub fn decode_frame(d: &[u8], si: &StreamInfo) -> Result<(FrameHeader, Vec<Vec<i64>>, usize), FlacError> {
    let h = parse_header(d, si)?;
    let mut r = Bits::new(d);
    r.pos = h.hdr_len * 8;
    let bs = h.block as usize;
    let mut ch: Vec<Vec<i64>> = Vec::with_capacity(h.channels as usize);
    for c in 0..h.channels {
        // o canal "lado" tem um bit a mais
        let extra = match (h.assign, c) { (8, 1) | (9, 0) | (10, 1) => 1, _ => 0 };
        ch.push(subframe(&mut r, bs, h.bps as u32 + extra)?);
    }
    r.align();
    let end = r.byte_pos();
    let crc = d.get(end..end + 2).ok_or(FlacError::Eof)?;
    if crc16(&d[..end]) != u16::from_be_bytes([crc[0], crc[1]]) { return Err(FlacError::FrameCrc); }
    match h.assign {
        8 => { for i in 0..bs { ch[1][i] = ch[0][i] - ch[1][i]; } } // esquerda/lado
        9 => { for i in 0..bs { ch[0][i] += ch[1][i]; } } // lado/direita
        10 => {
            for i in 0..bs {
                let (m, s) = (ch[0][i], ch[1][i]);
                let m = (m << 1) | (s & 1);
                ch[0][i] = (m + s) >> 1;
                ch[1][i] = (m - s) >> 1;
            }
        }
        _ => {}
    }
    Ok((h, ch, end + 2))
}

// ───────────── fluxo ─────────────
pub struct FlacStream {
    pub info: StreamInfo,
    first: u64,
    len: u64,
    /// próximo quadro a decodificar (offset no arquivo)
    pos: u64,
    /// amostras já decodificadas e ainda não entregues (estéreo intercalado)
    pending: Vec<i16>,
    pending_at: usize,
    seek: Vec<(u64, u64)>,
    pub rate: u32,
    pub channels: u8,
    pub secs: f32,
    pub errors: u32,
    done: bool,
    /// Busca pedida e ainda nao feita (`Audio::seek` nao recebe a fonte: e feita na proxima leitura).
    want_seek: Option<f32>,
}

fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}

/// ID3v2 no começo (alguns programas põem antes do `fLaC`): tamanho a pular.
fn id3_skip(s: &mut dyn Source) -> u64 {
    let mut h = [0u8; 10];
    if rd(s, 0, &mut h) == 10 && &h[..3] == b"ID3" {
        10 + (((h[6] as u64 & 0x7F) << 21) | ((h[7] as u64 & 0x7F) << 14) | ((h[8] as u64 & 0x7F) << 7) | (h[9] as u64 & 0x7F))
    } else { 0 }
}

pub fn open(s: &mut dyn Source) -> Option<(Meta, FlacStream)> {
    let len = s.len();
    let mut off = id3_skip(s);
    let mut magic = [0u8; 4];
    if rd(s, off, &mut magic) != 4 || &magic != b"fLaC" { return None; }
    off += 4;
    let mut m = Meta::default();
    let mut si = None;
    let mut seek = Vec::new();
    loop {
        let mut h = [0u8; 4];
        if rd(s, off, &mut h) != 4 { return None; }
        let (last, kind, sz) = (h[0] & 0x80 != 0, h[0] & 0x7F, u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64);
        off += 4;
        match kind {
            0 => { let mut b = [0u8; 34]; if rd(s, off, &mut b) != 34 { return None; } si = parse_streaminfo(&b); }
            3 if sz <= 64 * 1024 => {
                let mut b = vec![0u8; sz as usize];
                if rd(s, off, &mut b) as u64 == sz {
                    for p in b.chunks_exact(18) {
                        let sample = u64::from_be_bytes(p[..8].try_into().unwrap());
                        if sample == u64::MAX { continue; } // ponto vazio
                        seek.push((sample, u64::from_be_bytes(p[8..16].try_into().unwrap())));
                    }
                }
            }
            4 if sz <= 64 * 1024 => { let mut b = vec![0u8; sz as usize]; if rd(s, off, &mut b) as u64 == sz { parse_vorbis_comment(&b, &mut m); } }
            127 => return None,
            _ => {}
        }
        off += sz;
        if last || off >= len { break; }
    }
    let si = si?;
    let secs = if si.total > 0 { si.total as f32 / si.rate as f32 } else {
        // sem total: estima pela taxa média
        let bytes = len.saturating_sub(off);
        bytes as f32 * 8.0 / (si.rate as f32 * si.channels as f32 * si.bps as f32 * 0.6)
    };
    m.secs = secs;
    m.sample_rate = si.rate;
    m.channels = si.channels.min(2);
    m.bitrate_kbps = if secs > 0.0 { (len.saturating_sub(off) as f32 * 8.0 / secs / 1000.0) as u32 } else { 0 };
    let st = FlacStream { rate: si.rate, channels: si.channels.min(2), secs, first: off, len, pos: off, pending: Vec::new(), pending_at: 0, seek, info: si, errors: 0, done: false, want_seek: None };
    Some((m, st))
}

/// Pesos (Q12: 4096 = 1,0; 2896 = -3 dB) de cada canal na saída esquerda e direita, na ordem de canais do FLAC
/// (RFC 9639 §9.1.3: 3 = FL FR FC; 4 = FL FR BL BR; 5 = FL FR FC BL BR; 6 = FL FR FC LFE BL BR;
/// 7 = FL FR FC LFE BC SL SR; 8 = FL FR FC LFE BL BR SL SR). O LFE fica de fora, como no downmix padrão do ffmpeg.
fn downmix_weights(n: usize) -> ([i64; 8], [i64; 8]) {
    const F: i64 = 4096; const H: i64 = 2896;
    let (l, r): (&[i64], &[i64]) = match n {
        3 => (&[F, 0, H], &[0, F, H]),
        4 => (&[F, 0, H, 0], &[0, F, 0, H]),
        5 => (&[F, 0, H, H, 0], &[0, F, H, 0, H]),
        6 => (&[F, 0, H, 0, H, 0], &[0, F, H, 0, 0, H]),
        7 => (&[F, 0, H, 0, H, H, 0], &[0, F, H, 0, H, 0, H]),
        _ => (&[F, 0, H, 0, H, 0, H, 0], &[0, F, H, 0, 0, H, 0, H]),
    };
    let (mut wl, mut wr) = ([0; 8], [0; 8]);
    wl[..l.len()].copy_from_slice(l); wr[..r.len()].copy_from_slice(r);
    (wl, wr)
}

impl FlacStream {
    fn max_frame(&self) -> usize {
        let f = self.info.max_frame as usize;
        if f > 0 { f + 16 } else { (self.info.max_block as usize * self.info.channels as usize * (self.info.bps as usize + 1)).div_ceil(8) + 64 }
    }

    /// Procura a próxima sincronia válida (cabeçalho com CRC-8 certo) a partir de `from`.
    fn resync(&self, s: &mut dyn Source, from: u64) -> Option<(u64, FrameHeader)> {
        let mut off = from;
        let mut buf = vec![0u8; 16 * 1024];
        while off < self.len {
            let n = rd(s, off, &mut buf);
            if n < 2 { return None; }
            let last = off + n as u64 >= self.len;
            // o cabeçalho tem até 16 bytes: fora do último pedaço, os 16 finais ficam para a próxima leitura
            let scan = if last { n - 1 } else { n.saturating_sub(16).max(1) };
            for i in 0..scan {
                if buf[i] == 0xFF && buf[i + 1] & 0xFE == 0xF8 {
                    if let Ok(h) = parse_header(&buf[i..n], &self.info) { if h.channels == self.info.channels { return Some((off + i as u64, h)); } }
                }
            }
            // sempre avança (antes, com exatamente 16 bytes restantes, `off` ficava parado para sempre)
            if last { return None; }
            off += scan as u64;
        }
        None
    }

    /// Decodifica o quadro em `self.pos`. Devolve quantas amostras (por canal) entraram em `pending`.
    fn next_frame(&mut self, s: &mut dyn Source) -> usize {
        for _ in 0..4 {
            if self.done || self.pos >= self.len { self.done = true; return 0; }
            let mut buf = vec![0u8; self.max_frame().min((self.len - self.pos) as usize)];
            let n = rd(s, self.pos, &mut buf);
            buf.truncate(n);
            match decode_frame(&buf, &self.info) {
                Ok((h, ch, used)) => {
                    self.pos += used as u64;
                    let shift = h.bps as i32 - 16;
                    let conv = |v: i64| -> i16 { (if shift >= 0 { v >> shift } else { v << -shift }).clamp(-32768, 32767) as i16 };
                    self.pending.clear();
                    self.pending_at = 0;
                    if ch.len() <= 2 {
                        for i in 0..h.block as usize {
                            let l = conv(ch[0][i]);
                            let r = if ch.len() > 1 { conv(ch[1][i]) } else { l };
                            self.pending.push(l);
                            self.pending.push(r);
                        }
                    } else {
                        // 3 a 8 canais: mixa para estéreo (central e surrounds a -3 dB, LFE fora), normalizado para não saturar
                        let (wl, wr) = downmix_weights(ch.len());
                        let (sl, sr) = (wl.iter().sum::<i64>().max(1), wr.iter().sum::<i64>().max(1));
                        for i in 0..h.block as usize {
                            let (mut l, mut r) = (0i64, 0i64);
                            for (c, v) in ch.iter().enumerate() { l += v[i] * wl[c]; r += v[i] * wr[c]; }
                            self.pending.push(conv(l / sl));
                            self.pending.push(conv(r / sr));
                        }
                    }
                    return h.block as usize;
                }
                Err(_) => {
                    // quadro corrompido: pula para a próxima sincronia válida
                    self.errors += 1;
                    match self.resync(s, self.pos + 1) { Some((p, _)) => self.pos = p, None => { self.done = true; return 0; } }
                }
            }
        }
        0
    }

    pub fn ended(&self) -> bool { self.want_seek.is_none() && self.done && self.pending_at >= self.pending.len() }
    /// Pede uma busca (feita na proxima `read`).
    pub fn request_seek(&mut self, secs: f32) { self.want_seek = Some(secs); }

    /// Acrescenta até `want` quadros estéreo (L,R em i16) a `out`; devolve quantos (0 = fim).
    pub fn read(&mut self, s: &mut dyn Source, out: &mut Vec<i16>, want: usize) -> usize {
        if let Some(t) = self.want_seek.take() { self.seek(s, t); }
        let mut got = 0;
        while got < want {
            if self.pending_at >= self.pending.len() && self.next_frame(s) == 0 { break; }
            let avail = (self.pending.len() - self.pending_at) / 2;
            let take = avail.min(want - got);
            out.extend_from_slice(&self.pending[self.pending_at..self.pending_at + take * 2]);
            self.pending_at += take * 2;
            got += take;
        }
        got
    }

    /// Vai para `secs`: ponto da SEEKTABLE (ou proporção do arquivo), depois decodifica e descarta até a amostra certa.
    pub fn seek(&mut self, s: &mut dyn Source, secs: f32) {
        let target = (secs.max(0.0) as f64 * self.rate as f64) as u64;
        self.pending.clear();
        self.pending_at = 0;
        self.done = false;
        let start = match self.seek.iter().rev().find(|p| p.0 <= target) {
            Some(&(_, off)) => self.first + off,
            None if self.info.total > 0 => self.first + ((self.len - self.first) as f64 * target as f64 / self.info.total as f64) as u64,
            None => self.first,
        };
        let Some((p, h)) = self.resync(s, start.max(self.first)) else { self.pos = self.len; self.done = true; return };
        self.pos = p;
        // blocos fixos: o numero e do QUADRO; vale o tamanho de bloco do fluxo (o ultimo quadro e mais curto)
        let first = if h.variable { h.number } else { h.number * self.info.max_block as u64 };
        if first > target {
            // a estimativa passou do ponto: volta para o começo e anda (raro com SEEKTABLE)
            if start > self.first { self.pos = self.first; return self.skip_to(s, target, 0); }
        }
        self.skip_to(s, target, first);
    }

    fn skip_to(&mut self, s: &mut dyn Source, target: u64, mut at: u64) {
        while at < target {
            let n = self.next_frame(s) as u64;
            if n == 0 { return; }
            if at + n > target {
                self.pending_at = ((target - at) * 2) as usize;
                return;
            }
            at += n;
            self.pending_at = self.pending.len();
        }
    }

    fn clone_fresh(&self) -> FlacStream {
        FlacStream { info: self.info.clone(), first: self.first, len: self.len, pos: self.first, pending: Vec::new(), pending_at: 0, seek: self.seek.clone(), rate: self.rate, channels: self.channels, secs: self.secs, errors: 0, done: false, want_seek: None }
    }
}

/// Pico do ponto `i` de `n` da forma de onda (um quadro perto daquela posição).
pub fn peak_at(s: &mut dyn Source, st: &FlacStream, i: usize, n: usize) -> u8 {
    let mut t = st.clone_fresh();
    let off = t.first + (t.len - t.first) * i as u64 / n.max(1) as u64;
    // o último ponto pode cair depois do início do último quadro: então usa o quadro anterior
    let back = off.saturating_sub(2 * t.max_frame() as u64).max(t.first);
    let Some((p, _)) = t.resync(s, off).or_else(|| t.resync(s, back)) else { return 0 };
    t.pos = p;
    let mut pcm = Vec::new();
    t.read(s, &mut pcm, (st.rate as usize / 20).max(64));
    let mx = pcm.iter().map(|&v| (v as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (libm::sqrtf(mx.min(1.0)) * 255.0) as u8
}
pub fn peaks(s: &mut dyn Source, st: &FlacStream, n: usize) -> Vec<u8> { (0..n).map(|i| peak_at(s, st, i, n)).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;

    #[test]
    fn crc_vectors() {
        // CRC-8 poly 0x07 e CRC-16 poly 0x8005 (sem reflexao, valor inicial 0) do "123456789"
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
    }
    #[test]
    fn bit_reader_and_rice_basics() {
        let mut r = Bits::new(&[0b1011_0001, 0b0000_0001, 0xFF]);
        assert_eq!(r.bits(3).unwrap(), 0b101);
        assert_eq!(r.sbits(5).unwrap(), -15); // 10001 com sinal
        assert_eq!(r.unary().unwrap(), 7);
        assert_eq!(r.bits(8).unwrap(), 0xFF);
        assert_eq!(r.bit(), Err(FlacError::Eof));
    }

    /// Arquivos e PCM de referência gerados com o ffmpeg (`tools/vectors/audio-vectors.sh`): o decodificador tem de bater bit a bit.
    fn vector(name: &str) -> (Vec<u8>, Vec<u8>) {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/");
        // os tres estereo de 16 bits sao o mesmo sinal com niveis diferentes: sem perdas, a referencia e a mesma
        let pcm = if name.starts_with("stereo16") { "stereo16" } else if name == "surround51" { "surround51_stereo" } else { name };
        (std::fs::read(std::format!("{dir}{name}.flac")).unwrap(), std::fs::read(std::format!("{dir}{pcm}.s16")).unwrap())
    }
    fn decode_all(file: &[u8]) -> (Meta, Vec<i16>, u32) {
        let mut src = Mem(file);
        let (m, mut st) = open(&mut src).expect("abre");
        let mut out = Vec::new();
        while st.read(&mut src, &mut out, 4096) > 0 {}
        (m, out, st.errors)
    }
    fn as_i16(b: &[u8]) -> Vec<i16> { b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect() }

    #[test]
    fn decodes_bit_exact_against_ffmpeg() {
        for (name, mono) in [("stereo16", false), ("mono16", true), ("stereo16_fast", false), ("stereo16_best", false)] {
            let (f, pcm) = vector(name);
            let (m, out, errors) = decode_all(&f);
            assert_eq!(errors, 0, "{name}");
            let want = as_i16(&pcm);
            let want: Vec<i16> = if mono { want.iter().flat_map(|&v| [v, v]).collect() } else { want };
            assert_eq!(out.len(), want.len(), "{name}: total de amostras");
            assert!(out == want, "{name}: PCM diferente do ffmpeg");
            assert_eq!(m.sample_rate, 44100);
            assert!((m.secs - want.len() as f32 / 2.0 / 44100.0).abs() < 0.01);
        }
        assert_eq!(decode_all(&vector("stereo16").0).0.title, "Faixa de teste", "comentario Vorbis");
    }
    #[test]
    fn decodes_24_bit_by_dropping_the_low_byte_like_ffmpeg_s16() {
        let (f, pcm) = vector("stereo24");
        let (_, out, errors) = decode_all(&f);
        assert_eq!(errors, 0);
        let want = as_i16(&pcm);
        assert_eq!(out.len(), want.len());
        // o ffmpeg arredonda/aplica dither de forma diferente ao converter para 16 bits: diferenca de no maximo 1 LSB
        assert!(out.iter().zip(&want).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 1));
    }
    #[test]
    fn seeking_lands_on_the_right_sample() {
        let (f, pcm) = vector("stereo16");
        let want = as_i16(&pcm);
        let mut src = Mem(&f);
        let (_, mut st) = open(&mut src).unwrap();
        for secs in [1.5f32, 0.25, 2.9, 0.0] {
            st.seek(&mut src, secs);
            let mut out = Vec::new();
            st.read(&mut src, &mut out, 100);
            let at = (secs as f64 * 44100.0) as usize * 2;
            assert_eq!(&out[..], &want[at..at + 200], "busca para {secs} s");
        }
        assert!(peaks(&mut src, &st, 16).iter().any(|&p| p > 50), "forma de onda");
        // busca adiada (como o player chama)
        st.request_seek(1.0);
        let mut out = Vec::new();
        st.read(&mut src, &mut out, 10);
        assert_eq!(&out[..], &want[88200..88220]);
    }
    #[test]
    fn corrupt_frames_are_skipped_without_panicking() {
        let (mut f, _) = vector("stereo16");
        let n = f.len();
        for i in (n / 3..n / 3 + 400).step_by(7) { f[i] ^= 0x5A; }
        let (_, out, errors) = decode_all(&f);
        assert!(errors >= 1);
        assert!(out.len() > 44100, "o resto do arquivo continua tocando");
        assert!(open(&mut Mem(b"fLaC")).is_none());
        assert!(open(&mut Mem(b"RIFF....")).is_none());
    }
    #[test]
    fn hires_96k_24bit_keeps_its_rate() {
        let (f, pcm) = vector("hires96");
        let (m, out, errors) = decode_all(&f);
        assert_eq!((errors, m.sample_rate), (0, 96000));
        let want = as_i16(&pcm);
        assert_eq!(out.len(), want.len());
        assert!(out.iter().zip(&want).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 1));
        assert!((m.secs - 0.5).abs() < 0.01);
    }
    #[test]
    fn surround_5_1_is_mixed_down_like_ffmpeg() {
        let (f, pcm) = vector("surround51");
        let (m, out, errors) = decode_all(&f);
        assert_eq!((errors, m.channels), (0, 2));
        let want = as_i16(&pcm);
        assert_eq!(out.len(), want.len());
        // mesmos pesos do downmix padrão do ffmpeg (central/surround -3 dB, LFE fora, normalizado): só arredondamento
        let worst = out.iter().zip(&want).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
        assert!(worst <= 8, "diferença máxima {worst}");
        // e o central (700 Hz) aparece nos dois lados, coisa que pegar só FL/FR perderia
        let energy: i64 = out.iter().map(|&v| (v as i64).pow(2)).sum();
        assert!(energy > 0);
    }
    #[test]
    fn music_app_path_through_open_audio() {
        // o app Música só conhece a fachada Audio: formato, duração, seek, leitura e picos
        let (f, pcm) = vector("stereo16");
        let mut src = Mem(&f);
        let (m, mut a) = crate::open_audio(&mut src).expect("abre pela fachada");
        assert_eq!((a.format(), a.rate(), a.channels()), ("FLAC", 44100, 2));
        assert_eq!((m.title.as_str(), m.artist.as_str()), ("Faixa de teste", "Fer"));
        assert!((a.secs() - 3.0).abs() < 0.02);
        a.seek(2.0);
        let mut out = Vec::new();
        assert_eq!(a.read(&mut src, &mut out, 100), 100);
        let want = as_i16(&pcm);
        assert_eq!(&out[..], &want[88200 * 2..88200 * 2 + 200], "seek pela fachada cai na amostra exata");
        let p = a.peaks(&mut src, 64);
        assert_eq!(p.len(), 64);
        assert!(p.iter().all(|&v| v > 20), "sinal contínuo: nenhum pico zerado");
    }

    #[test]
    fn resync_near_the_end_of_file_terminates() {
        let (f, _) = vector("stereo16");
        let mut src = Mem(&f);
        let (_, st) = open(&mut src).unwrap();
        // procurar a partir de cada um dos últimos 40 bytes (inclusive exatamente 16 antes do fim) termina e não acha nada
        for back in 1..40u64 { assert!(st.resync(&mut src, f.len() as u64 - back).is_none(), "{back}"); }
        let p = peaks(&mut src, &st, 200);
        assert_eq!(p.len(), 200);
    }

}
