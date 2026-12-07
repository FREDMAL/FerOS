//! Grupos de buffers (`BBufferGroup`): N buffers de tamanho fixo dentro de uma Área do kernel. Pela porta só passa o
//! cabeçalho ([`BufferHeader`]: índice, geração, tamanho, tempo de apresentação); os dados ficam na área, que o
//! consumidor clona. A **geração** invalida devoluções velhas (depois de um seek/flush, um "recycle" atrasado não
//! devolve um buffer que já foi reutilizado).

pub const MAX_BUFFERS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufState { Free, Producer, InFlight, Consumer }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupStats { pub requested: u64, pub sent: u64, pub recycled: u64, pub stale: u64, pub starved: u64 }

#[derive(Clone, Debug)]
pub struct BufferGroup {
    n: usize,
    size: u32,
    area: i32,
    state: [BufState; MAX_BUFFERS],
    gen: [u32; MAX_BUFFERS],
    pub stats: GroupStats,
}

/// Cabeçalho que viaja pela porta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BufferHeader {
    /// Área do grupo (para o consumidor clonar).
    pub area: i32,
    pub id: u16,
    pub gen: u32,
    pub size: u32,
    /// Tempo de apresentação (µs no relógio de mídia).
    pub start_time: i64,
    pub flags: u32,
}

pub const HEADER_BYTES: usize = 26;
/// Flag: quadro-chave (seguro para começar a mostrar depois de um seek).
pub const F_KEY: u32 = 1;
/// Flag: último buffer do fluxo.
pub const F_END: u32 = 2;

impl BufferHeader {
    pub fn encode(&self) -> [u8; HEADER_BYTES] {
        let mut b = [0u8; HEADER_BYTES];
        b[0..4].copy_from_slice(&self.area.to_le_bytes());
        b[4..6].copy_from_slice(&self.id.to_le_bytes());
        b[6..10].copy_from_slice(&self.gen.to_le_bytes());
        b[10..14].copy_from_slice(&self.size.to_le_bytes());
        b[14..22].copy_from_slice(&self.start_time.to_le_bytes());
        b[22..26].copy_from_slice(&self.flags.to_le_bytes());
        b
    }
    pub fn decode(b: &[u8]) -> Option<BufferHeader> {
        if b.len() < HEADER_BYTES { return None; }
        let r32 = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        Some(BufferHeader {
            area: r32(0) as i32, id: u16::from_le_bytes([b[4], b[5]]), gen: r32(6), size: r32(10),
            start_time: i64::from_le_bytes(b[14..22].try_into().unwrap()), flags: r32(22),
        })
    }
}

impl BufferGroup {
    /// `n` buffers de `size` bytes na área `area` (o chamador criou a área com `n * size` bytes).
    pub fn new(area: i32, n: usize, size: u32) -> BufferGroup {
        BufferGroup { n: n.min(MAX_BUFFERS), size, area, state: [BufState::Free; MAX_BUFFERS], gen: [1; MAX_BUFFERS], stats: GroupStats::default() }
    }
    pub fn count(&self) -> usize { self.n }
    pub fn size(&self) -> u32 { self.size }
    pub fn area(&self) -> i32 { self.area }
    pub fn offset(&self, id: u16) -> usize { id as usize * self.size as usize }
    pub fn state(&self, id: u16) -> Option<BufState> { if (id as usize) < self.n { Some(self.state[id as usize]) } else { None } }
    pub fn free_count(&self) -> usize { self.state[..self.n].iter().filter(|s| **s == BufState::Free).count() }

    /// `RequestBuffer`: um buffer livre para o produtor encher.
    pub fn request(&mut self) -> Option<BufferHeader> {
        let Some(i) = self.state[..self.n].iter().position(|s| *s == BufState::Free) else { self.stats.starved += 1; return None };
        self.state[i] = BufState::Producer;
        self.stats.requested += 1;
        Some(BufferHeader { area: self.area, id: i as u16, gen: self.gen[i], size: self.size, start_time: 0, flags: 0 })
    }

    fn valid(&self, h: &BufferHeader) -> bool { (h.id as usize) < self.n && self.gen[h.id as usize] == h.gen && h.area == self.area }

    /// `SendBuffer`: o produtor entregou o buffer a jusante.
    pub fn sent(&mut self, h: &BufferHeader) -> bool {
        if !self.valid(h) || self.state[h.id as usize] != BufState::Producer { return false; }
        self.state[h.id as usize] = BufState::InFlight;
        self.stats.sent += 1;
        true
    }

    /// O consumidor recebeu (passa a ser dele até devolver).
    pub fn received(&mut self, h: &BufferHeader) -> bool {
        if !self.valid(h) || self.state[h.id as usize] != BufState::InFlight { return false; }
        self.state[h.id as usize] = BufState::Consumer;
        true
    }

    /// `Recycle`: volta a ficar livre. Devolução com geração velha é ignorada (e contada).
    pub fn recycle(&mut self, h: &BufferHeader) -> bool {
        if !self.valid(h) || self.state[h.id as usize] == BufState::Free { self.stats.stale += 1; return false; }
        let i = h.id as usize;
        self.state[i] = BufState::Free;
        self.gen[i] = self.gen[i].wrapping_add(1).max(1);
        self.stats.recycled += 1;
        true
    }

    /// Seek/flush: tudo o que estava em trânsito ou no consumidor volta; as gerações avançam (devoluções antigas viram
    /// "velhas"). Os que o produtor tem na mão continuam dele. Devolve quantos voltaram.
    pub fn reclaim_in_flight(&mut self) -> usize {
        let mut k = 0;
        for i in 0..self.n {
            if matches!(self.state[i], BufState::InFlight | BufState::Consumer) {
                self.state[i] = BufState::Free;
                self.gen[i] = self.gen[i].wrapping_add(1).max(1);
                k += 1;
            }
        }
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_and_stale_recycles() {
        let mut g = BufferGroup::new(7, 3, 4096);
        let a = g.request().unwrap();
        let b = g.request().unwrap();
        let _c = g.request().unwrap();
        assert!(g.request().is_none());
        assert_eq!(g.stats.starved, 1);
        assert!(g.sent(&a) && g.received(&a));
        assert!(!g.sent(&a), "nao manda duas vezes");
        assert!(g.recycle(&a));
        assert!(!g.recycle(&a), "devolucao dupla e velha");
        let a2 = g.request().unwrap();
        assert_eq!(a2.id, a.id);
        assert_ne!(a2.gen, a.gen);
        assert!(!g.recycle(&a), "a geracao antiga nao devolve o buffer reutilizado");
        assert!(g.sent(&b));
        assert_eq!(g.reclaim_in_flight(), 1);
        assert!(!g.recycle(&b), "depois do flush a devolucao atrasada e ignorada");
        assert_eq!(g.offset(2), 8192);
        let h = BufferHeader { area: 7, id: 2, gen: 9, size: 100, start_time: -33_333, flags: F_KEY };
        assert_eq!(BufferHeader::decode(&h.encode()), Some(h));
        assert_eq!(g.state(1), Some(BufState::Free));
    }
}
