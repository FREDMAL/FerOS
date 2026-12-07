//! Mensagens do Media Kit nas portas do kernel (código i32 + até 32 bytes). Os dados de mídia nunca passam por aqui:
//! só cabeçalhos de buffer e comandos.
use crate::buffer::{BufferHeader, HEADER_BYTES};

pub const M_BUFFER: i32 = 0x4D4B_0001;
pub const M_RECYCLE: i32 = 0x4D4B_0002;
pub const M_START: i32 = 0x4D4B_0003;
pub const M_STOP: i32 = 0x4D4B_0004;
pub const M_SEEK: i32 = 0x4D4B_0005;
pub const M_TIME_SOURCE: i32 = 0x4D4B_0006;
pub const M_LATENCY: i32 = 0x4D4B_0007;
pub const M_QUIT: i32 = 0x4D4B_0008;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    Buffer(BufferHeader),
    Recycle(BufferHeader),
    /// Começa no tempo de apresentação `perf`.
    Start { perf: i64 },
    Stop { perf: i64 },
    /// Pula para `to` (descarta o que estava na fila).
    Seek { to: i64 },
    /// Use a fonte de tempo `id` do kernel.
    TimeSource(i32),
    /// A latência a jusante mudou para `us`.
    Latency(u64),
    Quit,
}

impl Msg {
    pub fn code(&self) -> i32 {
        match self { Msg::Buffer(_) => M_BUFFER, Msg::Recycle(_) => M_RECYCLE, Msg::Start { .. } => M_START, Msg::Stop { .. } => M_STOP,
            Msg::Seek { .. } => M_SEEK, Msg::TimeSource(_) => M_TIME_SOURCE, Msg::Latency(_) => M_LATENCY, Msg::Quit => M_QUIT }
    }
    /// (código, bytes, tamanho usado).
    pub fn encode(&self) -> (i32, [u8; 32], usize) {
        let mut b = [0u8; 32];
        let n = match *self {
            Msg::Buffer(h) | Msg::Recycle(h) => { b[..HEADER_BYTES].copy_from_slice(&h.encode()); HEADER_BYTES }
            Msg::Start { perf: v } | Msg::Stop { perf: v } | Msg::Seek { to: v } => { b[..8].copy_from_slice(&v.to_le_bytes()); 8 }
            Msg::TimeSource(id) => { b[..4].copy_from_slice(&id.to_le_bytes()); 4 }
            Msg::Latency(us) => { b[..8].copy_from_slice(&us.to_le_bytes()); 8 }
            Msg::Quit => 0,
        };
        (self.code(), b, n)
    }
    pub fn decode(code: i32, p: &[u8]) -> Option<Msg> {
        let i64_at = || p.get(..8).map(|x| i64::from_le_bytes(x.try_into().unwrap()));
        Some(match code {
            M_BUFFER => Msg::Buffer(BufferHeader::decode(p)?),
            M_RECYCLE => Msg::Recycle(BufferHeader::decode(p)?),
            M_START => Msg::Start { perf: i64_at()? },
            M_STOP => Msg::Stop { perf: i64_at()? },
            M_SEEK => Msg::Seek { to: i64_at()? },
            M_TIME_SOURCE => Msg::TimeSource(i32::from_le_bytes(p.get(..4)?.try_into().ok()?)),
            M_LATENCY => Msg::Latency(i64_at()? as u64),
            M_QUIT => Msg::Quit,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips() {
        let h = BufferHeader { area: 3, id: 5, gen: 8, size: 4096, start_time: 1_234_567, flags: 1 };
        for m in [Msg::Buffer(h), Msg::Recycle(h), Msg::Start { perf: -5 }, Msg::Stop { perf: 9 }, Msg::Seek { to: 77 }, Msg::TimeSource(42), Msg::Latency(15_000), Msg::Quit] {
            let (c, b, n) = m.encode();
            assert_eq!(Msg::decode(c, &b[..n]), Some(m));
        }
        assert_eq!(Msg::decode(0x1234, &[]), None);
        assert_eq!(Msg::decode(M_BUFFER, &[0; 4]), None, "curto demais");
    }
}
