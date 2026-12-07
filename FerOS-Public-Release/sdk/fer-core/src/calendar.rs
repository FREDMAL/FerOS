//! Calendario em portugues: segundos Unix -> data/hora civil, e dobra de acentos para busca.
use alloc::{format, string::String};

pub const WEEKDAYS: [&str; 7] = ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"];
pub const WD_ABBR: [&str; 7] = ["DOM", "SEG", "TER", "QUA", "QUI", "SEX", "SÁB"];
pub const MONTHS: [&str; 12] = [
    "janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    /// 0 = domingo.
    pub wday: usize,
}

impl Civil {
    pub const EPOCH: Civil = Civil { year: 1970, month: 1, day: 1, hour: 0, min: 0, sec: 0, wday: 4 };
    pub fn hhmm(&self) -> String { format!("{:02}:{:02}", self.hour, self.min) }
    pub fn date_long(&self) -> String { format!("{} de {} de {}", self.day, MONTHS[(self.month as usize + 11) % 12], self.year) }
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

pub fn from_unix(secs: u64) -> Civil {
    let secs = secs.min(253_402_300_799); // ate 9999-12-31
    let (days, rem) = ((secs / 86_400) as i64, (secs % 86_400) as u32);
    let (year, month, day) = civil_from_days(days);
    Civil { year, month, day, hour: rem / 3600, min: rem % 3600 / 60, sec: rem % 60, wday: ((days + 4).rem_euclid(7)) as usize }
}

/// Minusculas e sem acentos (para a busca de apps).
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            o => o,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_dates() {
        assert_eq!(from_unix(0), Civil::EPOCH);
        let c = from_unix(1_793_795_415);
        assert_eq!((c.year, c.month, c.day, c.hour, c.min, c.sec, c.wday), (2026, 11, 4, 12, 30, 15, 3));
        assert_eq!(WEEKDAYS[c.wday], "quarta-feira");
        assert_eq!(c.hhmm(), "12:30");
        assert_eq!(c.date_long(), "4 de novembro de 2026");
        let leap = from_unix(951_782_400); // 2000-02-29
        assert_eq!((leap.year, leap.month, leap.day, leap.wday), (2000, 2, 29, 2));
        let end = from_unix(946_684_799); // 1999-12-31 23:59:59
        assert_eq!((end.year, end.month, end.day, end.hour, end.min, end.sec), (1999, 12, 31, 23, 59, 59));
        let _ = from_unix(u64::MAX); // nao pode dar panico
    }
    #[test]
    fn fold_removes_accents_and_case() {
        assert_eq!(fold("Relógio"), "relogio");
        assert_eq!(fold("Câmera"), "camera");
        assert_eq!(fold("CALENDÁRIO"), "calendario");
        assert_eq!(fold("Configuração"), "configuracao");
    }
}
