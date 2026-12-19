//! C23 (navegador, etapa N1 — fundação da rede): o corpo de uma resposta HTTP/1.1 do jeito que chega pelo fio.
//!
//! * [`Dechunk`]: `Transfer-Encoding: chunked` (RFC 9112 §7.1), aos pedaços: tamanho em hexa, extensões ignoradas,
//!   dados, CRLF, até o pedaço de tamanho zero e os trailers.
//! * [`Inflate`]: `Content-Encoding: gzip` (RFC 1952) e `deflate` (zlib, RFC 1950, ou deflate cru, como alguns
//!   servidores mandam), aos pedaços, pelo `miniz_oxide`. A saída de cada pedaço é limitada por quem chama (o teto do
//!   modo do pedido), então uma "bomba de compressão" só enche até o teto e o pedido sai cortado.
//! * [`Body`]: os dois juntos, na ordem do fio (primeiro tira os pedaços, depois descomprime).
use alloc::vec::Vec;
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

/// Erro de formato no corpo (o pedido falha com `E_PROTOCOL`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadBody;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ck { Size, Ext, SizeLf, Data(u64), DataCr, DataLf, Trailer, TrailerLf, LineStart, Done }

/// Decodificador de `chunked` aos pedaços.
#[derive(Clone, Debug)]
pub struct Dechunk { st: Ck, size: u64, digits: u32, line: u32 }

impl Default for Dechunk { fn default() -> Self { Self::new() } }

impl Dechunk {
    pub fn new() -> Dechunk { Dechunk { st: Ck::Size, size: 0, digits: 0, line: 0 } }
    /// Chegou o pedaço de tamanho zero e os trailers: o corpo acabou.
    pub fn done(&self) -> bool { self.st == Ck::Done }
    /// Consome `inp` e põe os dados em `out`. Bytes depois do fim são ignorados.
    pub fn feed(&mut self, inp: &[u8], out: &mut Vec<u8>) -> Result<(), BadBody> {
        let mut i = 0;
        while i < inp.len() {
            let b = inp[i];
            match self.st {
                Ck::Done => return Ok(()),
                Ck::Size => match b {
                    b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F' => {
                        let d = (b as char).to_digit(16).unwrap_or(0) as u64;
                        self.digits += 1;
                        if self.digits > 15 { return Err(BadBody); }
                        self.size = self.size * 16 + d;
                        i += 1;
                    }
                    b';' | b' ' | b'\t' if self.digits > 0 => { self.st = Ck::Ext; i += 1; }
                    b'\r' if self.digits > 0 => { self.st = Ck::SizeLf; i += 1; }
                    _ => return Err(BadBody),
                },
                Ck::Ext => { self.line += 1; if self.line > 4096 { return Err(BadBody); } if b == b'\r' { self.st = Ck::SizeLf; } i += 1; }
                Ck::SizeLf => {
                    if b != b'\n' { return Err(BadBody); }
                    i += 1;
                    self.line = 0;
                    self.st = if self.size == 0 { Ck::LineStart } else { Ck::Data(self.size) };
                }
                Ck::Data(left) => {
                    let n = (left as usize).min(inp.len() - i);
                    out.extend_from_slice(&inp[i..i + n]);
                    i += n;
                    let left = left - n as u64;
                    self.st = if left == 0 { Ck::DataCr } else { Ck::Data(left) };
                }
                Ck::DataCr => { if b != b'\r' { return Err(BadBody); } self.st = Ck::DataLf; i += 1; }
                Ck::DataLf => { if b != b'\n' { return Err(BadBody); } self.st = Ck::Size; self.size = 0; self.digits = 0; i += 1; }
                // depois do pedaço zero: linhas de trailer até uma linha vazia
                Ck::LineStart => { if b == b'\r' { self.st = Ck::TrailerLf; } else { self.st = Ck::Trailer; self.line = 1; } i += 1; }
                Ck::Trailer => { self.line += 1; if self.line > 8192 { return Err(BadBody); } if b == b'\n' { self.st = Ck::LineStart; } i += 1; }
                Ck::TrailerLf => { if b != b'\n' { return Err(BadBody); } self.st = Ck::Done; i += 1; }
            }
        }
        Ok(())
    }
}

