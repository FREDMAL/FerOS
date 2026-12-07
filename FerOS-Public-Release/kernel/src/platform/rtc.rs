//! Relogio de parede: decodifica os registradores do RTC CMOS (MC146818) para segundos Unix.
//! A parte pura e testada no host; so `hw::read` toca nas portas 0x70/0x71.

/// Registradores crus lidos do CMOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RtcRaw {
    pub sec: u8,
    pub min: u8,
    pub hour: u8,
    pub day: u8,
    pub month: u8,
    pub year: u8,
    /// Registrador 0x32 (seculo, nem toda placa implementa); 0 = desconhecido.
    pub century: u8,
    /// Registrador B: bit1 = 24 h, bit2 = binario (senao BCD).
    pub reg_b: u8,
}

fn bcd(v: u8) -> Option<u8> {
    let (hi, lo) = (v >> 4, v & 0xF);
    if hi > 9 || lo > 9 { None } else { Some(hi * 10 + lo) }
}

/// Dias desde 1970-01-01 para uma data civil (algoritmo de Howard Hinnant).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Segundos Unix (o RTC e tratado como UTC), ou `None` se algum campo for invalido.
pub fn to_unix(r: &RtcRaw) -> Option<u64> {
    let binary = r.reg_b & 4 != 0;
    let dec = |v: u8| if binary { Some(v) } else { bcd(v) };
    let pm = r.reg_b & 2 == 0 && r.hour & 0x80 != 0;
    let hour_raw = if r.reg_b & 2 == 0 { r.hour & 0x7F } else { r.hour };
    let (sec, min, mut hour) = (dec(r.sec)?, dec(r.min)?, dec(hour_raw)?);
    let (day, month, yy) = (dec(r.day)?, dec(r.month)?, dec(r.year)?);
    if r.reg_b & 2 == 0 {
        if !(1..=12).contains(&hour) { return None; }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    let century = match r.century {
        0 => 20,
        c => { let c = dec(c)?; if (19..=21).contains(&c) { c } else { 20 } }
    };
    let year = century as i64 * 100 + yy as i64;
    if sec > 59 || min > 59 || hour > 23 || !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month as u32) { return None; }
    let secs = days_from_civil(year, month as u32, day as u32) * 86_400 + hour as i64 * 3600 + min as i64 * 60 + sec as i64;
    u64::try_from(secs).ok()
}

fn days_in_month(y: i64, m: u32) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
    }
}

#[cfg(all(target_os = "none", not(test)))]
pub mod hw {
    use super::RtcRaw;
    use crate::arch::x86_64::cpu::{inb, outb};
    unsafe fn reg(i: u8) -> u8 { unsafe { outb(0x70, i); inb(0x71) }}
    unsafe fn once() -> RtcRaw { unsafe {
        RtcRaw { sec: reg(0), min: reg(2), hour: reg(4), day: reg(7), month: reg(8), year: reg(9), century: reg(0x32), reg_b: reg(0x0B) }
    }}
    /// Le o RTC evitando a janela de atualizacao: repete ate duas leituras iguais.
    pub unsafe fn read() -> Option<RtcRaw> { unsafe {
        for _ in 0..8 {
            let mut spins = 0u32;
            while reg(0x0A) & 0x80 != 0 { spins += 1; if spins > 100_000 { return None; } }
            let (a, b) = (once(), once());
            if a == b { return Some(a); }
        }
        None
    }}
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    const BIN24: u8 = 0b110; // 24 h, binario
    const BCD24: u8 = 0b010; // 24 h, BCD
    const BCD12: u8 = 0b000; // 12 h, BCD

    #[test]
    fn known_instants() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2024, 2, 29), 19_782);
        // 2026-11-04 12:30:15 UTC
        let r = RtcRaw { sec: 15, min: 30, hour: 12, day: 4, month: 11, year: 26, century: 0, reg_b: BIN24 };
        assert_eq!(to_unix(&r), Some(1_793_795_415));
    }

    #[test]
    fn bcd_and_binary_agree() {
        let bin = RtcRaw { sec: 59, min: 59, hour: 23, day: 31, month: 12, year: 99, century: 19, reg_b: BIN24 };
        let bcd = RtcRaw { sec: 0x59, min: 0x59, hour: 0x23, day: 0x31, month: 0x12, year: 0x99, century: 0x19, reg_b: BCD24 };
        assert_eq!(to_unix(&bin), to_unix(&bcd));
        assert_eq!(to_unix(&bin), Some(946_684_799)); // 1999-12-31 23:59:59
    }

    #[test]
    fn twelve_hour_mode_with_pm_bit() {
        let base = RtcRaw { sec: 0, min: 0, hour: 0x12, day: 1, month: 1, year: 0x25, century: 0, reg_b: BCD12 };
        let midnight = to_unix(&RtcRaw { day: 1, ..base }).unwrap();     // 12 AM
        let noon = to_unix(&RtcRaw { hour: 0x12 | 0x80, ..base }).unwrap(); // 12 PM
        let one_pm = to_unix(&RtcRaw { hour: 0x01 | 0x80, ..base }).unwrap();
        assert_eq!(noon - midnight, 12 * 3600);
        assert_eq!(one_pm - midnight, 13 * 3600);
        assert_eq!(to_unix(&RtcRaw { hour: 0x00, ..base }), None, "hora 0 nao existe em 12 h");
    }

    #[test]
    fn rejects_garbage_registers() {
        let ok = RtcRaw { sec: 1, min: 2, hour: 3, day: 4, month: 5, year: 26, century: 0, reg_b: BIN24 };
        assert!(to_unix(&ok).is_some());
        for bad in [
            RtcRaw { sec: 60, ..ok }, RtcRaw { min: 60, ..ok }, RtcRaw { hour: 24, ..ok },
            RtcRaw { month: 0, ..ok }, RtcRaw { month: 13, ..ok }, RtcRaw { day: 0, ..ok }, RtcRaw { day: 32, ..ok },
            RtcRaw { month: 2, day: 30, ..ok }, RtcRaw { month: 4, day: 31, ..ok },
            RtcRaw { sec: 0xAA, reg_b: BCD24, ..ok }, RtcRaw { sec: 0x6A, reg_b: BCD24, ..ok },
        ] { assert_eq!(to_unix(&bad), None, "{bad:?}"); }
        assert!(to_unix(&RtcRaw { month: 2, day: 29, year: 24, ..ok }).is_some(), "2024 e bissexto");
        assert_eq!(to_unix(&RtcRaw { month: 2, day: 29, year: 25, ..ok }), None, "2025 nao e");
        assert!(to_unix(&RtcRaw { month: 2, day: 29, year: 0, century: 20, ..ok }).is_some(), "2000 e bissexto");
        assert_eq!(to_unix(&RtcRaw { month: 2, day: 29, year: 0, century: 21, ..ok }), None, "2100 nao e");
        // seculo absurdo no registrador 0x32 e ignorado (assume 20xx)
        assert_eq!(to_unix(&RtcRaw { century: 99, ..ok }), to_unix(&RtcRaw { century: 0, ..ok }));
    }
}
