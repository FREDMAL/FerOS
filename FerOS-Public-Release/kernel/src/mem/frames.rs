//! C3.128: **toda a RAM** para o Fer. Antes o pool de frames era UMA faixa contígua abaixo de 1 GiB (a maior que
//! sobrava): num Surface Go de 4 GB ficavam ~3 GB parados, e no de 8 GB, ~7 GB.
//!
//! Agora são várias faixas (todas as de RAM livre que o mapa do bootloader entrega, menos kernel, módulos, a estrutura
//! Multiboot e o EFI Runtime), cada uma com seus bits num mapa único (1 bit por página de 4 KiB). Regras PURAS, testadas
//! no host; o `mm.rs` só guarda o estado.
//!
//! Política (como as "zonas" do Linux):
//! * páginas avulsas (tabelas, heap, imagem dos processos) vêm **de cima para baixo**: primeiro a RAM acima de 4 GiB;
//! * blocos contíguos (DMA dos drivers, superfícies compartilhadas) vêm **de baixo para cima** e **só abaixo de 4 GiB**
//!   (zona DMA32): o Wi-Fi QCA6174 (ath10k) e outros só enxergam endereços de 32 bits, e um bloco acima de 4 GiB faria o
//!   dispositivo escrever em outro lugar. Sem bloco abaixo de 4 GiB = ENOMEM, nunca um endereço que o hardware não alcança;
//! * antes de o kernel mapear a RAM alta na identidade dele, só as faixas abaixo de 1 GiB valem (`high_ready`).

pub const MAX_REGIONS: usize = 32;
/// Teto de páginas geridas. C3.133: 32 GiB (era 16; o mapa de bits tem 1 MiB).
pub const MAX_FRAMES: usize = 8 << 20;
/// C16: tamanho de página e limites de zona vêm dos modelos C12/C13 (`mem::pmm`, `mem::zones`).
pub const PAGE: u64 = crate::mem::pmm::PAGE_SIZE;
const LOW_IDENTITY: u64 = crate::mem::zones::BOOTSTRAP_PHYS_LIMIT;
const DMA32: u64 = crate::mem::zones::DMA32_LIMIT;
/// C16: a promessa dos blocos contíguos (DMA de dispositivos de 32 bits) escrita como `mem::dma::DmaConstraints`.
pub const DMA32_CONSTRAINTS: crate::mem::dma::DmaConstraints =
    crate::mem::dma::DmaConstraints { address_mask: DMA32 - 1, alignment: PAGE as u32, max_segment_size: u32::MAX };

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Region { pub base: u64, pub frames: usize, /// índice global da 1ª página no mapa de bits
    pub first: usize }

impl Region {
    pub fn end(&self) -> u64 { self.base + self.frames as u64 * PAGE }
}

pub struct Frames<'a> {
    pub regions: [Region; MAX_REGIONS],
    pub n: usize,
    pub total: usize,
    pub free: usize,
    bits: &'a mut [u64],
    pub high_ready: bool,
    /// Por faixa: todas as páginas a partir deste índice global estão em uso (a busca de cima começa aqui).
    top: [usize; MAX_REGIONS],
}

/// C16: `n` páginas a partir de `base` cabem em `DMA32_CONSTRAINTS`.
pub fn dma32_ok(base: u64, n: usize) -> bool {
    let Some(len) = (n as u64).checked_mul(PAGE).and_then(|l| u32::try_from(l).ok()) else { return false };
    DMA32_CONSTRAINTS.validate(crate::mem::dma::DmaRegion { physical_base: crate::mem::address::PhysAddr(base), length: len }).is_ok()
}

#[inline] fn get(b: &[u64], i: usize) -> bool { b[i / 64] >> (i % 64) & 1 == 1 }
#[inline] fn set(b: &mut [u64], i: usize, v: bool) { if v { b[i / 64] |= 1 << (i % 64) } else { b[i / 64] &= !(1 << (i % 64)) } }

