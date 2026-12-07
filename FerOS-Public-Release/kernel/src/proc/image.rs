//! Formato de imagem de programa NXIMG1 (legado) / FERAPP1 (.fer) para processos de usuario Rust.
//!
//! Um empacotador no host (`tools/fer-pack/pack-image.py`) converte os segmentos `PT_LOAD` do ELF
//! do userland neste formato; o kernel NAO interpreta ELF. Tudo que vem da imagem e
//! tratado como hostil: o parser valida limites, alinhamento, sobreposicao, W^X e entrada.
//!
//! Layout (little-endian):
//!   0..8   magia `NXIMG1\0\0` ou `FERAPP1\0`
//!   8..16  entrada (endereco virtual)      16..20 paginas de heap     20..24 paginas de pilha
//!   24..28 numero de segmentos (1..=8)     28..32 reservado (0)
//!   32..   segmentos de 24 bytes: vaddr u64, file_off u32, file_len u32, mem_len u32, perm u32
//! `perm`: bit0 = R (obrigatorio), bit1 = W, bit2 = X; W e X juntos sao rejeitados.
//! Bytes de `mem_len` alem de `file_len` sao zero (.bss).
use crate::mem::paging::PAGE_SIZE;
use crate::mem::uaccess::USER_BASE;

pub const MAGIC: [u8; 8] = *b"NXIMG1\0\0";
/// C3.157: assinatura publica do executavel Fer (.fer); layout de segmentos compativel com NXIMG1.
pub const FER_MAGIC: [u8; 8] = *b"FERAPP1\0";
pub const HEADER_SIZE: usize = 32;
pub const SEG_SIZE: usize = 24;
pub const MAX_SEGS: usize = 8;

/// Janela virtual do userland-Rust (tudo dentro de PML4[1]).
pub const IMG_BASE: u64 = USER_BASE + 0x0100_0000;
pub const IMG_LIMIT: u64 = IMG_BASE + 0x0600_0000; // C3.107.2: 96 MiB para codigo + dados (a GUI passou de 24 MiB)
/// C3.107.2: o heap mora DEPOIS de tudo (framebuffer +512 MiB, BARs +640 MiB, pilha +768 MiB, DMA +1 GiB): com ate
/// 512 MiB a partir de +256 MiB (o lugar antigo) ele passaria por cima do framebuffer, das BARs e da pilha.
pub const HEAP_BASE: u64 = USER_BASE + 0x8000_0000;
pub const FB_BASE: u64 = USER_BASE + 0x2000_0000;
pub const STACK_TOP: u64 = USER_BASE + 0x3000_0000;

pub const MAX_IMAGE_PAGES: u64 = 24_576; // 96 MiB de imagem carregada (igual ao teto do modulo no GRUB)
pub const MAX_HEAP_PAGES: u32 = 131_072; // 512 MiB pedidos no maximo (a GUI: video 4K); o kernel da o que couber (`process::heap_pages_for`)
/// Heap que todo processo recebe se pedir (o maximo antigo): abaixo disto o kernel nao corta, falha como antes.
pub const BASE_HEAP_PAGES: u32 = 24_576;
pub const MIN_STACK_PAGES: u32 = 4;
pub const MAX_STACK_PAGES: u32 = 256; // 1 MiB

// C3.107.2: as regioes da janela nunca se sobrepoem, com o maior tamanho que cada uma pode ter
// (o framebuffer e as BARs sao conferidos em pci.rs).
const _: () = assert!(MAX_IMAGE_PAGES * PAGE_SIZE <= IMG_LIMIT - IMG_BASE, "a imagem maxima cabe na janela de codigo");
const _: () = assert!(IMG_LIMIT <= FB_BASE, "codigo antes do framebuffer");
const _: () = assert!(STACK_TOP <= crate::platform::pci::DMA_BASE, "pilha antes do DMA");
const _: () = assert!(crate::platform::pci::DMA_BASE + crate::platform::pci::DMA_MAX_PAGES as u64 * PAGE_SIZE <= HEAP_BASE, "DMA antes do heap");
const _: () = assert!(HEAP_BASE + MAX_HEAP_PAGES as u64 * PAGE_SIZE <= crate::mem::uaccess::USER_END, "o heap maximo cabe no espaco do usuario");

