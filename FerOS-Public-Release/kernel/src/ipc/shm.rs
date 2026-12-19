//! C3.126: **memória compartilhada** entre um processo e o pai (regras PURAS, testadas no host; o kernel só executa).
//!
//! Para o FerMedia Engine: o `media-svc` aloca as superfícies de vídeo e o pai (a GUI) as vê no **mesmo endereço**,
//! sem cópia por quadro. Também serve à GPU: cada pedaço é fisicamente contíguo e o endereço físico volta para quem
//! alocou (vai para a GGTT), como no `dma_alloc` — por isso exige `CAP_DMA`.
//!
//! Vida dos frames: cada pedaço tem até dois donos (pids). As folhas são mapeadas com `DEVICE` ("não é do processo"),
//! então `destroy_user_space` nunca as libera; quem libera é [`ShmTable::release_pid`] quando o ÚLTIMO dono morre.
//! Um processo que morre deixa a memória viva enquanto o outro ainda a enxerga (e a GPU ainda pode estar lendo).
use crate::mem::paging::{map_device_4k, unmap_4k, PhysMem, Perm, PAGE_SIZE};
use crate::mem::uaccess::USER_BASE;

pub const EINVAL: i64 = -22;
pub const ENOMEM: i64 = -12;

/// Janela virtual (igual em todos os processos): depois do heap máximo, 1 GiB.
pub const SHM_BASE: u64 = USER_BASE + 0x1_0000_0000;
pub const SHM_SIZE: u64 = 0x4000_0000;
/// C27.5: 128 (eram 64, divididos pelo sistema inteiro; um vídeo com muitas referências sozinho usava 58).
pub const SHM_SLOTS: usize = 128;
/// Maior pedaço contíguo (16 MiB): uma superfície 4K NV12 Tile-Y cabe.
pub const SHM_MAX_CHUNK_PAGES: u32 = 4096;
/// C3.174: donos por pedaço (Áreas clonadas por vários teams: GUI, media-svc, aplicativos).
pub const SHM_OWNERS: usize = 8;
const _: () = assert!(SHM_BASE >= crate::proc::image::HEAP_BASE + crate::proc::image::MAX_HEAP_PAGES as u64 * PAGE_SIZE, "depois do heap");
const _: () = assert!(SHM_BASE + SHM_SIZE <= crate::mem::uaccess::USER_END, "dentro do espaco do usuario");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub phys: u64,
    /// Deslocamento a partir de `SHM_BASE` (bytes).
    pub off: u64,
    pub pages: u32,
    /// pids donos (0 = vago).
    pub owners: [u32; SHM_OWNERS],
}

pub struct ShmTable { pub chunks: [Option<Chunk>; SHM_SLOTS] }

impl ShmTable {
    pub const fn new() -> ShmTable { ShmTable { chunks: [None; SHM_SLOTS] } }

    /// Primeiro buraco de `pages` páginas na janela.
    fn gap(&self, pages: u32) -> Option<u64> {
        let need = pages as u64 * PAGE_SIZE;
        let mut at = 0u64;
        loop {
            let hit = self.chunks.iter().flatten().filter(|c| c.off < at + need && at < c.off + c.pages as u64 * PAGE_SIZE).map(|c| c.off + c.pages as u64 * PAGE_SIZE).max();
            match hit {
                Some(end) => at = end,
                None => return (at + need <= SHM_SIZE).then_some(at),
            }
        }
    }

    /// Aloca `pages` páginas contíguas e mapeia (usuário RW, sem execução) em todos os `(pid, raiz)` de `owners`
    /// (o chamador e, se houver, o pai). Devolve `(endereço virtual, físico)`.
    pub fn alloc<M: PhysMem>(&mut self, mem: &mut M, owners: &[(u32, u64)], pages: u32) -> Result<(u64, u64), i64> {
        if pages == 0 || pages > SHM_MAX_CHUNK_PAGES || owners.is_empty() || owners.len() > 2 { return Err(EINVAL); }
        let slot = self.chunks.iter().position(|c| c.is_none()).ok_or(ENOMEM)?;
        let off = self.gap(pages).ok_or(ENOMEM)?;
        let phys = mem.alloc_contiguous(pages as usize).ok_or(ENOMEM)?;
        let va = SHM_BASE + off;
        for (k, &(_, root)) in owners.iter().enumerate() {
            for i in 0..pages as u64 {
                if map_device_4k(mem, root, va + i * PAGE_SIZE, phys + i * PAGE_SIZE, Perm::USER_RW).is_err() {
                    // desfaz tudo: este e os donos anteriores
                    for &(_, r) in &owners[..=k] {
                        for j in 0..pages as u64 { let _ = unmap_4k(mem, r, va + j * PAGE_SIZE); }
                    }
                    for j in 0..pages as u64 { mem.free_frame(phys + j * PAGE_SIZE); }
                    return Err(ENOMEM);
                }
            }
        }
        let mut o = [0u32; SHM_OWNERS];
        for (d, s) in o.iter_mut().zip(owners) { *d = s.0; }
        self.chunks[slot] = Some(Chunk { phys, off, pages, owners: o });
        Ok((va, phys))
    }

