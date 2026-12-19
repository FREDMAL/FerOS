//! HPACK (RFC 7541): o decodificador completo (tabela estática e dinâmica, Huffman, atualização de tamanho) e um
//! codificador simples (índice da tabela estática quando o par existe inteiro; senão literal sem indexar e sem
//! Huffman, o que todo servidor aceita e não cria estado para dessincronizar).
use super::tables::{HUFFMAN, STATIC};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpackError { Truncated, BadIndex, BadHuffman, TooBig, BadSizeUpdate, Utf8 }

/// Árvore do código de Huffman: cada nó tem dois filhos (bit 0, bit 1); folha = `-(símbolo + 1)`.
fn tree() -> Vec<[i32; 2]> {
    let mut t: Vec<[i32; 2]> = vec![[0, 0]];
    for (sym, &(code, len)) in HUFFMAN.iter().enumerate() {
        let mut n = 0usize;
        for i in (0..len).rev() {
            let b = ((code >> i) & 1) as usize;
            if i == 0 { t[n][b] = -(sym as i32 + 1); break; }
            if t[n][b] <= 0 {
                t.push([0, 0]);
                let k = (t.len() - 1) as i32;
                t[n][b] = k;
            }
            n = t[n][b] as usize;
        }
    }
    t
}

pub struct Decoder { dynamic: Vec<(String, String)>, size: usize, max: usize, limit: usize, tree: Vec<[i32; 2]> }

/// Teto de um bloco decodificado (cabeçalhos de uma resposta), contra abuso.
const MAX_LIST: usize = 256 * 1024;

fn entry_size(k: &str, v: &str) -> usize { k.len() + v.len() + 32 }

fn int(b: &[u8], i: &mut usize, prefix: u8) -> Result<usize, HpackError> {
    let mask = ((1u16 << prefix) - 1) as u8;
    let first = *b.get(*i).ok_or(HpackError::Truncated)? & mask;
    *i += 1;
    if first < mask { return Ok(first as usize); }
    let (mut v, mut m) = (mask as usize, 0u32);
    loop {
        let c = *b.get(*i).ok_or(HpackError::Truncated)?;
        *i += 1;
        if m > 28 { return Err(HpackError::TooBig); }
        v += ((c & 0x7f) as usize) << m;
        m += 7;
        if c & 0x80 == 0 { return Ok(v); }
    }
}

/// Inteiro com prefixo de `prefix` bits, OR-ado em `flags` no primeiro byte.
pub fn put_int(out: &mut Vec<u8>, flags: u8, prefix: u8, mut v: usize) {
    let mask = ((1u16 << prefix) - 1) as usize;
    if v < mask { out.push(flags | v as u8); return; }
    out.push(flags | mask as u8);
    v -= mask;
    while v >= 128 { out.push((v as u8 & 0x7f) | 0x80); v >>= 7; }
    out.push(v as u8);
}

impl Default for Decoder { fn default() -> Self { Self::new(4096) } }

impl Decoder {
    /// `limit` = o `SETTINGS_HEADER_TABLE_SIZE` que nós anunciamos (o teto que o servidor pode pedir).
    pub fn new(limit: usize) -> Decoder { Decoder { dynamic: Vec::new(), size: 0, max: limit, limit, tree: tree() } }
    pub fn table_size(&self) -> usize { self.size }

    fn evict(&mut self) { while self.size > self.max { if let Some((k, v)) = self.dynamic.pop() { self.size -= entry_size(&k, &v); } else { break; } } }
    fn insert(&mut self, k: String, v: String) {
        let s = entry_size(&k, &v);
        if s > self.max { self.dynamic.clear(); self.size = 0; return; }
        self.size += s;
        self.dynamic.insert(0, (k, v));
        self.evict();
    }
    fn get(&self, idx: usize) -> Result<(String, String), HpackError> {
        if idx == 0 { return Err(HpackError::BadIndex); }
        if idx <= STATIC.len() { let (k, v) = STATIC[idx - 1]; return Ok((k.into(), v.into())); }
        self.dynamic.get(idx - STATIC.len() - 1).cloned().ok_or(HpackError::BadIndex)
    }
    fn string(&self, b: &[u8], i: &mut usize) -> Result<String, HpackError> {
        let huff = *b.get(*i).ok_or(HpackError::Truncated)? & 0x80 != 0;
        let n = int(b, i, 7)?;
        let s = b.get(*i..*i + n).ok_or(HpackError::Truncated)?;
        *i += n;
        let bytes = if huff { self.huffman(s)? } else { s.to_vec() };
        String::from_utf8(bytes).map_err(|_| HpackError::Utf8)
    }
    fn huffman(&self, s: &[u8]) -> Result<Vec<u8>, HpackError> {
        let mut out = Vec::with_capacity(s.len() * 8 / 5);
        let (mut n, mut depth, mut ones) = (0usize, 0u32, true);
        for &byte in s {
            for i in (0..8).rev() {
                let bit = ((byte >> i) & 1) as usize;
                ones &= bit == 1;
                let next = self.tree[n][bit];
                if next < 0 {
                    let sym = (-next - 1) as usize;
                    if sym == 256 { return Err(HpackError::BadHuffman); } // EOS dentro do texto
                    out.push(sym as u8);
                    n = 0; depth = 0; ones = true;
                } else if next == 0 { return Err(HpackError::BadHuffman); }
                else { n = next as usize; depth += 1; }
            }
        }
        // o enchimento do fim: no máximo 7 bits, todos 1 (o começo do EOS)
        if depth > 7 || !ones { return Err(HpackError::BadHuffman); }
        Ok(out)
    }

