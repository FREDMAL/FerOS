//! C3.173 — EDID do painel: leitura fisica por I2C-over-AUX (DDC 0x50 + segmento E-DDC 0x30) e decodificacao completa.
//!
//! Decodifica o bloco base (identidade, tamanho fisico, profundidade de cor, quatro descritores) e as extensoes CTA-861
//! (temporizacoes detalhadas extras). Nao presume 1800x1200: o modo nativo e o primeiro Detailed Timing Descriptor que o
//! painel anunciar (regra do EDID 1.3+: o primeiro DTD e o preferido).
use crate::aux::{Aux, AuxError, DDC_ADDR, DDC_SEGMENT_ADDR};
use crate::hw::Hw;
use crate::timing::Timing;
use alloc::string::String;
use alloc::vec::Vec;

pub const BLOCK: usize = 128;
pub const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdidError { Header, Checksum, Version, NoTiming, Aux(AuxError) }

impl EdidError {
    pub fn text(self) -> &'static str {
        match self {
            EdidError::Header => "EDID: cabecalho invalido",
            EdidError::Checksum => "EDID: checksum invalido",
            EdidError::Version => "EDID: versao nao suportada",
            EdidError::NoTiming => "EDID: nenhuma temporizacao detalhada valida",
            EdidError::Aux(e) => e.text(),
        }
    }
}

impl From<AuxError> for EdidError { fn from(e: AuxError) -> Self { EdidError::Aux(e) } }

/// O que o painel diz de si.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Panel {
    /// Codigo PNP do fabricante (3 letras, ex. "SHP", "LGD", "BOE").
    pub manufacturer: [u8; 3],
    pub product: u16,
    pub serial: u32,
    pub week: u8,
    pub year: u16,
    pub version: (u8, u8),
    pub digital: bool,
    /// Bits por cor anunciados (EDID 1.4, entrada digital); `None` = nao definido.
    pub bpc: Option<u8>,
    /// Interface digital declarada como DisplayPort (EDID 1.4).
    pub displayport: bool,
    pub width_mm: u16,
    pub height_mm: u16,
    /// Nome (descritor 0xFC) e textos livres (0xFE: nos notebooks costuma ser o modelo do painel).
    pub name: String,
    pub texts: Vec<String>,
    /// Temporizacoes detalhadas validas; a primeira e a preferida (nativa).
    pub timings: Vec<Timing>,
    pub extensions: u8,
    /// Blocos de extensao lidos e aceitos.
    pub ext_ok: u8,
    /// Problemas encontrados nas extensoes (o bloco base continua valendo).
    pub notes: Vec<String>,
}

impl Panel {
    pub fn preferred(&self) -> Option<&Timing> { self.timings.first() }
    pub fn manufacturer_str(&self) -> &str { core::str::from_utf8(&self.manufacturer).unwrap_or("???") }
    /// "SHP 14E0 \"LQ100P1JX51\"" (ou so o codigo).
    pub fn label(&self) -> String {
        let model = if !self.name.is_empty() { self.name.clone() } else { self.texts.first().cloned().unwrap_or_default() };
        if model.is_empty() { alloc::format!("{} {:04X}", self.manufacturer_str(), self.product) } else { alloc::format!("{} {:04X} \"{}\"", self.manufacturer_str(), self.product, model) }
    }
}

fn checksum_ok(b: &[u8]) -> bool { b[..BLOCK].iter().fold(0u8, |a, v| a.wrapping_add(*v)) == 0 }

fn text_of(d: &[u8]) -> String {
    let mut s = String::new();
    for &c in &d[5..18] { if c == 0x0A || c == 0 { break; } if (0x20..0x7F).contains(&c) { s.push(c as char); } }
    String::from(s.trim_end())
}