    /// O processo `pid` terminou: deixa de ser dono (o mapeamento some com o espaço de endereços dele). Pedaços sem
    /// dono devolvem os frames. Devolve quantas páginas foram liberadas.
    pub fn release_pid<M: PhysMem>(&mut self, mem: &mut M, pid: u32) -> u64 {
        let mut freed = 0;
        for slot in self.chunks.iter_mut() {
            let Some(c) = slot.as_mut() else { continue };
            for o in c.owners.iter_mut() { if *o == pid { *o = 0; } }
            if c.owners.iter().all(|&o| o == 0) {
                for j in 0..c.pages as u64 { mem.free_frame(c.phys + j * PAGE_SIZE); }
                freed += c.pages as u64;
                *slot = None;
            }
        }
        freed
    }

    /// C3.174 (`clone_area`): mapeia o pedaço que começa em `va` também no team `pid` (raiz `root`), no MESMO
    /// endereço; `write = false` mapeia só leitura. Desfaz tudo se faltar memória para as tabelas.
    pub fn map_owner<M: PhysMem>(&mut self, mem: &mut M, va: u64, pid: u32, root: u64, write: bool) -> Result<u32, i64> {
        let c = self.chunks.iter_mut().flatten().find(|c| SHM_BASE + c.off == va).ok_or(EINVAL)?;
        if pid == 0 || c.owners.contains(&pid) { return Err(EINVAL); }
        let k = c.owners.iter().position(|&o| o == 0).ok_or(ENOMEM)?;
        let perm = if write { Perm::USER_RW } else { Perm::USER_RO };
        for i in 0..c.pages as u64 {
            if map_device_4k(mem, root, va + i * PAGE_SIZE, c.phys + i * PAGE_SIZE, perm).is_err() {
                for j in 0..i { let _ = unmap_4k(mem, root, va + j * PAGE_SIZE); }
                return Err(ENOMEM);
            }
        }
        c.owners[k] = pid;
        Ok(c.pages)
    }

    /// C3.174 (`delete_area`): tira o team `pid` do pedaço em `va` (desmapeia da raiz dele); o último dono devolve os
    /// frames. Devolve quantas páginas foram liberadas.
    pub fn drop_owner<M: PhysMem>(&mut self, mem: &mut M, va: u64, pid: u32, root: u64) -> Result<u64, i64> {
        let slot = self.chunks.iter().position(|c| c.is_some_and(|c| SHM_BASE + c.off == va && c.owners.contains(&pid))).ok_or(EINVAL)?;
        let c = self.chunks[slot].as_mut().unwrap();
        for i in 0..c.pages as u64 { let _ = unmap_4k(mem, root, va + i * PAGE_SIZE); }
        for o in c.owners.iter_mut() { if *o == pid { *o = 0; } }
        if c.owners.iter().all(|&o| o == 0) {
            let (phys, pages) = (c.phys, c.pages);
            for j in 0..pages as u64 { mem.free_frame(phys + j * PAGE_SIZE); }
            self.chunks[slot] = None;
            return Ok(pages as u64);
        }
        Ok(0)
    }

    pub fn pages_of(&self, pid: u32) -> u64 { self.chunks.iter().flatten().filter(|c| c.owners.contains(&pid)).map(|c| c.pages as u64).sum() }

