//! C21: protocolo entre a interface e o `acpi-svc` (bateria e botões físicos em processo próprio). Mensagens pequenas;
//! o kernel carimba o remetente.

/// serviço → interface: bateria. `[percentual, flags]` (bit 0 = carregando/na tomada, bit 1 = leitura confiável).
pub const K_BATTERY: u16 = 0xA1C0;
/// serviço → interface: botão apertado. `[código]`: 0 energia, 1 volume +, 2 volume −.
pub const K_BUTTON: u16 = 0xA1C1;
/// serviço → interface: resposta ao `K_PREPARE_S5`. `[achou, SLP_TYPa, SLP_TYPb]`.
pub const K_S5: u16 = 0xA1C2;
/// serviço → interface: uma linha de estado (texto UTF-8, até 64 bytes) para o log.
pub const K_STATUS: u16 = 0xA1C3;
/// interface → serviço: vai desligar; avalie `\_S5_` e `\_PTS(5)`.
pub const K_PREPARE_S5: u16 = 0xA1D0;
/// interface → serviço: SÓ no teste de auto-recuperação (`fer.test.crash=acpi`): caia de propósito.
pub const K_CRASH_TEST: u16 = 0xA1DF;

pub const BUTTON_POWER: u8 = 0;
pub const BUTTON_VOL_UP: u8 = 1;
pub const BUTTON_VOL_DOWN: u8 = 2;

/// `[percentual, flags]` → `Some((percentual, carregando))` (ou `None` sem leitura confiável).
pub fn decode_battery(p: &[u8]) -> Option<(u8, bool)> {
    if p.len() < 2 || p[1] & 2 == 0 { return None; }
    Some((p[0].min(100), p[1] & 1 != 0))
}
pub fn encode_battery(v: Option<(u8, bool)>) -> [u8; 2] {
    match v { Some((pct, ch)) => [pct.min(100), 2 | ch as u8], None => [0, 0] }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn battery_roundtrip() {
        for v in [None, Some((0, false)), Some((57, true)), Some((100, false))] { assert_eq!(decode_battery(&encode_battery(v)), v); }
        assert_eq!(decode_battery(&[200, 3]), Some((100, true)));
        assert_eq!(decode_battery(&[]), None);
    }
}