/// Decodifica um Detailed Timing Descriptor de 18 bytes. `None` se for descritor de texto ou invalido.
pub fn parse_dtd(d: &[u8]) -> Option<Timing> {
    let clock_10khz = u16::from_le_bytes([d[0], d[1]]) as u32;
    if clock_10khz == 0 { return None; }
    let ha = d[2] as u32 | ((d[4] as u32 & 0xF0) << 4);
    let hb = d[3] as u32 | ((d[4] as u32 & 0x0F) << 8);
    let va = d[5] as u32 | ((d[7] as u32 & 0xF0) << 4);
    let vb = d[6] as u32 | ((d[7] as u32 & 0x0F) << 8);
    let hso = d[8] as u32 | ((d[11] as u32 & 0xC0) << 2);
    let hsw = d[9] as u32 | ((d[11] as u32 & 0x30) << 4);
    let vso = (d[10] as u32 >> 4) | ((d[11] as u32 & 0x0C) << 2);
    let vsw = (d[10] as u32 & 0x0F) | ((d[11] as u32 & 0x03) << 4);
    let flags = d[17];
    let digital_sep = flags & 0x18 == 0x18;
    let t = Timing {
        clock_khz: clock_10khz * 10,
        h_active: ha, h_sync_start: ha + hso, h_sync_end: ha + hso + hsw, h_total: ha + hb,
        v_active: va, v_sync_start: va + vso, v_sync_end: va + vso + vsw, v_total: va + vb,
        // sem sincronismo digital separado declarado, o i915 assume positivo
        hsync_pos: !digital_sep || flags & 0x02 != 0,
        vsync_pos: !digital_sep || flags & 0x04 != 0,
        interlaced: flags & 0x80 != 0,
    };
    // offsets zerados (alguns paineis): o sincronismo comeca no 1o pixel do apagamento
    let t = if hso == 0 || vso == 0 {
        Timing { h_sync_start: t.h_sync_start.max(ha + 1), h_sync_end: t.h_sync_end.max(ha + 2).min(t.h_total), v_sync_start: t.v_sync_start.max(va + 1), v_sync_end: t.v_sync_end.max(va + 2).min(t.v_total), ..t }
    } else { t };
    t.validate().ok().map(|_| t)
}

/// Decodifica o bloco base (128 bytes).
pub fn parse_base(b: &[u8]) -> Result<Panel, EdidError> {
    if b.len() < BLOCK { return Err(EdidError::Header); }
    if b[..8] != HEADER { return Err(EdidError::Header); }
    if !checksum_ok(b) { return Err(EdidError::Checksum); }
    if b[18] != 1 { return Err(EdidError::Version); }
    let m = u16::from_be_bytes([b[8], b[9]]);
    let letter = |v: u16| { let c = (v & 31) as u8; if (1..=26).contains(&c) { b'A' + c - 1 } else { b'?' } };
    let mut p = Panel {
        manufacturer: [letter(m >> 10), letter(m >> 5), letter(m)],
        product: u16::from_le_bytes([b[10], b[11]]),
        serial: u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
        week: b[16], year: 1990 + b[17] as u16, version: (b[18], b[19]),
        digital: b[20] & 0x80 != 0,
        width_mm: b[21] as u16 * 10, height_mm: b[22] as u16 * 10,
        extensions: b[126],
        ..Panel::default()
    };
    if p.digital && b[19] >= 4 {
        p.bpc = match (b[20] >> 4) & 7 { 1 => Some(6), 2 => Some(8), 3 => Some(10), 4 => Some(12), 5 => Some(14), 6 => Some(16), _ => None };
        p.displayport = b[20] & 0x0F == 5;
    }
    for k in 0..4 {
        let d = &b[54 + 18 * k..72 + 18 * k];
        if d[0] != 0 || d[1] != 0 {
            if let Some(t) = parse_dtd(d) {
                // o tamanho fisico do DTD (mm) e mais preciso que o do byte 21/22 (cm)
                if p.timings.is_empty() {
                    let (wmm, hmm) = (d[12] as u16 | ((d[14] as u16 & 0xF0) << 4), d[13] as u16 | ((d[14] as u16 & 0x0F) << 8));
                    if wmm > 0 && hmm > 0 { p.width_mm = wmm; p.height_mm = hmm; }
                }
                p.timings.push(t);
            } else {
                p.notes.push(alloc::format!("descritor {} com temporizacao invalida (ignorado)", k));
            }
        } else {
            match d[3] {
                0xFC => p.name = text_of(d),
                0xFE => { let t = text_of(d); if !t.is_empty() { p.texts.push(t); } }
                _ => {}
            }
        }
    }
    if p.timings.is_empty() { return Err(EdidError::NoTiming); }
    Ok(p)
}