pub const PERM_R: u32 = 1;
pub const PERM_W: u32 = 2;
pub const PERM_X: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    TooShort,
    BadMagic,
    BadHeader,
    BadSegment,
    Overlap,
    WxViolation,
    BadEntry,
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Segment {
    pub vaddr: u64,
    pub file_off: u32,
    pub file_len: u32,
    pub mem_len: u32,
    pub perm: u32,
}

impl Segment {
    pub fn pages(&self) -> u64 { (self.mem_len as u64).div_ceil(PAGE_SIZE) }
    pub fn end(&self) -> u64 { self.vaddr + self.pages() * PAGE_SIZE }
}

#[derive(Clone, Copy, Debug)]
pub struct ImageMeta {
    pub entry: u64,
    pub heap_pages: u32,
    pub stack_pages: u32,
    pub segs: [Segment; MAX_SEGS],
    pub nsegs: usize,
    pub file_len: u64,
}

impl ImageMeta {
    pub fn segments(&self) -> &[Segment] { &self.segs[..self.nsegs] }
    pub fn total_pages(&self) -> u64 { self.segments().iter().map(|s| s.pages()).sum() }
}

#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    pub entry: u64,
    pub heap_pages: u32,
    pub stack_pages: u32,
    pub segs: [Segment; MAX_SEGS],
    pub nsegs: usize,
    pub data: &'a [u8],
}

impl<'a> Image<'a> {
    pub fn segments(&self) -> &[Segment] { &self.segs[..self.nsegs] }
    /// Bytes de arquivo do segmento `s` (ja validados em `parse`).
    pub fn file_bytes(&self, s: &Segment) -> &'a [u8] {
        &self.data[s.file_off as usize..s.file_off as usize + s.file_len as usize]
    }
    pub fn total_pages(&self) -> u64 { self.segments().iter().map(|s| s.pages()).sum() }
}

