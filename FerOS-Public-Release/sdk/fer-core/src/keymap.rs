//! Teclado: scancodes set 1 -> teclas (layout US; sem ABNT2 nesta fase).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Enter,
    Escape,
    Tab,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Default)]
pub struct KeyMap {
    shift: bool,
    caps: bool,
}

const PLAIN: &[u8] = b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 \0";
const SHIFTED: &[u8] = b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 \0";

impl KeyMap {
    pub const fn new() -> Self { Self { shift: false, caps: false } }

    /// Processa um evento de tecla e devolve a tecla logica quando ha uma (so ao pressionar).
    pub fn feed(&mut self, code: u16, pressed: bool) -> Option<Key> {
        match code {
            0x2A | 0x36 => { self.shift = pressed; return None; }
            0x3A => { if pressed { self.caps = !self.caps; } return None; }
            _ => {}
        }
        if !pressed { return None; }
        match code {
            0x148 => return Some(Key::Up),
            0x150 => return Some(Key::Down),
            0x14B => return Some(Key::Left),
            0x14D => return Some(Key::Right),
            0x11C => return Some(Key::Enter), // Enter do teclado numerico
            c if c >= 0x40 => return None,
            _ => {}
        }
        let c = code as usize;
        let plain = PLAIN.get(c).copied().unwrap_or(0);
        let upper = if plain.is_ascii_lowercase() { self.shift ^ self.caps } else { self.shift };
        let b = if upper { SHIFTED.get(c).copied().unwrap_or(0) } else { plain };
        match b {
            0 => None,
            0x1b => Some(Key::Escape),
            0x08 => Some(Key::Backspace),
            b'\t' => Some(Key::Tab),
            b'\n' => Some(Key::Enter),
            b => Some(Key::Char(b as char)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn type_codes(k: &mut KeyMap, codes: &[(u16, bool)]) -> alloc::vec::Vec<Key> {
        codes.iter().filter_map(|&(c, p)| k.feed(c, p)).collect()
    }
    #[test]
    fn letters_digits_and_specials() {
        let mut k = KeyMap::new();
        assert_eq!(type_codes(&mut k, &[(0x1E, true), (0x1E, false), (0x02, true), (0x39, true)]), [Key::Char('a'), Key::Char('1'), Key::Char(' ')]);
        assert_eq!(type_codes(&mut k, &[(0x1C, true), (0x0E, true), (0x01, true), (0x0F, true)]), [Key::Enter, Key::Backspace, Key::Escape, Key::Tab]);
        assert_eq!(type_codes(&mut k, &[(0x148, true), (0x150, true), (0x14B, true), (0x14D, true)]), [Key::Up, Key::Down, Key::Left, Key::Right]);
    }
    #[test]
    fn shift_and_caps_lock_follow_the_us_layout() {
        let mut k = KeyMap::new();
        assert_eq!(type_codes(&mut k, &[(0x2A, true), (0x1E, true), (0x02, true), (0x2A, false), (0x1E, true)]), [Key::Char('A'), Key::Char('!'), Key::Char('a')]);
        // caps lock afeta letras, nao digitos; shift com caps volta a minuscula
        assert_eq!(type_codes(&mut k, &[(0x3A, true), (0x3A, false), (0x1E, true), (0x02, true), (0x36, true), (0x1E, true), (0x36, false), (0x3A, true), (0x1E, true)]),
            [Key::Char('A'), Key::Char('1'), Key::Char('a'), Key::Char('a')]);
    }
    #[test]
    fn releases_unknown_and_out_of_range_codes_are_ignored() {
        let mut k = KeyMap::new();
        for c in [0x1E, 0x40, 0x7F, 0x100, 0x1FF, 0xFFFF, 0x3B /* F1 */, 0x1D /* ctrl */, 0x38 /* alt */] {
            assert_eq!(k.feed(c, false), None, "soltar {c:#x}");
        }
        for c in [0x40, 0x7F, 0x100, 0x1FF, 0xFFFF, 0x3B, 0x1D, 0x38] { assert_eq!(k.feed(c, true), None, "pressionar {c:#x}"); }
    }
    #[test]
    fn every_printable_code_maps_to_ascii() {
        let mut k = KeyMap::new();
        let mut n = 0;
        for c in 1..0x40u16 { if let Some(Key::Char(ch)) = k.feed(c, true) { assert!(ch.is_ascii_graphic() || ch == ' '); n += 1; } }
        assert_eq!(n, 49, "12 + 12 + 12 + 11 teclas de caractere, mais * do teclado numerico e espaco");
    }
}