/// Acrescenta as temporizacoes de uma extensao CTA-861 (tag 0x02). Outras extensoes sao anotadas e ignoradas.
pub fn add_extension(p: &mut Panel, b: &[u8]) {
    if b.len() < BLOCK || !checksum_ok(b) { p.notes.push("extensao com checksum invalido (ignorada)".into()); return; }
    match b[0] {
        0x02 => {
            let start = b[2] as usize;
            if start >= 4 && start < BLOCK {
                let mut off = start;
                while off + 18 <= 127 {
                    if b[off] == 0 && b[off + 1] == 0 { break; }
                    if let Some(t) = parse_dtd(&b[off..off + 18]) {
                        if !p.timings.iter().any(|x| x == &t) { p.timings.push(t); }
                    }
                    off += 18;
                }
            }
            p.ext_ok += 1;
        }
        0x70 => { p.notes.push("extensao DisplayID presente (nao decodificada; o bloco base basta para o eDP)".into()); p.ext_ok += 1; }
        t => p.notes.push(alloc::format!("extensao de tipo {:#04x} ignorada", t)),
    }
}

/// Le um bloco de 128 bytes (bloco `n`: segmento `n/2`, deslocamento `(n%2)*128`).
pub fn read_block<H: Hw + ?Sized>(aux: &mut Aux, h: &mut H, n: u8) -> Result<[u8; BLOCK], AuxError> {
    let mut buf = [0u8; BLOCK];
    let seg = n / 2;
    if seg > 0 { aux.i2c_write(h, DDC_SEGMENT_ADDR, &[seg], true)?; }
    aux.i2c_write(h, DDC_ADDR, &[(n % 2) * 128], true)?;
    aux.i2c_read(h, DDC_ADDR, &mut buf, false)?;
    Ok(buf)
}

/// Le e decodifica o EDID completo (base + ate 3 extensoes). Cada bloco tem ate 3 tentativas (checksum/AUX).
/// Devolve tambem os bytes crus (para o relatorio e para comparar entre partidas).
pub fn read<H: Hw + ?Sized>(aux: &mut Aux, h: &mut H) -> Result<(Panel, Vec<u8>), EdidError> {
    let mut last = EdidError::Checksum;
    let mut base = None;
    for _ in 0..3 {
        match read_block(aux, h, 0) {
            Ok(b) => match parse_base(&b) {
                Ok(p) => { base = Some((p, b)); break; }
                Err(e) => last = e,
            },
            Err(e) => last = EdidError::Aux(e),
        }
        h.sleep_us(2000);
    }
    let (mut p, b0) = base.ok_or(last)?;
    let mut raw = b0.to_vec();
    for n in 1..=p.extensions.min(3) {
        let mut got = None;
        for _ in 0..3 {
            if let Ok(b) = read_block(aux, h, n) { if checksum_ok(&b) { got = Some(b); break; } }
            h.sleep_us(2000);
        }
        match got {
            Some(b) => { add_extension(&mut p, &b); raw.extend_from_slice(&b); }
            None => p.notes.push(alloc::format!("extensao {} ilegivel apos 3 tentativas", n)),
        }
    }
    if p.extensions > 3 { p.notes.push(alloc::format!("{} extensoes anunciadas; lidas so as 3 primeiras", p.extensions)); }
    Ok((p, raw))
}

/// Monta um bloco base valido (para testes e para o simulador): um DTD, nome e profundidade de cor.
#[cfg(test)]
pub fn build_base(t: &Timing, name: &str, mfg: &str, product: u16, bpc8: bool, extensions: u8) -> [u8; BLOCK] {
    let mut b = [0u8; BLOCK];
    b[..8].copy_from_slice(&HEADER);
    let m = mfg.as_bytes();
    let code = ((m[0] - b'A' + 1) as u16) << 10 | ((m[1] - b'A' + 1) as u16) << 5 | (m[2] - b'A' + 1) as u16;
    b[8..10].copy_from_slice(&code.to_be_bytes());
    b[10..12].copy_from_slice(&product.to_le_bytes());
    b[16] = 1; b[17] = 27; b[18] = 1; b[19] = 4;
    b[20] = 0x80 | if bpc8 { 0x20 } else { 0x10 } | 0x05;
    b[21] = 22; b[22] = 15;
    b[54..72].copy_from_slice(&dtd(t, 217, 145));
    let d = &mut b[72..90];
    d[3] = 0xFC;
    for (i, c) in name.bytes().take(13).enumerate() { d[5 + i] = c; }
    if name.len() < 13 { d[5 + name.len()] = 0x0A; }
    b[126] = extensions;
    let s = b[..127].iter().fold(0u8, |a, v| a.wrapping_add(*v));
    b[127] = 0u8.wrapping_sub(s);
    b
}

