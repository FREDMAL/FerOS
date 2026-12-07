//! CRC-32 IEEE (o mesmo do GPT e do NextFS).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 { crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1))); }
    }
    !crc
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_value() { assert_eq!(super::crc32(b"123456789"), 0xCBF4_3926); }
}
