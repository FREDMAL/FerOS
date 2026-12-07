//! Formatos de mídia (`media_format`) e a negociação entre a saída de um nó e a entrada do próximo. Campos zero são
//! "qualquer um" (curinga): a negociação preenche com o lado que especificou; valores conflitantes recusam.

pub const LAYOUT_ANY: u8 = 0;
pub const LAYOUT_NV12: u8 = 1;
pub const LAYOUT_XRGB: u8 = 2;
pub const LAYOUT_I420: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaFormat {
    Wildcard,
    RawVideo { width: u32, height: u32, layout: u8, fps_milli: u32 },
    RawAudio { rate: u32, channels: u8, sample_bytes: u8 },
    /// Fluxo comprimido (`codec` = FourCC).
    Encoded { codec: u32 },
}

fn pick<T: PartialEq + Copy + Default>(a: T, b: T) -> Option<T> {
    let z = T::default();
    if a == z { Some(b) } else if b == z || a == b { Some(a) } else { None }
}

/// Formato combinado, ou `None` se incompatível.
pub fn negotiate(offer: MediaFormat, accept: MediaFormat) -> Option<MediaFormat> {
    use MediaFormat::*;
    match (offer, accept) {
        (Wildcard, x) | (x, Wildcard) => Some(x),
        (RawVideo { width: w1, height: h1, layout: l1, fps_milli: f1 }, RawVideo { width: w2, height: h2, layout: l2, fps_milli: f2 }) =>
            Some(RawVideo { width: pick(w1, w2)?, height: pick(h1, h2)?, layout: pick(l1, l2)?, fps_milli: pick(f1, f2)? }),
        (RawAudio { rate: r1, channels: c1, sample_bytes: s1 }, RawAudio { rate: r2, channels: c2, sample_bytes: s2 }) =>
            Some(RawAudio { rate: pick(r1, r2)?, channels: pick(c1, c2)?, sample_bytes: pick(s1, s2)? }),
        (Encoded { codec: a }, Encoded { codec: b }) => Some(Encoded { codec: pick(a, b)? }),
        _ => None,
    }
}

pub const fn fourcc(s: &[u8; 4]) -> u32 { u32::from_le_bytes(*s) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_fill_and_conflicts_refuse() {
        let dec = MediaFormat::RawVideo { width: 1920, height: 1080, layout: LAYOUT_NV12, fps_milli: 0 };
        let out = MediaFormat::RawVideo { width: 0, height: 0, layout: LAYOUT_NV12, fps_milli: 30_000 };
        assert_eq!(negotiate(dec, out), Some(MediaFormat::RawVideo { width: 1920, height: 1080, layout: LAYOUT_NV12, fps_milli: 30_000 }));
        assert_eq!(negotiate(dec, MediaFormat::RawVideo { width: 0, height: 0, layout: LAYOUT_XRGB, fps_milli: 0 }), None);
        assert_eq!(negotiate(dec, MediaFormat::RawAudio { rate: 48_000, channels: 2, sample_bytes: 2 }), None);
        assert_eq!(negotiate(MediaFormat::Wildcard, dec), Some(dec));
        assert_eq!(negotiate(MediaFormat::Encoded { codec: fourcc(b"avc1") }, MediaFormat::Encoded { codec: 0 }), Some(MediaFormat::Encoded { codec: fourcc(b"avc1") }));
    }
}