/// Codificação do conteúdo que o navegador sabe tirar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding { Identity, Gzip, Deflate }

impl Coding {
    /// Do valor de `Content-Encoding`. `None` = codificação desconhecida (`br`, `zstd`...): a resposta é recusada
    /// (o navegador só pede `gzip, deflate`, então isso é um servidor fora do combinado).
    pub fn from_header(v: &str) -> Option<Coding> {
        match v.trim().to_ascii_lowercase().as_str() {
            "" | "identity" => Some(Coding::Identity),
            "gzip" | "x-gzip" => Some(Coding::Gzip),
            "deflate" => Some(Coding::Deflate),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gz { Fixed, Extra(u16), ExtraLen, Name, Comment, Hcrc, Body, Trailer }

/// Descompressão aos pedaços.
pub struct Inflate {
    st: Option<alloc::boxed::Box<InflateState>>,
    coding: Coding,
    gz: Gz,
    hdr: Vec<u8>,
    flags: u8,
    ended: bool,
}

const OUT_STEP: usize = 32 * 1024;

impl Inflate {
    pub fn new(coding: Coding) -> Inflate { Inflate { st: None, coding, gz: Gz::Fixed, hdr: Vec::new(), flags: 0, ended: false } }
    /// O fluxo comprimido chegou ao fim.
    pub fn ended(&self) -> bool { self.ended || self.coding == Coding::Identity }
    /// Consome `inp`; põe em `out` no máximo `room` bytes a mais (o resto do teto de quem chama).
    pub fn feed(&mut self, mut inp: &[u8], out: &mut Vec<u8>, room: usize) -> Result<(), BadBody> {
        if self.coding == Coding::Identity { out.extend_from_slice(&inp[..inp.len().min(room)]); return Ok(()); }
        if self.coding == Coding::Gzip { inp = self.gzip_header(inp)?; }
        if inp.is_empty() || self.ended { return Ok(()); }
        if self.st.is_none() {
            // deflate: zlib (primeiro byte 0x?8 e cabeçalho múltiplo de 31) ou cru
            let fmt = match self.coding {
                Coding::Deflate if inp.len() >= 2 && inp[0] & 0x0F == 8 && (((inp[0] as u16) << 8) | inp[1] as u16) % 31 == 0 => DataFormat::Zlib,
                _ => DataFormat::Raw,
            };
            self.st = Some(InflateState::new_boxed(fmt));
        }
        let st = self.st.as_mut().unwrap();
        let start = out.len();
        while !inp.is_empty() || out.len() - start < room {
            let want = OUT_STEP.min(room - (out.len() - start));
            if want == 0 { break; }
            let at = out.len();
            out.resize(at + want, 0);
            let r = inflate(st, inp, &mut out[at..], MZFlush::None);
            out.truncate(at + r.bytes_written);
            inp = &inp[r.bytes_consumed..];
            match r.status {
                Ok(MZStatus::StreamEnd) => { self.ended = true; if self.coding == Coding::Gzip { self.gz = Gz::Trailer; } return Ok(()); }
                Ok(_) => {}
                Err(MZError::Buf) => {}
                Err(_) => return Err(BadBody),
            }
            if r.bytes_consumed == 0 && r.bytes_written == 0 { break; }
        }
        Ok(())
    }
    /// Tira o cabeçalho do gzip (que pode chegar picado); devolve o resto da entrada.
    fn gzip_header<'a>(&mut self, mut inp: &'a [u8]) -> Result<&'a [u8], BadBody> {
        loop {
            match self.gz {
                Gz::Body | Gz::Trailer => return Ok(inp),
                Gz::Fixed => {
                    let need = 10 - self.hdr.len();
                    let n = need.min(inp.len());
                    self.hdr.extend_from_slice(&inp[..n]);
                    inp = &inp[n..];
                    if self.hdr.len() < 10 { return Ok(inp); }
                    if self.hdr[0] != 0x1f || self.hdr[1] != 0x8b || self.hdr[2] != 8 { return Err(BadBody); }
                    self.flags = self.hdr[3];
                    self.hdr.clear();
                    self.gz = if self.flags & 4 != 0 { Gz::ExtraLen } else { self.after_extra() };
                }
                Gz::ExtraLen => {
                    let n = (2 - self.hdr.len()).min(inp.len());
                    self.hdr.extend_from_slice(&inp[..n]);
                    inp = &inp[n..];
                    if self.hdr.len() < 2 { return Ok(inp); }
                    let len = u16::from_le_bytes([self.hdr[0], self.hdr[1]]);
                    self.hdr.clear();
                    self.gz = Gz::Extra(len);
                }
                Gz::Extra(left) => {
                    let n = (left as usize).min(inp.len());
                    inp = &inp[n..];
                    let left = left - n as u16;
                    if left > 0 { self.gz = Gz::Extra(left); return Ok(inp); }
                    self.gz = self.after_extra();
                }
                Gz::Name | Gz::Comment => {
                    match inp.iter().position(|&b| b == 0) {
                        None => return Ok(&[]),
                        Some(p) => {
                            inp = &inp[p + 1..];
                            self.gz = if self.gz == Gz::Name && self.flags & 16 != 0 { Gz::Comment } else if self.flags & 2 != 0 { Gz::Hcrc } else { Gz::Body };
                        }
                    }
                }
                Gz::Hcrc => {
                    let n = (2 - self.hdr.len()).min(inp.len());
                    self.hdr.extend_from_slice(&inp[..n]);
                    inp = &inp[n..];
                    if self.hdr.len() < 2 { return Ok(inp); }
                    self.hdr.clear();
                    self.gz = Gz::Body;
                }
            }
        }
    }
    fn after_extra(&self) -> Gz {
        if self.flags & 8 != 0 { Gz::Name } else if self.flags & 16 != 0 { Gz::Comment } else if self.flags & 2 != 0 { Gz::Hcrc } else { Gz::Body }
    }
}

/// O corpo inteiro: pedaços (se `chunked`) e depois descompressão.
pub struct Body { chunk: Option<Dechunk>, inflate: Inflate, mid: Vec<u8> }

impl Body {
    pub fn new(chunked: bool, coding: Coding) -> Body { Body { chunk: chunked.then(Dechunk::new), inflate: Inflate::new(coding), mid: Vec::new() } }
    pub fn chunked(&self) -> bool { self.chunk.is_some() }
    /// O fio disse que acabou (pedaço zero do `chunked`). Sem `chunked`, quem sabe é o `Content-Length` ou o fechamento.
    pub fn wire_done(&self) -> bool { self.chunk.as_ref().is_some_and(|c| c.done()) }
    /// Bytes do fio → conteúdo, no máximo `room` bytes a mais em `out`.
    pub fn feed(&mut self, wire: &[u8], out: &mut Vec<u8>, room: usize) -> Result<(), BadBody> {
        match self.chunk.as_mut() {
            Some(c) => {
                self.mid.clear();
                c.feed(wire, &mut self.mid)?;
                let mid = core::mem::take(&mut self.mid);
                let r = self.inflate.feed(&mid, out, room);
                self.mid = mid;
                r
            }
            None => self.inflate.feed(wire, out, room),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn chunked(parts: &[&[u8]]) -> Vec<u8> {
        let mut v = Vec::new();
        for p in parts { v.extend_from_slice(alloc::format!("{:x};ext=1\r\n", p.len()).as_bytes()); v.extend_from_slice(p); v.extend_from_slice(b"\r\n"); }
        v.extend_from_slice(b"0\r\nX-Trailer: a\r\n\r\n");
        v
    }

    #[test]
    fn dechunk_aceita_qualquer_picote_e_para_no_fim() {
        let msg2 = chunked(&[b"Ola, ", b"mundo", &[b'x'; 300]]);
        for step in [1usize, 2, 3, 7, 64, 10_000] {
            let mut d = Dechunk::new();
            let mut out = Vec::new();
            for c in msg2.chunks(step) { d.feed(c, &mut out).unwrap(); }
            assert!(d.done(), "passo {step}");
            assert_eq!(&out[..10], b"Ola, mundo");
            assert_eq!(out.len(), 310);
        }
        let mut d = Dechunk::new();
        assert!(d.feed(b"zz\r\n", &mut Vec::new()).is_err(), "tamanho que não é hexa");
        let mut d = Dechunk::new();
        assert!(d.feed(b"3\r\nabcX", &mut Vec::new()).is_err(), "falta o CRLF depois dos dados");
    }

    fn gzip(data: &[u8], name: bool) -> Vec<u8> {
        let mut v = vec![0x1f, 0x8b, 8, if name { 8 | 4 } else { 0 }, 0, 0, 0, 0, 0, 3];
        if name { v.extend_from_slice(&[3, 0, b'a', b'b', b'c']); v.extend_from_slice(b"pagina.html\0"); }
        v.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(data, 6));
        v.extend_from_slice(&[0; 8]); // CRC + tamanho (não conferidos)
        v
    }

    #[test]
    fn gzip_e_deflate_aos_pedacos_dao_o_original() {
        let orig: Vec<u8> = (0..200_000u32).map(|i| b"<p>Fer navegador </p>\n"[(i % 22) as usize]).collect();
        for name in [false, true] {
            let z = gzip(&orig, name);
            assert!(z.len() < orig.len() / 20);
            for step in [1usize, 5, 333, 4096, 1 << 20] {
                let mut f = Inflate::new(Coding::Gzip);
                let mut out = Vec::new();
                for c in z.chunks(step) { f.feed(c, &mut out, usize::MAX).unwrap(); }
                assert!(f.ended(), "gzip passo {step}");
                assert_eq!(out, orig, "gzip passo {step} nome {name}");
            }
        }
        let zl = miniz_oxide::deflate::compress_to_vec_zlib(&orig, 6);
        let raw = miniz_oxide::deflate::compress_to_vec(&orig, 6);
        for z in [zl, raw] {
            let mut f = Inflate::new(Coding::Deflate);
            let mut out = Vec::new();
            for c in z.chunks(1000) { f.feed(c, &mut out, usize::MAX).unwrap(); }
            assert_eq!(out, orig);
        }
        let mut f = Inflate::new(Coding::Gzip);
        assert!(f.feed(b"nao e gzip nenhum", &mut Vec::new(), usize::MAX).is_err());
        assert_eq!(Coding::from_header("br"), None);
        assert_eq!(Coding::from_header(" GZIP "), Some(Coding::Gzip));
    }

    #[test]
    fn bomba_de_compressao_so_enche_ate_o_teto() {
        let zeros = vec![0u8; 50 << 20];
        let z = gzip(&zeros, false);
        assert!(z.len() < 100 * 1024);
        let mut f = Inflate::new(Coding::Gzip);
        let mut out = Vec::new();
        let teto = 1 << 20;
        for c in z.chunks(16 * 1024) { let room = teto - out.len(); f.feed(c, &mut out, room).unwrap(); if out.len() >= teto { break; } }
        assert_eq!(out.len(), teto);
    }

    #[test]
    fn chunked_com_gzip_juntos() {
        let orig = b"<html><body>resultado da busca</body></html>".repeat(500);
        let z = gzip(&orig, false);
        let parts: Vec<&[u8]> = z.chunks(777).collect();
        let wire = chunked(&parts);
        let mut b = Body::new(true, Coding::Gzip);
        let mut out = Vec::new();
        for c in wire.chunks(100) { b.feed(c, &mut out, usize::MAX).unwrap(); }
        assert!(b.wire_done());
        assert_eq!(out, orig);
    }
}