impl<'a> Frames<'a> {
    /// `regions` em ordem crescente de endereço, sem sobreposição (o planejador garante). `bits` com uma palavra por 64 páginas.
    pub fn new(regions: &[(u64, u64)], bits: &'a mut [u64]) -> Frames<'a> {
        let mut f = Frames { regions: [Region::default(); MAX_REGIONS], n: 0, total: 0, free: 0, bits, high_ready: false, top: [0; MAX_REGIONS] };
        for &(a, b) in regions.iter().take(MAX_REGIONS) {
            let frames = ((b - a) / PAGE) as usize;
            if frames == 0 || f.total + frames > f.bits.len() * 64 { continue; }
            f.regions[f.n] = Region { base: a, frames, first: f.total };
            f.n += 1;
            f.total += frames;
        }
        for w in f.bits.iter_mut() { *w = 0; }
        for k in 0..f.n { f.top[k] = f.regions[k].first + f.regions[k].frames; }
        f.free = f.total;
        f
    }
    fn usable(&self, r: &Region) -> bool { self.high_ready || r.end() <= LOW_IDENTITY }
    pub fn regions(&self) -> &[Region] { &self.regions[..self.n] }

    /// Página avulsa: de cima para baixo (RAM alta primeiro).
    pub fn alloc(&mut self) -> Option<u64> {
        for k in (0..self.n).rev() {
            let r = self.regions[k];
            if !self.usable(&r) { continue; }
            // procura uma palavra com bit livre, da última para a primeira (acima de `top` está tudo em uso)
            let (lo, hi) = (r.first, self.top[k]);
            if hi <= lo { continue; }
            let mut w = (hi - 1) / 64;
            loop {
                let word = self.bits[w];
                if word != u64::MAX {
                    for bit in (0..64).rev() {
                        let i = w * 64 + bit;
                        if i >= lo && i < hi && word >> bit & 1 == 0 {
                            set(self.bits, i, true);
                            self.free -= 1;
                            self.top[k] = i;
                            return Some(r.base + (i - r.first) as u64 * PAGE);
                        }
                    }
                }
                if w * 64 <= lo { break; }
                w -= 1;
            }
            self.top[k] = lo; // faixa cheia
        }
        None
    }

    /// `n` páginas contíguas: abaixo de 4 GiB primeiro, de baixo para cima.
    pub fn alloc_contiguous(&mut self, n: usize) -> Option<u64> {
        if n == 0 { return None; }
        for k in 0..self.n {
            let r = self.regions[k];
            if !self.usable(&r) || r.frames < n || r.base >= DMA32 { continue; }
            let mut run = 0usize;
            let mut i = r.first;
            while i < r.first + r.frames {
                if i % 64 == 0 && self.bits[i / 64] == u64::MAX { run = 0; i += 64; continue; }
                if get(self.bits, i) { run = 0; } else {
                    run += 1;
                    if run == n {
                        let s = i + 1 - n;
                        // o bloco inteiro tem de ficar abaixo de 4 GiB (zona DMA32)
                        if r.base + (s - r.first + n) as u64 * PAGE > DMA32 { break; }
                        let base = r.base + (s - r.first) as u64 * PAGE;
                        // C16: o modelo de DMA confere o bloco antes de entregar (alinhado e todo abaixo de 4 GiB)
                        if !dma32_ok(base, n) { break; }
                        for j in s..s + n { set(self.bits, j, true); }
                        self.free -= n;
                        return Some(base);
                    }
                }
                i += 1;
            }
        }
        None
    }

    /// C16: capacidade do pool por zona (`mem::zones::ZoneSummary`, sem o teto de 1 GiB do boot).
    pub fn zone_summary(&self) -> crate::mem::zones::ZoneSummary {
        let mut ranges = [crate::mem::pmm::PhysRange::new(0, 0); MAX_REGIONS];
        for (slot, r) in ranges.iter_mut().zip(self.regions()) { *slot = crate::mem::pmm::PhysRange::new(r.base, r.end()); }
        crate::mem::zones::ZoneSummary::from_ranges_up_to(&ranges[..self.n], u64::MAX)
    }

    /// C16: páginas livres por zona, indexadas por `MemoryZoneKind as usize` (só para relatório: percorre o mapa).
    pub fn free_by_zone(&self) -> [usize; 3] {
        let mut out = [0usize; 3];
        for r in self.regions() {
            for k in 0..r.frames {
                if !get(self.bits, r.first + k) {
                    out[crate::mem::zones::MemoryZoneKind::of(r.base + k as u64 * PAGE) as usize] += 1;
                }
            }
        }
        out
    }

    fn index(&self, frame: u64) -> Option<usize> {
        let r = self.regions().iter().find(|r| frame >= r.base && frame < r.end())?;
        if (frame - r.base) % PAGE != 0 { return None; }
        Some(r.first + ((frame - r.base) / PAGE) as usize)
    }
    /// Devolve uma página. `false` = não é do pool ou já estava livre (o kernel trata como erro grave).
    pub fn free_frame(&mut self, frame: u64) -> bool {
        let Some(i) = self.index(frame) else { return false };
        if !get(self.bits, i) { return false; }
        set(self.bits, i, false);
        self.free += 1;
        if let Some(k) = self.regions().iter().position(|r| frame >= r.base && frame < r.end()) { self.top[k] = self.top[k].max(i + 1); }
        true
    }
    pub fn is_allocated(&self, frame: u64) -> bool { self.index(frame).is_some_and(|i| get(self.bits, i)) }
    /// Maior sequência livre (só para relatório: percorre tudo).
    pub fn largest_free_run(&self) -> usize {
        let mut best = 0;
        for r in self.regions() {
            let mut run = 0;
            for i in r.first..r.first + r.frames { if get(self.bits, i) { run = 0 } else { run += 1; best = best.max(run); } }
        }
        best
    }
    /// Bytes da RAM acima de 1 GiB (o que a C3.128 ganhou).
    pub fn bytes_above(&self, limit: u64) -> u64 {
        self.regions().iter().map(|r| r.end().saturating_sub(r.base.max(limit))).sum()
    }
}

/// Planeja as faixas do pool: a RAM do mapa menos as reservas, páginas inteiras; acima de 1 GiB só blocos inteiros de
/// 2 MiB (o kernel as mapeia na identidade com páginas de 2 MiB, sem misturar RAM com o que vem ao lado no mesmo bloco).
/// Pedaços menores que `min_frames` ficam de fora. Mais de `MAX_REGIONS` faixas: fica com as maiores. Devolve as faixas
/// em ordem crescente e quantas são.
pub const MAX_RESERVED: usize = 160;

/// `None` (falha fechada, como o planejador do C3.96) se houver reservas demais ou alguma reserva vazia/invertida:
/// truncar a lista poderia entregar ao pool uma faixa que o firmware precisa.
pub fn plan(ram: &[(u64, u64)], reserved: &[(u64, u64)], min_frames: usize, max_frames: usize) -> Option<([(u64, u64); MAX_REGIONS], usize)> {
    if reserved.len() > MAX_RESERVED || reserved.iter().any(|&(a, b)| a >= b) { return None; }
    const LOW: u64 = 1 << 20;
    const HUGE: u64 = 2 << 20;
    let mut out = [(0u64, 0u64); MAX_REGIONS];
    let mut n = 0usize;
    let mut res: [(u64, u64); MAX_RESERVED] = [(0, 0); MAX_RESERVED];
    let k = reserved.len();
    res[..k].copy_from_slice(&reserved[..k]);
    res[..k].sort_unstable();
    let push = |a: u64, b: u64, out: &mut [(u64, u64); MAX_REGIONS], n: &mut usize| {
        // abaixo de 1 GiB: páginas de 4 KiB; o pedaço acima de 1 GiB: blocos de 2 MiB
        let mut pieces = [(0u64, 0u64); 2];
        let mut np = 0;
        if a < LOW_IDENTITY { pieces[np] = (a, b.min(LOW_IDENTITY)); np += 1; }
        if b > LOW_IDENTITY { pieces[np] = (a.max(LOW_IDENTITY), b); np += 1; }
        for &(pa, pb) in &pieces[..np] {
            let al = if pa >= LOW_IDENTITY { HUGE } else { PAGE };
            let s = pa.div_ceil(al) * al;
            let e = pb / al * al;
            if e <= s || ((e - s) / PAGE) < min_frames as u64 { continue; }
            if *n < MAX_REGIONS { out[*n] = (s, e); *n += 1; }
            else {
                // cheio: troca a menor faixa por esta, se esta for maior
                let (mi, ml) = out.iter().enumerate().map(|(i, r)| (i, r.1 - r.0)).min_by_key(|x| x.1).unwrap();
                if e - s > ml { out[mi] = (s, e); }
            }
        }
    };
    let mut ramv: [(u64, u64); 160] = [(0, 0); 160];
    let nr = ram.len().min(ramv.len());
    ramv[..nr].copy_from_slice(&ram[..nr]);
    ramv[..nr].sort_unstable();
    for &(rs, re) in &ramv[..nr] {
        let mut cur = rs.max(LOW);
        if re <= cur { continue; }
        for &(a, b) in &res[..k] {
            if b <= cur || a >= re { continue; }
            if a > cur { push(cur, a, &mut out, &mut n); }
            cur = cur.max(b);
        }
        if re > cur { push(cur, re, &mut out, &mut n); }
    }
    out[..n].sort_unstable();
    // sobreposição entre entradas do mapa (firmware): funde
    let mut m = 0;
    for i in 0..n {
        if m > 0 && out[i].0 < out[m - 1].1 { out[m - 1].1 = out[m - 1].1.max(out[i].1); } else { out[m] = out[i]; m += 1; }
    }
    // teto de páginas: corta do alto
    let mut total = 0u64;
    let mut keep = 0;
    for i in 0..m {
        let f = (out[i].1 - out[i].0) / PAGE;
        if total + f > max_frames as u64 {
            let mut end = out[i].0 + (max_frames as u64 - total) * PAGE;
            if out[i].0 >= LOW_IDENTITY { end = end / HUGE * HUGE; } // acima de 1 GiB o corte respeita os blocos de 2 MiB
            if end > out[i].0 { out[i].1 = end; keep = i + 1; }
            break;
        }
        total += f;
        keep = i + 1;
    }
    Some((out, keep))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;

    /// Mapa parecido com o de um Surface Go de 8 GB: RAM baixa com buracos, RAM até ~2,2 GiB e o resto acima de 4 GiB.
    fn surface_go_8gb() -> ([(u64, u64); 5], [(u64, u64); 4]) {
        let ram = [(0, 0x9F000), (MIB, 0x7FF0_0000), (0x8000_0000, 0x8BCD_E000), (0x8BED_E000, 0x8C80_0000), (4 * GIB, 0x2_7F80_0000)];
        let res = [(0, 16 * MIB), (0x0200_0000, 0x0300_0000), (0x8BCD_E000, 0x8BED_E000), (0x7000_0000, 0x7000_8000)];
        (ram, res)
    }

    #[test]
    fn the_whole_ram_becomes_the_pool_minus_reservations() {
        let (ram, res) = surface_go_8gb();
        let (r, n) = plan(&ram, &res, 64, MAX_FRAMES).unwrap();
        let regions = &r[..n];
        assert!(regions.iter().all(|&(a, b)| b > a && a % PAGE == 0 && b % PAGE == 0));
        for &(a, b) in regions {
            for &(x, y) in &res { assert!(b <= x || a >= y, "faixa {a:#x}..{b:#x} encosta na reserva {x:#x}..{y:#x}"); }
            if a >= GIB { assert!(a % (2 * MIB) == 0 && b % (2 * MIB) == 0, "acima de 1 GiB: blocos de 2 MiB"); }
        }
        let total: u64 = regions.iter().map(|&(a, b)| b - a).sum();
        assert!(total > 7 * GIB, "~8 GB de RAM, antes só ~1 GiB: {} MiB", total >> 20);
        assert!(regions.iter().any(|&(a, _)| a >= 4 * GIB), "a RAM acima de 4 GiB entra");
        // o bloco de 1 GiB em diante começa exatamente em 1 GiB (fronteira da identidade de 4 KiB)
        assert!(regions.iter().any(|&(a, b)| a < GIB && b == GIB));
        assert!(regions.iter().any(|&(a, _)| a == GIB));
    }

    #[test]
    fn allocation_policy_high_for_pages_low_for_dma_and_nothing_high_before_mapping() {
        let regions = [(16 * MIB, 32 * MIB), (GIB, GIB + 4 * MIB), (4 * GIB, 4 * GIB + 4 * MIB)];
        let mut bits = std::vec![0u64; 1024];
        let mut f = Frames::new(&regions, &mut bits);
        assert_eq!(f.total, (16 + 4 + 4) * 256);
        // antes da identidade da RAM alta: só abaixo de 1 GiB
        let p = f.alloc().unwrap();
        assert!(p < GIB);
        assert!(f.free_frame(p));
        f.high_ready = true;
        let p = f.alloc().unwrap();
        assert!(p >= 4 * GIB, "páginas avulsas vêm de cima ({p:#x})");
        assert!(f.free_frame(p));
        let d = f.alloc_contiguous(8).unwrap();
        assert!(d < 4 * GIB && d >= 16 * MIB, "DMA vem de baixo de 4 GiB ({d:#x})");
        assert!(f.is_allocated(d + 7 * PAGE));
        assert!(!f.free_frame(d + 3), "endereço desalinhado");
        assert!(f.free_frame(d));
        assert!(!f.free_frame(d), "liberar duas vezes é recusado");
        assert!(!f.free_frame(3 * GIB), "fora do pool");
        // esgota tudo e confere a contagem
        let before = f.free;
        let mut got = std::vec::Vec::new();
        while let Some(x) = f.alloc() { got.push(x); }
        assert_eq!(got.len(), before);
        assert_eq!(f.free, 0);
        got.sort();
        got.dedup();
        assert_eq!(got.len(), before, "nenhuma página entregue duas vezes");
        for x in got { assert!(f.free_frame(x)); }
        assert_eq!(f.free, f.total - 7, "só o bloco de DMA que sobrou (7 páginas) está em uso");
        assert_eq!(f.largest_free_run(), 4096 - 8 + 0, "a maior sequência livre é o resto da faixa baixa");
    }

    #[test]
    fn contiguous_blocks_never_come_from_above_4_gib() {
        // so RAM acima de 4 GiB livre (e uma faixa que cruza 4 GiB): bloco de DMA = ENOMEM, nunca endereco de 33 bits
        let regions = [(4 * GIB - 2 * MIB, 4 * GIB + 2 * MIB), (5 * GIB, 5 * GIB + 64 * MIB)];
        let mut bits = std::vec![0u64; 1024];
        let mut f = Frames::new(&regions, &mut bits);
        f.high_ready = true;
        let a = f.alloc_contiguous(512).unwrap();
        assert_eq!(a, 4 * GIB - 2 * MIB, "os 2 MiB abaixo de 4 GiB servem");
        assert_eq!(f.alloc_contiguous(1), None, "o resto esta acima de 4 GiB");
        assert!(f.alloc().unwrap() >= 5 * GIB, "pagina avulsa continua vindo da RAM alta");
    }

    #[test]
    fn many_small_regions_keep_the_largest_and_the_cap_cuts_from_the_top() {
        let ram: std::vec::Vec<(u64, u64)> = (0..40u64).map(|i| (64 * MIB + i * 8 * MIB, 64 * MIB + i * 8 * MIB + (1 + i % 3) * MIB)).collect();
        let (_, n) = plan(&ram, &[], 64, MAX_FRAMES).unwrap();
        assert_eq!(n, MAX_REGIONS);
        let (r, n) = plan(&[(MIB, 2 * GIB)], &[], 64, 1000).unwrap();
        let total: u64 = r[..n].iter().map(|&(a, b)| (b - a) / PAGE).sum();
        assert_eq!(total, 1000, "teto de páginas respeitado");
        assert_eq!(r[0].0, MIB, "corta do alto, a RAM baixa fica");
        // corte que cai acima de 1 GiB: fica em bloco de 2 MiB (o mapa de identidade usa paginas de 2 MiB)
        let cap = ((GIB - MIB) / PAGE + 300) as usize; // 1 GiB baixo inteiro + 300 paginas
        let (r, n) = plan(&[(MIB, 3 * GIB)], &[], 64, cap).unwrap();
        assert_eq!((n, r[0]), (1, (MIB, GIB)), "300 paginas nao fecham 2 MiB: a faixa alta fica de fora");
        let (r, n) = plan(&[(MIB, 3 * GIB)], &[], 64, cap + 512 + 10).unwrap();
        assert_eq!((n, r[1]), (2, (GIB, GIB + 2 * MIB)), "812 paginas acima de 1 GiB: um bloco de 2 MiB");
    }

    #[test]
    fn planner_fails_closed_on_bad_or_too_many_reservations() {
        assert!(plan(&[(MIB, GIB)], &[(5 * MIB, 5 * MIB)], 64, MAX_FRAMES).is_none(), "reserva vazia");
        assert!(plan(&[(MIB, GIB)], &[(6 * MIB, 5 * MIB)], 64, MAX_FRAMES).is_none(), "reserva invertida");
        let many = [(2 * MIB, 3 * MIB); MAX_RESERVED + 1];
        assert!(plan(&[(MIB, GIB)], &many, 64, MAX_FRAMES).is_none(), "reservas demais nao sao truncadas");
        assert!(plan(&[(MIB, GIB)], &many[..MAX_RESERVED], 64, MAX_FRAMES).is_some());
    }

    #[test]
    fn c16_pool_reports_zones_and_dma_blocks_follow_the_dma_model() {
        let regions = [(8 * MIB, 24 * MIB), (4 * GIB, 4 * GIB + 8 * MIB)];
        let mut bits = std::vec![0u64; 4096];
        let mut f = Frames::new(&regions, &mut bits);
        f.high_ready = true;
        let z = f.zone_summary();
        assert_eq!((z.dma16_bytes, z.dma32_bytes, z.normal_bytes), (8 * MIB, 8 * MIB, 8 * MIB));
        assert_eq!(z.total_bytes(), f.total as u64 * PAGE);
        let page = f.alloc().unwrap();
        assert!(page >= 4 * GIB, "pagina avulsa vem da zona normal");
        let block = f.alloc_contiguous(16).unwrap();
        assert!(dma32_ok(block, 16) && block + 16 * PAGE <= DMA32);
        let free = f.free_by_zone();
        assert_eq!(free.iter().sum::<usize>(), f.free);
        assert_eq!(free[crate::mem::zones::MemoryZoneKind::Normal as usize], 2048 - 1);
        assert!(!dma32_ok(4 * GIB - PAGE, 2), "bloco que cruza 4 GiB e recusado pelo modelo");
        assert!(!dma32_ok(0x1001, 1), "desalinhado");
    }
}