fn u32_at(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn u64_at(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }

/// Valida somente o cabecalho/tabela; os bytes dos segmentos podem continuar no espaco do processo-pai.
pub fn parse_metadata(header: &[u8], file_len: u64) -> Result<ImageMeta, ImageError> {
    if header.len() < HEADER_SIZE { return Err(ImageError::TooShort); }
    if header[0..8] != MAGIC && header[0..8] != FER_MAGIC { return Err(ImageError::BadMagic); }
    let entry = u64_at(header, 8);
    let (heap_pages, stack_pages, nsegs, reserved) = (u32_at(header, 16), u32_at(header, 20), u32_at(header, 24), u32_at(header, 28));
    if reserved != 0 || nsegs == 0 || nsegs as usize > MAX_SEGS { return Err(ImageError::BadHeader); }
    if heap_pages > MAX_HEAP_PAGES || !(MIN_STACK_PAGES..=MAX_STACK_PAGES).contains(&stack_pages) { return Err(ImageError::BadHeader); }
    let nsegs = nsegs as usize;
    if header.len() < HEADER_SIZE + nsegs * SEG_SIZE { return Err(ImageError::TooShort); }
    let mut segs = [Segment::default(); MAX_SEGS];
    let mut total = 0u64;
    for (i, slot) in segs.iter_mut().enumerate().take(nsegs) {
        let o = HEADER_SIZE + i * SEG_SIZE;
        let seg = Segment {
            vaddr: u64_at(header, o), file_off: u32_at(header, o + 8), file_len: u32_at(header, o + 12),
            mem_len: u32_at(header, o + 16), perm: u32_at(header, o + 20),
        };
        if seg.vaddr % PAGE_SIZE != 0 || seg.vaddr < IMG_BASE || seg.mem_len == 0 || seg.file_len > seg.mem_len { return Err(ImageError::BadSegment); }
        if seg.perm & PERM_R == 0 || seg.perm & !(PERM_R | PERM_W | PERM_X) != 0 { return Err(ImageError::BadSegment); }
        if seg.perm & PERM_W != 0 && seg.perm & PERM_X != 0 { return Err(ImageError::WxViolation); }
        let seg_end = seg.vaddr.checked_add(seg.pages() * PAGE_SIZE).ok_or(ImageError::BadSegment)?;
        if seg_end > IMG_LIMIT { return Err(ImageError::BadSegment); }
        let file_end = (seg.file_off as u64).checked_add(seg.file_len as u64).ok_or(ImageError::BadSegment)?;
        if file_end > file_len { return Err(ImageError::BadSegment); }
        total += seg.pages();
        if total > MAX_IMAGE_PAGES { return Err(ImageError::TooLarge); }
        *slot = seg;
    }
    for i in 0..nsegs {
        for j in i + 1..nsegs {
            if segs[i].vaddr < segs[j].end() && segs[j].vaddr < segs[i].end() { return Err(ImageError::Overlap); }
        }
    }
    let entry_ok = segs[..nsegs].iter().any(|seg| seg.perm & PERM_X != 0 && entry >= seg.vaddr && entry < seg.vaddr + seg.mem_len as u64);
    if !entry_ok { return Err(ImageError::BadEntry); }
    Ok(ImageMeta { entry, heap_pages, stack_pages, segs, nsegs, file_len })
}

pub fn parse(blob: &[u8]) -> Result<Image<'_>, ImageError> {
    if blob.len() < HEADER_SIZE { return Err(ImageError::TooShort); }
    let raw_nsegs = u32_at(blob, 24);
    let table_len = if raw_nsegs == 0 || raw_nsegs as usize > MAX_SEGS { HEADER_SIZE } else { HEADER_SIZE + raw_nsegs as usize * SEG_SIZE };
    if blob.len() < table_len { return Err(ImageError::TooShort); }
    let meta = parse_metadata(&blob[..table_len], blob.len() as u64)?;
    Ok(Image { entry: meta.entry, heap_pages: meta.heap_pages, stack_pages: meta.stack_pages, segs: meta.segs, nsegs: meta.nsegs, data: blob })
}

