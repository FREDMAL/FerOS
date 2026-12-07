//! Contêiner Ogg (RFC 3533): páginas (`OggS`, versão 0, CRC-32 próprio), tabela de segmentos e remontagem de pacotes que
//! atravessam páginas. É a base do Vorbis e do Opus (próximas etapas). Puro, sem alocar mais que o pacote atual.
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageHeader {
    pub flags: u8,
    pub granule: u64,
    pub serial: u32,
    pub seq: u32,
    /// Tamanho total da página (cabeçalho + tabela + dados).
    pub len: usize,
    pub header_len: usize,
}
pub const FLAG_CONTINUED: u8 = 1;
pub const FLAG_BOS: u8 = 2;
pub const FLAG_EOS: u8 = 4;

/// CRC-32 do Ogg: polinômio 0x04C11DB7, sem reflexão, valor inicial 0.
pub fn crc32(d: &[u8]) -> u32 {
    let mut c = 0u32;
    for &b in d {
        c ^= (b as u32) << 24;
        for _ in 0..8 { c = if c & 0x8000_0000 != 0 { (c << 1) ^ 0x04C1_1DB7 } else { c << 1 }; }
    }
    c
}

/// Confere e decodifica a página que começa em `d[0]` (com o CRC).
pub fn page(d: &[u8]) -> Option<PageHeader> {
    if d.len() < 27 || &d[..4] != b"OggS" || d[4] != 0 { return None; }
    let nseg = d[26] as usize;
    let header_len = 27 + nseg;
    let body: usize = d.get(27..header_len)?.iter().map(|&x| x as usize).sum();
    let len = header_len + body;
    let p = d.get(..len)?;
    let mut tmp = p.to_vec();
    tmp[22..26].fill(0);
    if crc32(&tmp) != u32::from_le_bytes([d[22], d[23], d[24], d[25]]) { return None; }
    Some(PageHeader {
        flags: d[5], granule: u64::from_le_bytes(d[6..14].try_into().ok()?), serial: u32::from_le_bytes(d[14..18].try_into().ok()?),
        seq: u32::from_le_bytes(d[18..22].try_into().ok()?), len, header_len,
    })
}

/// Junta pacotes a partir de páginas de UM fluxo lógico (o primeiro `serial` visto).
#[derive(Default)]
pub struct Packets { serial: Option<u32>, partial: Vec<u8>, /// Pacotes completos, com o granule da página em que terminaram.
    pub out: Vec<(Vec<u8>, u64)> }

impl Packets {
    /// Alimenta uma página inteira (já conferida por `page`).
    pub fn push(&mut self, d: &[u8], h: &PageHeader) {
        if *self.serial.get_or_insert(h.serial) != h.serial { return; }
        if h.flags & FLAG_CONTINUED == 0 { self.partial.clear(); }
        let segs = &d[27..h.header_len];
        let mut o = h.header_len;
        for (i, &l) in segs.iter().enumerate() {
            self.partial.extend_from_slice(&d[o..o + l as usize]);
            o += l as usize;
            // segmento < 255 fecha o pacote; o último pacote da página leva o granule dela
            if l < 255 {
                let last = !segs[i + 1..].iter().any(|&x| x < 255);
                self.out.push((core::mem::take(&mut self.partial), if last { h.granule } else { u64::MAX }));
            }
        }
    }
}

/// Todas as páginas de um arquivo inteiro em memória (testes e arquivos pequenos): `(offset, cabeçalho)`.
pub fn pages(d: &[u8]) -> Vec<(usize, PageHeader)> {
    let mut v = Vec::new();
    let mut o = 0;
    while o + 27 <= d.len() {
        match page(&d[o..]) {
            Some(h) => { v.push((o, h)); o += h.len; }
            None => o += 1,
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(n: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap() }

    #[test]
    fn crc_vector() {
        // CRC-32 sem reflexao, inicial 0 e sem XOR final (o do Ogg); as paginas reais do ffmpeg abaixo conferem o mesmo calculo
        assert_eq!(crc32(b"123456789"), 0x89A1_897F);
    }

    #[test]
    fn reads_vorbis_and_opus_files_from_ffmpeg() {
        for (n, magic) in [("tone.ogg", &b"\x01vorbis"[..]), ("tone.opus", &b"OpusHead"[..])] {
            let d = file(n);
            let ps = pages(&d);
            assert!(ps.len() > 3, "{n}: paginas");
            assert!(ps[0].1.flags & FLAG_BOS != 0 && ps.last().unwrap().1.flags & FLAG_EOS != 0, "{n}: inicio/fim do fluxo");
            assert_eq!(ps.iter().map(|p| p.1.len).sum::<usize>(), d.len(), "{n}: as paginas cobrem o arquivo inteiro");
            let mut pk = Packets::default();
            for (o, h) in &ps { pk.push(&d[*o..], h); }
            assert!(pk.out[0].0.starts_with(magic), "{n}: primeiro pacote = cabecalho de identificacao");
            assert!(pk.out.len() > 20, "{n}: pacotes de audio");
            // o ultimo granule e o total de amostras (48 kHz no Opus, 44,1 kHz no Vorbis) de ~3 s
            let g = ps.last().unwrap().1.granule;
            assert!(g > 120_000 && g < 160_000, "{n}: granule final {g}");
        }
        let mut bad = file("tone.ogg");
        bad[40] ^= 1;
        assert!(page(&bad).is_none(), "CRC errado recusa a pagina");
    }
}
