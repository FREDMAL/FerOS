//! Perfil de cada fluxo **antes** de decodificar: é o que decide GPU ou CPU ([`crate::caps::route`]).
use crate::bits::{unescape, Bits};
use crate::caps::{Codec, StreamInfo};

/// H.264: do primeiro SPS (`avcC`).
pub fn h264(sps_nal: &[u8], width: u32, height: u32) -> StreamInfo {
    match crate::h264::parse_sps(&unescape(sps_nal)) {
        Ok(s) => StreamInfo {
            codec: Codec::H264, profile: s.profile_idc, bit_depth: s.bit_depth_luma.max(s.bit_depth_chroma), chroma_420: s.chroma_format_idc <= 1,
            width: if width > 0 { width } else { s.visible_size().0 }, height: if height > 0 { height } else { s.visible_size().1 }, interlaced: !s.frame_mbs_only,
        },
        Err(_) => StreamInfo { profile: 0, ..StreamInfo::simple(Codec::H264, width, height) },
    }
}

/// HEVC: do `hvcC` (MP4 `hvc1`/`hev1`, ou `CodecPrivate` do Matroska `V_MPEGH/ISO/HEVC`).
/// Byte 1: perfil (5 bits baixos); byte 16: `chroma_format_idc` (2 bits); byte 17: `bit_depth_luma_minus8` (3 bits).
pub fn hevc(hvcc: &[u8], width: u32, height: u32) -> StreamInfo {
    if hvcc.len() < 23 || hvcc[0] != 1 { return StreamInfo { profile: 0, ..StreamInfo::simple(Codec::Hevc, width, height) }; }
    let profile = hvcc[1] & 31;
    let chroma = hvcc[16] & 3;
    let depth = 8 + (hvcc[17] & 7);
    StreamInfo { codec: Codec::Hevc, profile, bit_depth: depth, chroma_420: chroma == 1, width, height, interlaced: false }
}

/// VP9: do cabeçalho não comprimido do primeiro quadro (perfil e, nos perfis 2/3, a profundidade).
pub fn vp9(frame: &[u8], width: u32, height: u32) -> StreamInfo {
    let mut s = StreamInfo::simple(Codec::Vp9, width, height);
    let mut b = Bits::new(frame);
    let ok = (|| -> Option<()> {
        if b.u(2).ok()? != 2 { return None; }
        let lo = b.u1().ok()? as u8;
        let hi = b.u1().ok()? as u8;
        s.profile = (hi << 1) | lo;
        if s.profile == 3 { b.u1().ok()?; }
        if b.u1().ok()? { return Some(()); } // show_existing_frame
        let key = !b.u1().ok()?;
        b.u1().ok()?; // show_frame
        b.u1().ok()?; // error_resilient
        if key {
            if b.u(24).ok()? != 0x49_83_42 { return None; }
            if s.profile >= 2 { s.bit_depth = if b.u1().ok()? { 12 } else { 10 }; }
            let cs = b.u(3).ok()?;
            if cs != 7 {
                b.u1().ok()?;
                if s.profile == 1 || s.profile == 3 { let ssx = b.u1().ok()?; let ssy = b.u1().ok()?; s.chroma_420 = ssx && ssy; }
            } else { s.chroma_420 = false; }
        }
        Some(())
    })();
    if ok.is_none() { s.profile = 0; }
    s
}

pub fn vp8(width: u32, height: u32) -> StreamInfo { StreamInfo::simple(Codec::Vp8, width, height) }
pub fn av1(width: u32, height: u32) -> StreamInfo { StreamInfo::simple(Codec::Av1, width, height) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hevc_and_vp9_profiles_come_from_their_headers() {
        let mut c = [0u8; 23];
        c[0] = 1; c[1] = 2; c[16] = 0xFC | 1; c[17] = 0xF8 | 2;
        let i = hevc(&c, 3840, 2160);
        assert_eq!((i.profile, i.bit_depth, i.chroma_420), (2, 10, true), "Main10 4:2:0");
        // VP9 perfil 0, quadro-chave: 10 | 0 0 | 0 | 0(key) 1 1 | sync | cs=1 (601) range 0
        let f = [0b1000_0011, 0b0100_1001, 0b1000_0011, 0b0100_0010, 0b0010_0000, 0, 0, 0];
        let v = vp9(&f, 640, 360);
        assert_eq!((v.profile, v.bit_depth, v.chroma_420), (0, 8, true));
        // perfil 2 (hi=1, lo=0) com 10 bits
        let f2 = [0b1001_0011, 0x49, 0x83, 0x42, 0b0001_0000, 0, 0, 0];
        let v2 = vp9(&f2, 640, 360);
        assert_eq!(v2.profile, 2);
        assert_eq!(v2.bit_depth, 10);
    }
}