#[cfg(test)]
pub(crate) mod testimg {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}};
    use super::*;
    use std::vec::Vec;

    /// Monta uma imagem valida: .text (RX) com `text`, .data (RW) com `data` + `bss` zeros.
    pub fn build(text: &[u8], data: &[u8], bss: u32, heap: u32, stack: u32) -> Vec<u8> {
        let nsegs = 2u32;
        let text_off = (HEADER_SIZE + nsegs as usize * SEG_SIZE) as u32;
        let data_off = text_off + text.len() as u32;
        let mut v = Vec::new();
        v.extend_from_slice(&MAGIC);
        v.extend_from_slice(&IMG_BASE.to_le_bytes());
        for x in [heap, stack, nsegs, 0] { v.extend_from_slice(&x.to_le_bytes()); }
        for (va, off, fl, ml, perm) in [
            (IMG_BASE, text_off, text.len() as u32, text.len() as u32, PERM_R | PERM_X),
            (IMG_BASE + 0x10_0000, data_off, data.len() as u32, data.len() as u32 + bss, PERM_R | PERM_W),
        ] {
            v.extend_from_slice(&va.to_le_bytes());
            for x in [off, fl, ml, perm] { v.extend_from_slice(&x.to_le_bytes()); }
        }
        v.extend_from_slice(text);
        v.extend_from_slice(data);
        v
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::testimg::build;
    use super::*;

    #[test]
    fn parses_metadata_without_materializing_the_full_image() {
        let b = build(&[0x90; 32], b"segment-data", 16, 16, 8);
        let table_len = HEADER_SIZE + 2 * SEG_SIZE;
        let meta = parse_metadata(&b[..table_len], b.len() as u64).unwrap();
        assert_eq!(meta.entry, IMG_BASE);
        assert_eq!(meta.nsegs, 2);
        assert_eq!(meta.file_len, b.len() as u64);
    }

    #[test]
    fn accepts_fer_executable_magic_without_changing_the_segment_abi() {
        let mut b = build(&[0x90; 32], b"data", 16, 16, 8);
        b[..8].copy_from_slice(&FER_MAGIC);
        let im = parse(&b).expect(".fer deve usar o mesmo parser seguro de imagem");
        assert_eq!(im.entry, IMG_BASE);
        assert_eq!(im.nsegs, 2);
    }

    #[test]
    fn parses_a_valid_image() {
        let b = build(&[0x90; 100], b"dados", 5000, 16, 8);
        let im = parse(&b).unwrap();
        assert_eq!((im.entry, im.heap_pages, im.stack_pages, im.nsegs), (IMG_BASE, 16, 8, 2));
        assert_eq!(im.segments()[0].pages(), 1);
        assert_eq!(im.segments()[1].pages(), 2, "5 + 5000 bytes ocupam 2 paginas");
        assert_eq!(im.file_bytes(&im.segments()[1]), b"dados");
        assert_eq!(im.total_pages(), 3);
    }

    fn patch(b: &mut [u8], off: usize, v: &[u8]) { b[off..off + v.len()].copy_from_slice(v); }
    const S0: usize = HEADER_SIZE; // segmento 0
    const S1: usize = HEADER_SIZE + SEG_SIZE;

    #[test]
    fn rejects_malformed_headers() {
        let good = build(&[0x90; 16], b"d", 0, 4, 8);
        assert!(parse(&good).is_ok());
        assert_eq!(parse(&[]).unwrap_err(), ImageError::TooShort);
        assert_eq!(parse(&good[..31]).unwrap_err(), ImageError::TooShort);
        assert_eq!(parse(&good[..HEADER_SIZE + SEG_SIZE]).unwrap_err(), ImageError::TooShort, "tabela truncada");
        let mut b = good.clone(); b[0] = b'X'; assert_eq!(parse(&b).unwrap_err(), ImageError::BadMagic);
        let mut b = good.clone(); patch(&mut b, 24, &0u32.to_le_bytes()); assert_eq!(parse(&b).unwrap_err(), ImageError::BadHeader);
        let mut b = good.clone(); patch(&mut b, 24, &9u32.to_le_bytes()); assert_eq!(parse(&b).unwrap_err(), ImageError::BadHeader);
        let mut b = good.clone(); patch(&mut b, 28, &1u32.to_le_bytes()); assert_eq!(parse(&b).unwrap_err(), ImageError::BadHeader, "reservado");
        let mut b = good.clone(); patch(&mut b, 16, &(MAX_HEAP_PAGES + 1).to_le_bytes()); assert_eq!(parse(&b).unwrap_err(), ImageError::BadHeader);
        let mut b = good.clone(); patch(&mut b, 20, &3u32.to_le_bytes()); assert_eq!(parse(&b).unwrap_err(), ImageError::BadHeader, "pilha pequena");
        let mut b = good.clone(); patch(&mut b, 20, &(MAX_STACK_PAGES + 1).to_le_bytes()); assert_eq!(parse(&b).unwrap_err(), ImageError::BadHeader);
    }

    #[test]
    fn rejects_hostile_segments() {
        let good = build(&[0x90; 16], b"d", 0, 4, 8);
        let cases: [(&str, usize, std::vec::Vec<u8>, ImageError); 12] = [
            ("vaddr desalinhado", S0, (IMG_BASE + 1).to_le_bytes().to_vec(), ImageError::BadSegment),
            ("abaixo da janela", S0, (IMG_BASE - 4096).to_le_bytes().to_vec(), ImageError::BadSegment),
            ("kernel (identidade)", S0, 0x10_0000u64.to_le_bytes().to_vec(), ImageError::BadSegment),
            ("estoura a janela", S1, IMG_LIMIT.to_le_bytes().to_vec(), ImageError::BadSegment),
            ("vaddr+len overflow", S1, (u64::MAX & !0xfff).to_le_bytes().to_vec(), ImageError::BadSegment),
            ("file_off fora", S0 + 8, u32::MAX.to_le_bytes().to_vec(), ImageError::BadSegment),
            ("file_len > mem_len", S0 + 12, 64u32.to_le_bytes().to_vec(), ImageError::BadSegment),
            ("mem_len zero", S1 + 16, 0u32.to_le_bytes().to_vec(), ImageError::BadSegment),
            ("sem R", S0 + 20, PERM_X.to_le_bytes().to_vec(), ImageError::BadSegment),
            ("bit desconhecido", S0 + 20, (PERM_R | 8).to_le_bytes().to_vec(), ImageError::BadSegment),
            ("W^X", S0 + 20, (PERM_R | PERM_W | PERM_X).to_le_bytes().to_vec(), ImageError::WxViolation),
            ("sobreposicao", S1, IMG_BASE.to_le_bytes().to_vec(), ImageError::Overlap),
        ];
        for (name, off, bytes, want) in cases {
            let mut b = good.clone();
            patch(&mut b, off, &bytes);
            assert_eq!(parse(&b).err(), Some(want), "{name}");
        }
    }

    #[test]
    fn entry_must_be_inside_an_executable_segment() {
        let good = build(&[0x90; 16], b"d", 0, 4, 8);
        for (name, e) in [("nulo", 0u64), ("no kernel", 0x10_0000), ("no .data (RW)", IMG_BASE + 0x10_0000), ("apos o codigo", IMG_BASE + 16)] {
            let mut b = good.clone();
            patch(&mut b, 8, &e.to_le_bytes());
            assert_eq!(parse(&b).unwrap_err(), ImageError::BadEntry, "{name}");
        }
        let mut b = good.clone();
        patch(&mut b, 8, &(IMG_BASE + 15).to_le_bytes());
        assert!(parse(&b).is_ok(), "ultimo byte do codigo");
    }

    #[test]
    fn rejects_images_that_are_too_big_to_load() {
        let mut b = build(&[0x90; 16], b"d", 0, 4, 8);
        // C3.128: teto atualizado (C3.107.2 subiu para 24576 paginas = 96 MiB; o teste ainda usava 6144).
        // 2 segmentos de 12800 paginas => 25600 > 24576 (o teto de paginas e conferido antes da sobreposicao)
        let pages = (MAX_IMAGE_PAGES as u32 / 2 + 512) * 4096;
        patch(&mut b, S0 + 12, &0u32.to_le_bytes());
        patch(&mut b, S0 + 16, &pages.to_le_bytes());
        patch(&mut b, S0 + 8, &0u32.to_le_bytes());
        patch(&mut b, S1 + 8, &0u32.to_le_bytes());
        patch(&mut b, S1 + 12, &0u32.to_le_bytes());
        patch(&mut b, S1 + 16, &pages.to_le_bytes());
        assert_eq!(parse(&b).unwrap_err(), ImageError::TooLarge);
    }

    #[test]
    fn fuzz_truncations_and_bit_flips_never_panic() {
        let good = build(&[0x90; 64], b"dados", 100, 4, 8);
        for cut in 0..good.len() { let _ = parse(&good[..cut]); }
        let mut x = 0x1234_5678u32;
        for _ in 0..4000 {
            let mut b = good.clone();
            x ^= x << 13; x ^= x >> 17; x ^= x << 5;
            let i = (x as usize) % HEADER_SIZE.max(b.len().min(HEADER_SIZE + 2 * SEG_SIZE));
            b[i] ^= 1 << (x % 8);
            if let Ok(im) = parse(&b) {
                // qualquer imagem aceita tem de ser segura de carregar
                for s in im.segments() {
                    assert!(s.vaddr >= IMG_BASE && s.end() <= IMG_LIMIT && s.file_len <= s.mem_len);
                    let _ = im.file_bytes(s);
                }
            }
        }
    }
}