    /// Um bloco de cabeçalhos inteiro (HEADERS + CONTINUATIONs juntados).
    pub fn decode(&mut self, b: &[u8]) -> Result<Vec<(String, String)>, HpackError> {
        let (mut i, mut out, mut total, mut first) = (0usize, Vec::new(), 0usize, true);
        while i < b.len() {
            let c = b[i];
            if c & 0x80 != 0 {
                let idx = int(b, &mut i, 7)?;
                out.push(self.get(idx)?);
            } else if c & 0xC0 == 0x40 {
                let idx = int(b, &mut i, 6)?;
                let k = if idx == 0 { self.string(b, &mut i)? } else { self.get(idx)?.0 };
                let v = self.string(b, &mut i)?;
                self.insert(k.clone(), v.clone());
                out.push((k, v));
            } else if c & 0xE0 == 0x20 {
                // atualização do tamanho da tabela: só no começo do bloco e até o teto que anunciamos
                if !first { return Err(HpackError::BadSizeUpdate); }
                let n = int(b, &mut i, 5)?;
                if n > self.limit { return Err(HpackError::BadSizeUpdate); }
                self.max = n;
                self.evict();
                continue;
            } else {
                // literal sem indexar (0000) ou nunca indexar (0001): prefixo de 4 bits
                let idx = int(b, &mut i, 4)?;
                let k = if idx == 0 { self.string(b, &mut i)? } else { self.get(idx)?.0 };
                let v = self.string(b, &mut i)?;
                out.push((k, v));
            }
            first = false;
            total += out.last().map_or(0, |(k, v)| entry_size(k, v));
            if total > MAX_LIST { return Err(HpackError::TooBig); }
        }
        Ok(out)
    }
}

/// Codifica uma lista de cabeçalhos (nomes já em minúsculas).
pub fn encode(headers: &[(&str, &str)], out: &mut Vec<u8>) {
    for &(k, v) in headers {
        if let Some(i) = STATIC.iter().position(|e| e.0 == k && e.1 == v) { put_int(out, 0x80, 7, i + 1); continue; }
        match STATIC.iter().position(|e| e.0 == k) {
            Some(i) => put_int(out, 0x00, 4, i + 1),
            None => { out.push(0x00); put_int(out, 0x00, 7, k.len()); out.extend_from_slice(k.as_bytes()); }
        }
        put_int(out, 0x00, 7, v.len());
        out.extend_from_slice(v.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }

    #[test]
    fn decodifica_os_vetores_da_referencia_em_sequencia() {
        // gerados pelo `hpack` (Python) com Huffman, tabela dinâmica de 256 bytes (despejos) e um "nunca indexar"
        let txt = include_str!("vetores.txt");
        let mut d = Decoder::new(4096);
        let lines: Vec<&str> = txt.lines().collect();
        let mut n = 0;
        for par in lines.chunks(2) {
            if par.len() < 2 { continue; }
            let got = d.decode(&unhex(par[0])).unwrap_or_else(|e| panic!("bloco {n}: {e:?}"));
            let want: Vec<(String, String)> = par[1].split('\x1e').map(|kv| { let (k, v) = kv.split_once('\x1f').unwrap(); (k.into(), v.into()) }).collect();
            assert_eq!(got, want, "bloco {n}");
            assert!(d.table_size() <= 256);
            n += 1;
        }
        assert_eq!(n, 29);
    }

    #[test]
    fn rfc7541_c4_pedidos_com_huffman() {
        // RFC 7541, C.4.1..C.4.3
        let mut d = Decoder::new(4096);
        let a = d.decode(&unhex("828684418cf1e3c2e5f23a6ba0ab90f4ff")).unwrap();
        assert_eq!(a, [(":method", "GET"), (":scheme", "http"), (":path", "/"), (":authority", "www.example.com")].map(|(k, v)| (String::from(k), String::from(v))));
        let b = d.decode(&unhex("828684be5886a8eb10649cbf")).unwrap();
        assert_eq!(b.last().unwrap(), &(String::from("cache-control"), String::from("no-cache")));
        let c = d.decode(&unhex("828785bf408825a849e95ba97d7f8925a849e95bb8e8b4bf")).unwrap();
        assert_eq!(c.last().unwrap(), &(String::from("custom-key"), String::from("custom-value")));
        assert_eq!(d.table_size(), 164);
    }

    #[test]
    fn codificador_ida_e_volta_e_lixo_recusado() {
        let hs = [(":method", "GET"), (":scheme", "https"), (":path", "/watch?v=abc"), (":authority", "www.youtube.com"), ("user-agent", "Fer"), ("x-próprio", "ç")];
        let mut out = Vec::new();
        encode(&hs, &mut out);
        let got = Decoder::new(4096).decode(&out).unwrap();
        assert_eq!(got, hs.map(|(k, v)| (String::from(k), String::from(v))));
        assert!(Decoder::new(4096).decode(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err(), "inteiro sem fim");
        assert_eq!(Decoder::new(4096).decode(&[0x82, 0x40, 0x05, b'a']), Err(HpackError::Truncated));
        assert_eq!(Decoder::new(4096).decode(&[0xbf]), Err(HpackError::BadIndex), "índice 63 sem tabela dinâmica");
        assert_eq!(Decoder::new(4096).decode(&[0x82, 0x3f, 0xe1, 0x1f]), Err(HpackError::BadSizeUpdate), "atualização no meio do bloco");
        assert_eq!(Decoder::new(100).decode(&[0x3f, 0x80, 0x01]), Err(HpackError::BadSizeUpdate), "acima do teto anunciado");
    }
}