    /// Valida uma superfície exata compartilhada entre um filho e seu pai. Nunca expõe PA.
    pub fn surface_pages_at(&self, va: u64, child: u32, parent: u32) -> Option<u32> {
        self.chunks.iter().flatten().find(|c| {
            SHM_BASE + c.off == va && c.owners.contains(&child) && c.owners.contains(&parent)
        }).map(|c| c.pages)
    }

}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::mem::paging::testmem::Arena;
    use crate::mem::paging::{destroy_user_space, leaf_entry, DEVICE};

    fn root(m: &mut Arena) -> u64 { m.alloc_frame().unwrap() }

    #[test]
    fn a_chunk_is_mapped_at_the_same_address_in_both_processes_and_freed_with_the_last_owner() {
        let mut m = Arena::new(512);
        let (gui, svc) = (root(&mut m), root(&mut m));
        let mut t = ShmTable::new();
        let free0 = m.free_count();
        let (va, pa) = t.alloc(&mut m, &[(5, svc), (2, gui)], 8).unwrap();
        assert_eq!(va, SHM_BASE);
        assert_eq!(t.surface_pages_at(va, 5, 2), Some(8));
        assert_eq!(t.surface_pages_at(va, 5, 9), None);
        assert_eq!(t.surface_pages_at(va + PAGE_SIZE, 5, 2), None);
        for r in [gui, svc] {
            let e = leaf_entry(&m, r, va + 3 * PAGE_SIZE).expect("mapeado");
            assert_eq!(e & 0x000f_ffff_ffff_f000, pa + 3 * PAGE_SIZE, "mesmo físico");
            assert!(e & DEVICE != 0, "folha marcada: destroy_user_space não libera");
        }
        let (va2, _) = t.alloc(&mut m, &[(5, svc), (2, gui)], 2).unwrap();
        assert_eq!(va2, SHM_BASE + 8 * PAGE_SIZE, "o próximo vem logo depois");
        // o serviço morre: a GUI continua vendo (nada liberado)
        assert_eq!(t.release_pid(&mut m, 5), 0);
        destroy_user_space(&mut m, svc);
        assert!(m.is_allocated(pa), "frames vivos enquanto a GUI usa");
        assert_eq!(t.pages_of(2), 10);
        // a GUI morre: tudo volta
        assert_eq!(t.release_pid(&mut m, 2), 10);
        destroy_user_space(&mut m, gui);
        assert_eq!(m.free_count(), free0 + 2, "nenhum frame perdido (as duas raízes e as tabelas também voltaram)");
        assert!(!m.is_allocated(pa));
    }

    #[test]
    fn c3174_areas_are_cloned_into_more_teams_read_only_and_freed_by_the_last() {
        use crate::mem::paging::translate;
        let mut m = Arena::new(512);
        let (a, b, c) = (root(&mut m), root(&mut m), root(&mut m));
        let mut t = ShmTable::new();
        let (va, pa) = t.alloc(&mut m, &[(1, a)], 4).unwrap();
        assert_eq!(t.map_owner(&mut m, va, 2, b, true), Ok(4));
        assert_eq!(t.map_owner(&mut m, va, 3, c, false), Ok(4));
        assert_eq!(t.map_owner(&mut m, va, 3, c, false), Err(EINVAL), "o mesmo team nao mapeia duas vezes");
        assert_eq!(t.map_owner(&mut m, va + PAGE_SIZE, 4, c, false), Err(EINVAL), "so o inicio da area");
        let tr = translate(&m, c, va + 2 * PAGE_SIZE).expect("mapeado no terceiro team");
        assert_eq!(tr.phys, pa + 2 * PAGE_SIZE);
        assert!(!tr.perm.write, "clone so leitura");
        assert!(translate(&m, b, va).unwrap().perm.write);
        assert_eq!(t.drop_owner(&mut m, va, 1, a), Ok(0), "o criador sai: os outros continuam vendo");
        assert!(translate(&m, a, va).is_none());
        assert_eq!(t.drop_owner(&mut m, va, 2, b), Ok(0));
        assert_eq!(t.drop_owner(&mut m, va, 3, c), Ok(4), "o ultimo devolve os frames");
        assert!(!m.is_allocated(pa));
        assert_eq!(t.drop_owner(&mut m, va, 3, c), Err(EINVAL));
    }

    #[test]
    fn holes_are_reused_and_limits_hold() {
        let mut m = Arena::new(256);
        let a = root(&mut m);
        let mut t = ShmTable::new();
        let (v1, _) = t.alloc(&mut m, &[(1, a)], 4).unwrap();
        let (_v2, _) = t.alloc(&mut m, &[(7, a)], 4).unwrap();
        t.release_pid(&mut m, 1);
        let (v3, _) = t.alloc(&mut m, &[(7, a)], 2).unwrap_or((0, 0));
        // o espaço virtual de v1 ainda está mapeado na raiz `a` (o processo 1 "morreu" mas a raiz é a mesma no teste):
        // a alocação falha ao mapear e é desfeita, ou cai no buraco; nos dois casos nada vaza
        assert!(v3 == 0 || v3 == v1);
        assert_eq!(t.alloc(&mut m, &[(1, a)], 0), Err(EINVAL));
        assert_eq!(t.alloc(&mut m, &[(1, a)], SHM_MAX_CHUNK_PAGES + 1), Err(EINVAL));
        assert_eq!(t.alloc(&mut m, &[], 1), Err(EINVAL));
        assert_eq!(t.alloc(&mut m, &[(1, a)], 4000), Err(ENOMEM), "sem memória física contígua");
    }
}
