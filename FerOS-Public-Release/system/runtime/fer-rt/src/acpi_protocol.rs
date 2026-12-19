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
/// C25: serviço → interface: detalhe da bateria (`BatteryDetail::encode`, 36 bytes), a cada leitura nova e a cada 10 s.
pub const K_BATTERY_INFO: u16 = 0xA1C4;
/// C25: serviço → interface: `modelo\tfabricante\tquímica` (texto até 64 bytes; vazio = não informado).
pub const K_BATTERY_NAME: u16 = 0xA1C5;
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

/// C25: tudo o que as Configurações → Bateria e o testador do Monitor mostram. Capacidades já em mWh (o serviço converte
/// as baterias que falam em mAh pela tensão de projeto).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatteryDetail {
    pub pct: u8,
    /// 0 descarregando, 1 carregando, 2 carregada, 3 na tomada sem carregar.
    pub state: u8,
    pub ac: Option<bool>,
    pub critical: bool,
    pub count: u8,
    /// Minutos até esgotar (descarregando) ou até encher (carregando).
    pub minutes: Option<u32>,
    pub volt_mv: u32,
    /// Potência que sai (descarregando) ou entra (carregando), em mW.
    pub power_mw: Option<u32>,
    pub remaining_mwh: u32,
    pub full_mwh: u32,
    /// 0 = o firmware não informa (a saúde fica desconhecida).
    pub design_mwh: u32,
    pub design_mv: u32,
    pub cycles: Option<u32>,
}

impl BatteryDetail {
    pub const LEN: usize = 36;
    pub fn health_pct(&self) -> Option<u32> {
        if self.design_mwh == 0 || self.full_mwh == 0 { return None; }
        Some(((self.full_mwh as u64 * 100 + self.design_mwh as u64 / 2) / self.design_mwh as u64).min(120) as u32)
    }
    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut w = [0u8; Self::LEN];
        w[0] = self.pct.min(100);
        w[1] = self.state.min(3);
        w[2] = self.ac.is_some() as u8 | (self.ac == Some(true)) as u8 * 2 | self.critical as u8 * 4 | self.minutes.is_some() as u8 * 8
            | self.power_mw.is_some() as u8 * 16 | self.cycles.is_some() as u8 * 32;
        w[3] = self.count;
        for (k, v) in [self.minutes.unwrap_or(0), self.volt_mv, self.power_mw.unwrap_or(0), self.remaining_mwh, self.full_mwh, self.design_mwh, self.design_mv, self.cycles.unwrap_or(0)].iter().enumerate() {
            w[4 + k * 4..8 + k * 4].copy_from_slice(&v.to_le_bytes());
        }
        w
    }
    pub fn decode(p: &[u8]) -> Option<BatteryDetail> {
        if p.len() < Self::LEN { return None; }
        let u = |k: usize| u32::from_le_bytes([p[4 + k * 4], p[5 + k * 4], p[6 + k * 4], p[7 + k * 4]]);
        let f = p[2];
        Some(BatteryDetail { pct: p[0].min(100), state: p[1].min(3), ac: (f & 1 != 0).then_some(f & 2 != 0), critical: f & 4 != 0, count: p[3],
            minutes: (f & 8 != 0).then_some(u(0)), volt_mv: u(1), power_mw: (f & 16 != 0).then_some(u(2)), remaining_mwh: u(3), full_mwh: u(4),
            design_mwh: u(5), design_mv: u(6), cycles: (f & 32 != 0).then_some(u(7)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c25_detalhe_da_bateria_ida_e_volta() {
        let d = BatteryDetail { pct: 87, state: 0, ac: Some(false), critical: false, count: 1, minutes: Some(212), volt_mv: 7_912, power_mw: Some(5_240),
            remaining_mwh: 21_900, full_mwh: 25_300, design_mwh: 27_500, design_mv: 7_660, cycles: Some(142) };
        assert_eq!(BatteryDetail::decode(&d.encode()), Some(d));
        assert_eq!(d.health_pct(), Some(92));
        let e = BatteryDetail { ac: None, minutes: None, power_mw: None, cycles: None, design_mwh: 0, ..d };
        assert_eq!(BatteryDetail::decode(&e.encode()), Some(e));
        assert_eq!(e.health_pct(), None);
        assert_eq!(BatteryDetail::decode(&[0; 10]), None);
    }

    #[test]
    fn battery_roundtrip() {
        for v in [None, Some((0, false)), Some((57, true)), Some((100, false))] { assert_eq!(decode_battery(&encode_battery(v)), v); }
        assert_eq!(decode_battery(&[200, 3]), Some((100, true)));
        assert_eq!(decode_battery(&[]), None);
    }
}
