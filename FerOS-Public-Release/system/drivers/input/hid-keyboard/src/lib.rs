//! Driver de teclado **HID** para o Type Cover do Surface Go.
//!
//! # O que é (e o que NÃO é)
//! * A parte que independe do cabo: lê o **descritor de relatório HID** (dizendo onde ficam os modificadores e as teclas) e
//!   converte relatórios de teclado em eventos **scancode set 1** (`0x100 | código` quando tem prefixo E0) — o mesmo formato
//!   que o `KeyMap` do Fer já entende. Funciona para qualquer teclado HID (USB, I²C-HID ou SPI-HID).
//! * **Não há transporte.** Falar com o Type Cover do Surface Go pede I²C-HID pelo controlador Intel LPSS/DesignWare (descoberto
//!   via ACPI, com interrupção por GPIO). Isso depende de ACPI + MMIO + IRQ no Ring 3, que o kernel ainda não oferece, e eu
//!   **não tenho o aparelho** para confirmar qual transporte e quais relatórios o Type Cover usa. Por isso nada aqui foi
//!   validado com o teclado real: os testes usam descritores e relatórios escritos à mão (o descritor de boot padrão da USB HID).
//! * Só teclas e modificadores. Teclas multimídia, touchpad e retroiluminação do Type Cover não são tratados.
#![no_std]
#[cfg(test)]
extern crate std;

pub const MAX_KEYS: usize = 8;

/// Evento no formato do ABI do Fer (`nxrt::abi::Event::Key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent { pub code: u16, pub pressed: bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// O descritor não tem campo de teclado (modificadores + vetor de teclas).
    NoKeyboard,
    Truncated,
    /// Campo que não começa em fronteira de byte (não suportado).
    Unaligned,
    TooManyKeys,
    /// O relatório não é o do teclado ou é curto demais.
    BadReport,
}

/// Onde ficam os campos do teclado dentro do relatório.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// 0 = descritor sem Report ID (o relatório começa direto nos dados).
    pub report_id: u8,
    pub mod_byte: usize,
    pub key_byte: usize,
    pub key_count: usize,
}

/// Interpreta o descritor de relatório HID (só o necessário para teclados).
pub fn parse_descriptor(d: &[u8]) -> Result<Layout, Error> {
    let (mut page, mut size, mut count, mut rid) = (0u32, 0u32, 0u32, 0u8);
    let (mut umin, mut umax) = (None::<u32>, None::<u32>);
    let mut offs = [(0u8, 0u32); 8]; // (report id, bits já usados)
    let mut n_offs = 1;
    let (mut mods, mut keys) = (None::<(u8, u32)>, None::<(u8, u32, u32)>);
    let mut i = 0;
    while i < d.len() {
        let b = d[i];
        if b == 0xFE { // item longo: pula
            let len = *d.get(i + 1).ok_or(Error::Truncated)? as usize;
            i += 3 + len;
            continue;
        }
        let sz = match b & 3 { 3 => 4, s => s as usize };
        let raw = d.get(i + 1..i + 1 + sz).ok_or(Error::Truncated)?;
        let val = raw.iter().enumerate().fold(0u32, |a, (k, &x)| a | (x as u32) << (8 * k));
        let (ty, tag) = ((b >> 2) & 3, b >> 4);
        match (ty, tag) {
            (1, 0) => page = val,
            (1, 7) => size = val,
            (1, 8) => { rid = val as u8; if !offs[..n_offs].iter().any(|o| o.0 == rid) && n_offs < offs.len() { offs[n_offs] = (rid, 0); n_offs += 1; } }
            (1, 9) => count = val,
            (2, 1) => umin = Some(val),
            (2, 2) => umax = Some(val),
            (0, 8) => { // Input
                let slot = offs[..n_offs].iter().position(|o| o.0 == rid).unwrap_or(0);
                let start = offs[slot].1;
                let constant = val & 1 != 0;
                let variable = val & 2 != 0;
                if page == 7 && !constant {
                    if variable && size == 1 && count == 8 && umin == Some(0xE0) && umax == Some(0xE7) { mods = Some((rid, start)); }
                    else if !variable && size == 8 && count >= 1 { keys = Some((rid, start, count)); }
                }
                offs[slot].1 = start + size * count;
            }
            _ => {}
        }
        if ty == 0 { umin = None; umax = None; } // itens locais valem só até o próximo item principal
        i += 1 + sz;
    }
    let ((mr, mo), (kr, ko, kc)) = (mods.ok_or(Error::NoKeyboard)?, keys.ok_or(Error::NoKeyboard)?);
    if mr != kr { return Err(Error::NoKeyboard); }
    if mo % 8 != 0 || ko % 8 != 0 { return Err(Error::Unaligned); }
    if kc as usize > MAX_KEYS { return Err(Error::TooManyKeys); }
    Ok(Layout { report_id: kr, mod_byte: (mo / 8) as usize, key_byte: (ko / 8) as usize, key_count: kc as usize })
}