#[cfg(test)]
pub fn dtd(t: &Timing, wmm: u16, hmm: u16) -> [u8; 18] {
    let mut d = [0u8; 18];
    d[0..2].copy_from_slice(&((t.clock_khz / 10) as u16).to_le_bytes());
    let (hb, vb) = (t.h_total - t.h_active, t.v_total - t.v_active);
    let (hso, hsw) = (t.h_sync_start - t.h_active, t.h_sync_end - t.h_sync_start);
    let (vso, vsw) = (t.v_sync_start - t.v_active, t.v_sync_end - t.v_sync_start);
    d[2] = t.h_active as u8; d[3] = hb as u8; d[4] = (((t.h_active >> 8) as u8) << 4) | (hb >> 8) as u8;
    d[5] = t.v_active as u8; d[6] = vb as u8; d[7] = (((t.v_active >> 8) as u8) << 4) | (vb >> 8) as u8;
    d[8] = hso as u8; d[9] = hsw as u8; d[10] = ((vso as u8 & 0xF) << 4) | (vsw as u8 & 0xF);
    d[11] = (((hso >> 8) as u8 & 3) << 6) | (((hsw >> 8) as u8 & 3) << 4) | (((vso >> 4) as u8 & 3) << 2) | ((vsw >> 4) as u8 & 3);
    d[12] = wmm as u8; d[13] = hmm as u8; d[14] = (((wmm >> 8) as u8) << 4) | (hmm >> 8) as u8;
    d[17] = 0x18 | if t.vsync_pos { 4 } else { 0 } | if t.hsync_pos { 2 } else { 0 };
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn panel_timing() -> Timing {
        Timing { clock_khz: 145_200, h_active: 1800, h_sync_start: 1848, h_sync_end: 1880, h_total: 1960, v_active: 1200, v_sync_start: 1203, v_sync_end: 1213, v_total: 1235, hsync_pos: true, vsync_pos: false, interlaced: false }
    }

    #[test]
    fn base_block_full_decode() {
        let t = panel_timing();
        let b = build_base(&t, "PAINEL TESTE", "SHP", 0x14E0, true, 0);
        let p = parse_base(&b).unwrap();
        assert_eq!(p.manufacturer_str(), "SHP");
        assert_eq!(p.product, 0x14E0);
        assert_eq!(p.name, "PAINEL TESTE");
        assert_eq!((p.width_mm, p.height_mm), (217, 145), "tamanho do DTD em mm");
        assert_eq!(p.bpc, Some(8));
        assert!(p.displayport && p.digital);
        assert_eq!(p.preferred(), Some(&t), "DTD decodificado com sincronismos e polaridades");
        assert_eq!(p.label(), "SHP 14E0 \"PAINEL TESTE\"");
    }

    #[test]
    fn rejects_bad_blocks() {
        let t = panel_timing();
        let mut b = build_base(&t, "X", "SHP", 1, true, 0);
        b[20] ^= 1;
        assert_eq!(parse_base(&b), Err(EdidError::Checksum));
        let mut h = build_base(&t, "X", "SHP", 1, true, 0);
        h[0] = 1;
        assert_eq!(parse_base(&h), Err(EdidError::Header));
        // sem DTD
        let mut n = build_base(&t, "X", "SHP", 1, true, 0);
        n[54] = 0; n[55] = 0;
        let s = n[..127].iter().fold(0u8, |a, v| a.wrapping_add(*v));
        n[127] = 0u8.wrapping_sub(s);
        assert_eq!(parse_base(&n), Err(EdidError::NoTiming));
    }

    #[test]
    fn cta_extension_adds_timings_without_duplicates() {
        let t = panel_timing();
        let mut p = parse_base(&build_base(&t, "X", "SHP", 1, true, 1)).unwrap();
        let t48 = Timing { clock_khz: 116_160, ..t }; // mesma raster a ~48 Hz (DRRS)
        let mut e = [0u8; 128];
        e[0] = 0x02; e[1] = 3; e[2] = 4;
        e[4..22].copy_from_slice(&dtd(&t, 0, 0));
        e[22..40].copy_from_slice(&dtd(&t48, 0, 0));
        let s = e[..127].iter().fold(0u8, |a, v| a.wrapping_add(*v));
        e[127] = 0u8.wrapping_sub(s);
        add_extension(&mut p, &e);
        assert_eq!(p.timings.len(), 2);
        assert_eq!(p.timings[1].refresh_millihz() / 1000, 47);
        assert_eq!(p.ext_ok, 1);
    }
}
