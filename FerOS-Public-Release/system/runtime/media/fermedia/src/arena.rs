//! C27.5: repartição de um pedaço de memória compartilhada em faixas (o `media-svc` guarda um destes por pedaço de 16 MiB).
//! Só contas de deslocamento, sem tocar na memória: testável no computador de desenvolvimento.
use alloc::vec::Vec;

/// Faixas livres `(início, bytes)`, em ordem e sem duas encostadas.
pub struct Ranges { free: Vec<(usize, usize)>, len: usize }

impl Ranges {
    pub fn new(len: usize) -> Ranges { Ranges { free: alloc::vec![(0, len)], len } }
    /// Quanto sobraria na faixa livre mais justa para `len` bytes (`None` = não cabe).
    pub fn best(&self, len: usize) -> Option<usize> { self.free.iter().filter(|f| f.1 >= len).map(|f| f.1 - len).min() }
    pub fn take(&mut self, len: usize) -> Option<usize> {
        let sobra = self.best(len)?;
        let i = self.free.iter().position(|f| f.1 >= len && f.1 - len == sobra)?;
        let off = self.free[i].0;
        if sobra == 0 { self.free.remove(i); } else { self.free[i] = (off + len, sobra); }
        Some(off)
    }
    /// Devolve uma faixa e a junta com as vizinhas. Fora do pedaço ou já livre: ignora (nunca dá a mesma memória a dois).
    pub fn put(&mut self, off: usize, len: usize) {
        if len == 0 || off + len > self.len || self.free.iter().any(|f| off < f.0 + f.1 && f.0 < off + len) { return; }
        let i = self.free.iter().position(|f| f.0 > off).unwrap_or(self.free.len());
        self.free.insert(i, (off, len));
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 { self.free[i].1 += self.free[i + 1].1; self.free.remove(i + 1); }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 { self.free[i - 1].1 += self.free[i].1; self.free.remove(i); }
    }
    pub fn livre(&self) -> usize { self.free.iter().map(|f| f.1).sum() }
    pub fn inteiro(&self) -> bool { self.free == [(0, self.len)] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faixas_nunca_se_sobrepoem_e_voltam_a_ser_uma_so() {
        let total = 16 << 20;
        let mut r = Ranges::new(total);
        let mut dados: Vec<(usize, usize)> = Vec::new();
        let mut x = 0x1234_5678u32;
        for _ in 0..20_000 {
            x ^= x << 13; x ^= x >> 17; x ^= x << 5;
            if x & 1 == 0 || dados.is_empty() {
                let len = ((x >> 8) as usize % 800 + 1) * 4096;
                if let Some(o) = r.take(len) {
                    assert!(o + len <= total && o % 4096 == 0);
                    assert!(dados.iter().all(|d| o + len <= d.0 || d.0 + d.1 <= o), "sobrepos");
                    dados.push((o, len));
                }
            } else { let d = dados.swap_remove((x >> 8) as usize % dados.len()); r.put(d.0, d.1); r.put(d.0, d.1); }
            assert_eq!(r.livre() + dados.iter().map(|d| d.1).sum::<usize>(), total);
        }
        for d in dados { r.put(d.0, d.1); }
        assert!(r.inteiro());
    }

    /// Um 1080p com 16 referências (o que pedia 58 pedaços) e depois um de outro tamanho cabem em poucos pedaços de 16 MiB.
    #[test]
    fn um_filme_com_16_referencias_cabe_em_poucos_pedacos() {
        let mut chunks: Vec<Ranges> = Vec::new();
        let get = |len: usize, c: &mut Vec<Ranges>| -> (usize, usize, usize) {
            let len = len.div_ceil(4096) * 4096;
            if let Some(i) = (0..c.len()).filter(|&i| c[i].best(len).is_some()).min_by_key(|&i| c[i].best(len).unwrap()) { return (i, c[i].take(len).unwrap(), len); }
            c.push(Ranges::new(16 << 20));
            let i = c.len() - 1;
            (i, c[i].take(len).unwrap(), len)
        };
        for (w, h) in [(1920u32, 1088u32), (1280, 720), (1920, 816)] {
            let mut tudo = Vec::new();
            let t = crate::surface::SurfDesc::nv12_tiley(w, h).size as usize;
            for _ in 0..19 { tudo.push(get(t, &mut chunks)); tudo.push(get((w / 16 * h.div_ceil(16) * 128) as usize, &mut chunks)); }
            for _ in 0..16 { tudo.push(get(crate::surface::SurfDesc::nv12_scanout(w, h).size as usize, &mut chunks)); }
            for z in [16 << 10, 4096, 64 << 10, 64 << 10, 3 << 20, 3 << 20, 7680, 30720, 15360, 15360] { tudo.push(get(z, &mut chunks)); }
            assert!(chunks.len() <= 12, "{}x{}: {} pedacos", w, h, chunks.len());
            for (i, o, l) in tudo { chunks[i].put(o, l); }
            assert!(chunks.iter().all(|c| c.inteiro()));
        }
    }
}