/// Uso HID (página 7) → scancode set 1 (`0x100 | c` = com prefixo E0).
pub fn usage_to_set1(u: u8) -> Option<u16> {
    const LETTERS: [u8; 26] = [0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C];
    Some(match u {
        0x04..=0x1D => LETTERS[(u - 0x04) as usize] as u16,
        0x1E..=0x27 => (u - 0x1E + 2) as u16, // 1..9 -> 0x02..0x0A, 0 -> 0x0B
        0x28 => 0x1C, 0x29 => 0x01, 0x2A => 0x0E, 0x2B => 0x0F, 0x2C => 0x39,
        0x2D => 0x0C, 0x2E => 0x0D, 0x2F => 0x1A, 0x30 => 0x1B, 0x31 => 0x2B,
        0x33 => 0x27, 0x34 => 0x28, 0x35 => 0x29, 0x36 => 0x33, 0x37 => 0x34, 0x38 => 0x35, 0x39 => 0x3A,
        0x3A..=0x43 => (u - 0x3A + 0x3B) as u16, // F1..F10
        0x44 => 0x57, 0x45 => 0x58,
        0x49 => 0x152, 0x4A => 0x147, 0x4B => 0x149, 0x4C => 0x153, 0x4D => 0x14F, 0x4E => 0x151,
        0x4F => 0x14D, 0x50 => 0x14B, 0x51 => 0x150, 0x52 => 0x148,
        _ => return None,
    })
}

/// Bit do byte de modificadores → scancode (LCtrl, LShift, LAlt, LGui, RCtrl, RShift, RAlt, RGui).
const MODS: [u16; 8] = [0x1D, 0x2A, 0x38, 0x15B, 0x11D, 0x36, 0x138, 0x15C];

#[derive(Default)]
pub struct Keyboard {
    layout: Option<Layout>,
    mods: u8,
    keys: [u8; MAX_KEYS],
}

impl Keyboard {
    pub fn new(layout: Layout) -> Keyboard { Keyboard { layout: Some(layout), mods: 0, keys: [0; MAX_KEYS] } }
    /// Teclado de boot USB padrão (modificadores no byte 0, byte 1 reservado, 6 teclas a partir do byte 2).
    pub fn boot_protocol() -> Keyboard { Keyboard::new(Layout { report_id: 0, mod_byte: 0, key_byte: 2, key_count: 6 }) }

    /// Processa um relatório e emite os eventos (soltar antes de pressionar).
    pub fn feed(&mut self, report: &[u8], mut out: impl FnMut(KeyEvent)) -> Result<(), Error> {
        let l = self.layout.ok_or(Error::NoKeyboard)?;
        let data = if l.report_id != 0 {
            match report.split_first() { Some((&id, rest)) if id == l.report_id => rest, _ => return Err(Error::BadReport) }
        } else { report };
        if data.len() < l.mod_byte + 1 || data.len() < l.key_byte + l.key_count { return Err(Error::BadReport); }
        let mods = data[l.mod_byte];
        let mut keys = [0u8; MAX_KEYS];
        keys[..l.key_count].copy_from_slice(&data[l.key_byte..l.key_byte + l.key_count]);
        // 0x01 = ErrorRollOver (teclas demais): o relatório não diz nada, mantém o estado
        if keys[..l.key_count].contains(&1) { return Ok(()); }
        for b in 0..8 {
            let (was, is) = (self.mods >> b & 1 != 0, mods >> b & 1 != 0);
            if was && !is { out(KeyEvent { code: MODS[b], pressed: false }); }
        }
        for &k in self.keys.iter().filter(|&&k| k > 3) {
            if !keys[..l.key_count].contains(&k) { if let Some(c) = usage_to_set1(k) { out(KeyEvent { code: c, pressed: false }); } }
        }
        for b in 0..8 {
            let (was, is) = (self.mods >> b & 1 != 0, mods >> b & 1 != 0);
            if !was && is { out(KeyEvent { code: MODS[b], pressed: true }); }
        }
        for &k in keys[..l.key_count].iter().filter(|&&k| k > 3) {
            if !self.keys.contains(&k) { if let Some(c) = usage_to_set1(k) { out(KeyEvent { code: c, pressed: true }); } }
        }
        self.mods = mods;
        self.keys = keys;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// Descritor de teclado de boot (USB HID 1.11, apêndice B.1).
    const BOOT_DESC: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01,
        0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01,
        0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06,
        0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
    ];

    fn run(k: &mut Keyboard, r: &[u8]) -> Vec<KeyEvent> { let mut v = Vec::new(); k.feed(r, |e| v.push(e)).unwrap(); v }
    fn ev(code: u16, pressed: bool) -> KeyEvent { KeyEvent { code, pressed } }

    #[test]
    fn the_standard_boot_descriptor_gives_the_boot_layout() {
        assert_eq!(parse_descriptor(BOOT_DESC), Ok(Layout { report_id: 0, mod_byte: 0, key_byte: 2, key_count: 6 }));
    }

    #[test]
    fn a_descriptor_with_report_id_and_a_padding_field_is_located_correctly() {
        // Report ID 1: modificadores (8 bits), 1 byte de padding, 6 teclas; Report ID 2 (outro) vem antes e não atrapalha
        let d = [
            0x05, 0x01, 0x09, 0x06, 0xA1, 0x01,
            0x85, 0x02, 0x75, 0x08, 0x95, 0x04, 0x81, 0x01,
            0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
            0x75, 0x08, 0x95, 0x01, 0x81, 0x01,
            0x75, 0x08, 0x95, 0x06, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
        ];
        assert_eq!(parse_descriptor(&d), Ok(Layout { report_id: 1, mod_byte: 0, key_byte: 2, key_count: 6 }));
        let mut k = Keyboard::new(parse_descriptor(&d).unwrap());
        assert_eq!(run(&mut k, &[1, 0, 0, 0x04, 0, 0, 0, 0, 0]), std::vec![ev(0x1E, true)]);
        assert_eq!(k.feed(&[2, 0, 0, 0, 0, 0, 0, 0], |_| {}), Err(Error::BadReport), "relatório de outro id");
    }

    #[test]
    fn descriptors_without_a_keyboard_or_cut_short_are_errors() {
        assert_eq!(parse_descriptor(&[]), Err(Error::NoKeyboard));
        assert_eq!(parse_descriptor(&[0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0xC0]), Err(Error::NoKeyboard));
        assert_eq!(parse_descriptor(&[0x05]), Err(Error::Truncated));
    }

    #[test]
    fn press_and_release_produce_set1_events_in_the_right_order() {
        let mut k = Keyboard::boot_protocol();
        assert_eq!(run(&mut k, &[0, 0, 0x04, 0, 0, 0, 0, 0]), std::vec![ev(0x1E, true)]);
        assert_eq!(run(&mut k, &[0, 0, 0x04, 0, 0, 0, 0, 0]), std::vec![], "repetição do mesmo relatório não gera eventos");
        assert_eq!(run(&mut k, &[0x02, 0, 0x04, 0x05, 0, 0, 0, 0]), std::vec![ev(0x2A, true), ev(0x30, true)], "Shift + B");
        assert_eq!(run(&mut k, &[0, 0, 0x05, 0, 0, 0, 0, 0]), std::vec![ev(0x2A, false), ev(0x1E, false)], "soltar vem antes de pressionar");
    }

    #[test]
    fn rollover_error_reports_change_nothing() {
        let mut k = Keyboard::boot_protocol();
        run(&mut k, &[0, 0, 0x04, 0, 0, 0, 0, 0]);
        assert_eq!(run(&mut k, &[0, 0, 1, 1, 1, 1, 1, 1]), std::vec![]);
        assert_eq!(run(&mut k, &[0, 0, 0, 0, 0, 0, 0, 0]), std::vec![ev(0x1E, false)], "a tecla A continua considerada pressionada");
    }

    #[test]
    fn extended_keys_carry_the_e0_flag_and_right_modifiers_too() {
        let mut k = Keyboard::boot_protocol();
        assert_eq!(run(&mut k, &[0x10, 0, 0x52, 0, 0, 0, 0, 0]), std::vec![ev(0x11D, true), ev(0x148, true)], "RCtrl + Seta p/ cima");
        assert_eq!(usage_to_set1(0x28), Some(0x1C), "Enter");
        assert_eq!(usage_to_set1(0x2A), Some(0x0E), "Backspace");
        assert_eq!(usage_to_set1(0x29), Some(0x01), "Esc");
        assert_eq!(usage_to_set1(0x1E), Some(0x02), "1");
        assert_eq!(usage_to_set1(0x27), Some(0x0B), "0");
        assert_eq!(usage_to_set1(0x44), Some(0x57), "F11");
        assert_eq!(usage_to_set1(0x65), None, "uso sem tecla mapeada");
    }

    #[test]
    fn every_letter_matches_the_physical_qwerty_scancodes() {
        // fileiras do teclado QWERTY em set 1: q..p = 0x10.., a..l = 0x1E.., z..m = 0x2C..
        let row = |s: &str, base: u16| for (i, ch) in s.chars().enumerate() {
            let usage = 0x04 + (ch as u8 - b'a');
            assert_eq!(usage_to_set1(usage), Some(base + i as u16), "{ch}");
        };
        row("qwertyuiop", 0x10);
        row("asdfghjkl", 0x1E);
        row("zxcvbnm", 0x2C);
    }

    #[test]
    fn short_reports_are_rejected_not_read_out_of_bounds() {
        let mut k = Keyboard::boot_protocol();
        assert_eq!(k.feed(&[0, 0, 0x04], |_| {}), Err(Error::BadReport));
    }
}
