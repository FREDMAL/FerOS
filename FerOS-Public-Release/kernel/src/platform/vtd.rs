//! C22.8: **isolamento de DMA por dispositivo (Intel VT-d, modo legado)** — a etapa 6 de `docs/ISOLAMENTO.md`.
//!
//! O `dmar.rs` só lia o mapa. Aqui ficam as tabelas que o IOMMU percorre e a ordem de programar os registradores:
//!
//! ```text
//!   raiz (1 página, 256 entradas de 16 B: uma por barramento)
//!     └─ contexto do barramento (1 página, 256 entradas: uma por dispositivo.função)
//!          ├─ passagem direta (TT=2): dispositivos que o Fer não isola (vídeo, pontes, os que têm RMRR)
//!          └─ domínio próprio (TT=0): tabelas de 2º nível (3 ou 4 níveis, como as da CPU) que mapeiam SÓ as páginas
//!             de DMA que o kernel entregou ao driver dono do dispositivo, no mesmo endereço (IOVA = físico: o driver
//!             em Ring 3 não muda nada)
//! ```
//! Dispositivo sem entrada de contexto: todo DMA bloqueado. Driver que morre: o domínio fica vazio (bloqueado) ANTES de
//! os frames voltarem ao kernel; o próximo dono do dispositivo ganha só as páginas dele.
//!
//! A parte pura (tabelas, percurso de tradução para os testes) usa o `PhysMem` do kernel; os registradores ficam atrás
//! de [`VtdRegs`] (MMIO de verdade no kernel, um simulador nos testes).
use crate::mem::paging::PhysMem;

pub const PAGE: u64 = 4096;
const ADDR: u64 = 0x000F_FFFF_FFFF_F000;
const R: u64 = 1;
const W: u64 = 2;
pub const MAX_DOMAINS: usize = 16;
pub const MAX_ALLOCS: usize = 96;

/// Um domínio: um dispositivo isolado e o processo dono das páginas que ele enxerga.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Domain { pub did: u16, pub bdf: u16, pub owner: u32, pub table: u64, pub pages: u32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VtdError { NoMemory, NoSlot, Unsupported(&'static str), Timeout(&'static str) }

pub struct Vtd {
    pub root: u64,
    /// níveis das tabelas de 2º nível (3 = 39 bits, 4 = 48 bits)
    pub levels: u8,
    pub domains: [Option<Domain>; MAX_DOMAINS],
    /// (pid, físico, páginas) de cada `dma_alloc`: o que um domínio novo do mesmo processo precisa enxergar
    pub allocs: [(u32, u64, u32); MAX_ALLOCS],
    next_did: u16,
}

impl Vtd {
    pub fn new<M: PhysMem>(mem: &mut M, levels: u8) -> Result<Vtd, VtdError> {
        if !(3..=4).contains(&levels) { return Err(VtdError::Unsupported("niveis de tabela")); }
        let root = mem.alloc_frame().ok_or(VtdError::NoMemory)?;
        Ok(Vtd { root, levels, domains: [None; MAX_DOMAINS], allocs: [(0, 0, 0); MAX_ALLOCS], next_did: 1 })
    }
    fn aw(&self) -> u64 { if self.levels == 4 { 2 } else { 1 } }

    fn context_table<M: PhysMem>(&mut self, mem: &mut M, bus: u8) -> Result<u64, VtdError> {
        let lo = mem.table_read(self.root, bus as usize * 2);
        if lo & 1 != 0 { return Ok(lo & ADDR); }
        let ct = mem.alloc_frame().ok_or(VtdError::NoMemory)?;
        mem.table_write(self.root, bus as usize * 2 + 1, 0);
        mem.table_write(self.root, bus as usize * 2, ct | 1);
        Ok(ct)
    }
    fn set_context<M: PhysMem>(&mut self, mem: &mut M, bdf: u16, lo: u64, hi: u64) -> Result<(), VtdError> {
        let ct = self.context_table(mem, (bdf >> 8) as u8)?;
        let i = (bdf & 0xFF) as usize * 2;
        // a entrada some (P=0) antes de mudar, e volta com a palavra alta pronta
        mem.table_write(ct, i, 0);
        mem.table_write(ct, i + 1, hi);
        mem.table_write(ct, i, lo);
        Ok(())
    }
    /// Entrada de contexto atual: `(lo, hi)`.
    pub fn context<M: PhysMem>(&self, mem: &M, bdf: u16) -> Option<(u64, u64)> {
        let lo = mem.table_read(self.root, (bdf >> 8) as usize * 2);
        if lo & 1 == 0 { return None; }
        let ct = lo & ADDR;
        let i = (bdf & 0xFF) as usize * 2;
        let c = (mem.table_read(ct, i), mem.table_read(ct, i + 1));
        (c.0 & 1 != 0).then_some(c)
    }

    /// Passagem direta (o dispositivo enxerga a memória como sem IOMMU): DID 0, reservado para isso.
    pub fn passthrough<M: PhysMem>(&mut self, mem: &mut M, bdf: u16) -> Result<(), VtdError> {
        self.set_context(mem, bdf, (2 << 2) | 1, self.aw())
    }

    /// Isola `bdf` num domínio do processo `owner`, que enxerga só as páginas de DMA dele. Já isolado: troca de dono
    /// (as páginas do dono antigo saem). Devolve o DID.
    pub fn isolate<M: PhysMem>(&mut self, mem: &mut M, bdf: u16, owner: u32) -> Result<u16, VtdError> {
        let k = match self.domains.iter().position(|d| d.is_some_and(|d| d.bdf == bdf)) {
            Some(k) => { self.clear_domain(mem, k); k }
            None => {
                let k = self.domains.iter().position(|d| d.is_none()).ok_or(VtdError::NoSlot)?;
                let table = mem.alloc_frame().ok_or(VtdError::NoMemory)?;
                let did = self.next_did;
                self.next_did += 1;
                self.domains[k] = Some(Domain { did, bdf, owner, table, pages: 0 });
                k
            }
        };
        let mut d = self.domains[k].unwrap();
        d.owner = owner;
        self.domains[k] = Some(d);
        for i in 0..MAX_ALLOCS {
            let (pid, pa, n) = self.allocs[i];
            if n > 0 && pid == owner { self.map_into(mem, k, pa, n)?; }
        }
        let d = self.domains[k].unwrap();
        self.set_context(mem, bdf, d.table | 1, self.aw() | (d.did as u64) << 8)?;
        Ok(d.did)
    }

    fn map_into<M: PhysMem>(&mut self, mem: &mut M, k: usize, pa: u64, pages: u32) -> Result<(), VtdError> {
        let mut d = self.domains[k].unwrap();
        for p in 0..pages as u64 {
            let a = pa + p * PAGE;
            let mut t = d.table;
            for lvl in (1..self.levels).rev() {
                let idx = ((a >> (12 + 9 * lvl as u64)) & 511) as usize;
                let e = mem.table_read(t, idx);
                t = if e & (R | W) != 0 { e & ADDR } else {
                    let n = mem.alloc_frame().ok_or(VtdError::NoMemory)?;
                    mem.table_write(t, idx, n | R | W);
                    n
                };
            }
            let idx = ((a >> 12) & 511) as usize;
            if mem.table_read(t, idx) & (R | W) == 0 { d.pages += 1; }
            mem.table_write(t, idx, a | R | W);
        }
        self.domains[k] = Some(d);
        Ok(())
    }

    /// Esvazia o domínio `k` (mantém a raiz: o dispositivo continua apontando para ele, com tudo bloqueado).
    fn clear_domain<M: PhysMem>(&mut self, mem: &mut M, k: usize) {
        let mut d = self.domains[k].unwrap();
        fn free<M: PhysMem>(mem: &mut M, t: u64, lvl: u8) {
            for i in 0..512 {
                let e = mem.table_read(t, i);
                if e & (R | W) == 0 { continue; }
                mem.table_write(t, i, 0);
                if lvl > 1 { free(mem, e & ADDR, lvl - 1); mem.free_frame(e & ADDR); }
            }
        }
        free(mem, d.table, self.levels);
        d.pages = 0;
        self.domains[k] = Some(d);
    }

    /// Um `dma_alloc` do processo `pid`: as páginas entram nos domínios dele (e ficam anotadas para os próximos).
    pub fn note_alloc<M: PhysMem>(&mut self, mem: &mut M, pid: u32, pa: u64, pages: u32) -> Result<(), VtdError> {
        let i = self.allocs.iter().position(|a| a.2 == 0).ok_or(VtdError::NoSlot)?;
        self.allocs[i] = (pid, pa, pages);
        for k in 0..MAX_DOMAINS {
            if self.domains[k].is_some_and(|d| d.owner == pid) { self.map_into(mem, k, pa, pages)?; }
        }
        Ok(())
    }

    /// O processo `pid` acabou (ou desligou o bus-master): seus domínios ficam vazios e as páginas dele saem da lista.
    /// Devolve quantos domínios foram esvaziados (o kernel invalida o IOTLB se > 0).
    pub fn drop_owner<M: PhysMem>(&mut self, mem: &mut M, pid: u32) -> usize {
        let mut n = 0;
        for k in 0..MAX_DOMAINS {
            if self.domains[k].is_some_and(|d| d.owner == pid) {
                self.clear_domain(mem, k);
                let mut d = self.domains[k].unwrap();
                d.owner = 0;
                self.domains[k] = Some(d);
                n += 1;
            }
        }
        for a in self.allocs.iter_mut() { if a.0 == pid { *a = (0, 0, 0); } }
        n
    }

    /// O que o hardware faria com um DMA de `bdf` em `iova`: `Some(físico)` ou `None` (bloqueado). Para os testes e
    /// para o autoteste do kernel.
    pub fn translate<M: PhysMem>(&self, mem: &M, bdf: u16, iova: u64) -> Option<u64> {
        let (lo, _hi) = self.context(mem, bdf)?;
        match (lo >> 2) & 3 {
            2 => Some(iova),
            0 => {
                let mut t = lo & ADDR;
                for lvl in (1..self.levels).rev() {
                    let e = mem.table_read(t, ((iova >> (12 + 9 * lvl as u64)) & 511) as usize);
                    if e & (R | W) == 0 { return None; }
                    t = e & ADDR;
                }
                let e = mem.table_read(t, ((iova >> 12) & 511) as usize);
                (e & (R | W) != 0).then_some((e & ADDR) | (iova & 0xFFF))
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ registradores
pub const R_CAP: usize = 0x08;
pub const R_ECAP: usize = 0x10;
pub const R_GCMD: usize = 0x18;
pub const R_GSTS: usize = 0x1C;
pub const R_RTADDR: usize = 0x20;
pub const R_CCMD: usize = 0x28;
pub const R_FSTS: usize = 0x34;
const TE: u32 = 1 << 31;
const SRTP: u32 = 1 << 30;
const WBF: u32 = 1 << 27;
/// Bits de GSTS que continuam valendo quando se escreve em GCMD (o resto é comando de um disparo).
const PERSIST: u32 = 0x96FF_FFFF;

/// Uma unidade de remapeamento: registradores de 32/64 bits e um relógio para os prazos.
pub trait VtdRegs {
    fn r32(&mut self, off: usize) -> u32;
    fn w32(&mut self, off: usize, v: u32);
    fn r64(&mut self, off: usize) -> u64 { self.r32(off) as u64 | (self.r32(off + 4) as u64) << 32 }
    fn w64(&mut self, off: usize, v: u64) { self.w32(off, v as u32); self.w32(off + 4, (v >> 32) as u32); }
    fn now_ms(&mut self) -> u64;
}

fn wait(r: &mut dyn VtdRegs, what: &'static str, mut done: impl FnMut(&mut dyn VtdRegs) -> bool) -> Result<(), VtdError> {
    let t0 = r.now_ms();
    while !done(r) { if r.now_ms().saturating_sub(t0) > 1000 { return Err(VtdError::Timeout(what)); } }
    Ok(())
}
fn command(r: &mut dyn VtdRegs, bit: u32, on: bool, what: &'static str) -> Result<(), VtdError> {
    let g = r.r32(R_GSTS) & PERSIST;
    r.w32(R_GCMD, if on { g | bit } else { g & !bit });
    wait(r, what, |r| (r.r32(R_GSTS) & bit != 0) == on)
}

/// O que a unidade sabe fazer (CAP/ECAP).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps { pub levels: u8, pub passthrough: bool, pub coherent: bool, pub rwbf: bool, pub iotlb: usize, pub version: u32 }

pub fn caps(r: &mut dyn VtdRegs) -> Result<Caps, VtdError> {
    let cap = r.r64(R_CAP);
    let ecap = r.r64(R_ECAP);
    if cap == u64::MAX || cap == 0 { return Err(VtdError::Unsupported("registradores ausentes")); }
    let sagaw = (cap >> 8) & 0x1F;
    let levels = if sagaw & 4 != 0 { 4 } else if sagaw & 2 != 0 { 3 } else { return Err(VtdError::Unsupported("sem tabelas de 3 ou 4 niveis")) };
    Ok(Caps { levels, passthrough: ecap & (1 << 6) != 0, coherent: ecap & 1 != 0, rwbf: cap & (1 << 4) != 0, iotlb: (((ecap >> 8) & 0x3FF) * 16) as usize, version: r.r32(0) })
}

/// Esvazia os caches da unidade (contexto e IOTLB, globais). Depois de qualquer mudança nas tabelas.
pub fn invalidate(r: &mut dyn VtdRegs, c: &Caps) -> Result<(), VtdError> {
    if c.rwbf { let g = r.r32(R_GSTS) & PERSIST; r.w32(R_GCMD, g | WBF); wait(r, "esvaziar o buffer de escrita", |r| r.r32(R_GSTS) & WBF == 0)?; }
    r.w64(R_CCMD, 1 << 63 | 1 << 61);
    wait(r, "invalidar o cache de contexto", |r| r.r64(R_CCMD) & (1 << 63) == 0)?;
    r.w64(c.iotlb + 8, 1 << 63 | 1 << 60 | 1 << 49 | 1 << 48);
    wait(r, "invalidar o IOTLB", |r| r.r64(c.iotlb + 8) & (1 << 63) == 0)
}

/// Liga a tradução: tabela raiz, caches limpos, TE. A unidade já tem que estar com a tradução desligada.
pub fn enable(r: &mut dyn VtdRegs, c: &Caps, root: u64) -> Result<(), VtdError> {
    if r.r32(R_GSTS) & TE != 0 { command(r, TE, false, "desligar a traducao deixada pelo firmware")?; }
    r.w64(R_RTADDR, root);
    command(r, SRTP, true, "tabela raiz")?;
    invalidate(r, c)?;
    command(r, TE, true, "ligar a traducao")
}

pub fn disable(r: &mut dyn VtdRegs) -> Result<(), VtdError> { command(r, TE, false, "desligar a traducao") }

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{boxed::Box, collections::HashMap, vec::Vec};
    use super::*;

    /// Memória física de mentira: frames de 4 KiB num mapa.
    #[derive(Default)]
    struct Mem { frames: HashMap<u64, Box<[u64; 512]>>, next: u64, freed: u32 }
    impl PhysMem for Mem {
        fn table_read(&self, f: u64, i: usize) -> u64 { self.frames.get(&f).map_or(0, |t| t[i]) }
        fn table_write(&mut self, f: u64, i: usize, v: u64) { self.frames.entry(f).or_insert_with(|| Box::new([0; 512]))[i] = v; }
        fn alloc_frame(&mut self) -> Option<u64> { self.next += PAGE; let f = 0x100_0000 + self.next; self.frames.insert(f, Box::new([0; 512])); Some(f) }
        fn free_frame(&mut self, f: u64) { self.frames.remove(&f); self.freed += 1; }
        fn read_bytes(&self, _: u64, _: &mut [u8]) {}
        fn write_bytes(&mut self, _: u64, _: &[u8]) {}
    }

    const NVME: u16 = 0x0300; // 03:00.0
    const XHCI: u16 = 0x00A0; // 00:14.0
    const GPU: u16 = 0x0010;  // 00:02.0

    #[test]
    fn c228_cada_dispositivo_so_enxerga_as_paginas_do_seu_driver() {
        for levels in [3u8, 4] {
            let mut m = Mem::default();
            let mut v = Vtd::new(&mut m, levels).unwrap();
            v.passthrough(&mut m, GPU).unwrap();
            // disk-svc (pid 5) aloca antes de ligar o bus-master; usb-svc (pid 7) depois
            v.note_alloc(&mut m, 5, 0x8000_0000, 22).unwrap();
            v.isolate(&mut m, NVME, 5).unwrap();
            v.isolate(&mut m, XHCI, 7).unwrap();
            v.note_alloc(&mut m, 7, 0x9000_0000, 4).unwrap();
            // o NVMe alcança só as 22 páginas do disk-svc
            assert_eq!(v.translate(&m, NVME, 0x8000_0123), Some(0x8000_0123));
            assert_eq!(v.translate(&m, NVME, 0x8000_0000 + 21 * PAGE), Some(0x8000_0000 + 21 * PAGE));
            assert_eq!(v.translate(&m, NVME, 0x8000_0000 + 22 * PAGE), None, "uma página depois: bloqueado");
            assert_eq!(v.translate(&m, NVME, 0x9000_0000), None, "as páginas do USB não");
            assert_eq!(v.translate(&m, NVME, 0x0010_0000), None, "o kernel não");
            assert_eq!(v.translate(&m, XHCI, 0x9000_3000), Some(0x9000_3000));
            assert_eq!(v.translate(&m, XHCI, 0x8000_0000), None);
            // vídeo em passagem direta; dispositivo sem entrada: bloqueado
            assert_eq!(v.translate(&m, GPU, 0x1234_5000), Some(0x1234_5000));
            assert_eq!(v.translate(&m, 0x0200, 0x8000_0000), None, "Wi-Fi sem driver isolado e sem passagem: bloqueado");
            assert_eq!(v.domains.iter().flatten().map(|d| d.pages).sum::<u32>(), 26);
        }
    }

    #[test]
    fn c228_driver_que_morre_deixa_o_dispositivo_bloqueado_e_o_proximo_ganha_so_o_dele() {
        let mut m = Mem::default();
        let mut v = Vtd::new(&mut m, 4).unwrap();
        v.isolate(&mut m, NVME, 5).unwrap();
        v.note_alloc(&mut m, 5, 0x8000_0000, 8).unwrap();
        let did = v.context(&m, NVME).unwrap().1 >> 8 & 0xFFFF;
        assert_eq!(v.drop_owner(&mut m, 5), 1);
        assert_eq!(v.translate(&m, NVME, 0x8000_0000), None, "frames do driver morto não são mais alcançáveis");
        assert!(m.freed > 0, "tabelas intermediárias devolvidas");
        // o kernel recria o disk-svc (pid 9) com outras páginas
        v.note_alloc(&mut m, 9, 0xA000_0000, 8).unwrap();
        assert_eq!(v.isolate(&mut m, NVME, 9).unwrap() as u64, did, "mesmo domínio, dono novo");
        assert_eq!(v.translate(&m, NVME, 0xA000_1000), Some(0xA000_1000));
        assert_eq!(v.translate(&m, NVME, 0x8000_0000), None);
        assert!(v.allocs.iter().all(|a| a.0 != 5));
    }

    /// Unidade simulada: aplica os comandos de GCMD no GSTS e conclui as invalidações.
    struct Sim { regs: HashMap<usize, u32>, t: u64, cmds: Vec<&'static str> }
    impl VtdRegs for Sim {
        fn r32(&mut self, off: usize) -> u32 { *self.regs.get(&off).unwrap_or(&0) }
        fn w32(&mut self, off: usize, v: u32) {
            match off {
                R_GCMD => {
                    let mut g = self.r32(R_GSTS);
                    if v & SRTP != 0 { g |= SRTP; self.cmds.push("srtp"); }
                    if v & TE != 0 { if g & TE == 0 { self.cmds.push("te"); } g |= TE; } else if g & TE != 0 { g &= !TE; self.cmds.push("te-off"); }
                    self.regs.insert(R_GSTS, g);
                }
                o if o == R_CCMD + 4 => { if v & (1 << 31) != 0 { self.cmds.push("ccmd"); } self.regs.insert(o, v & !(1 << 31)); }
                o if o == 0x108 + 4 => { if v & (1 << 31) != 0 { self.cmds.push("iotlb"); } self.regs.insert(o, v & !(1 << 31)); }
                o => { self.regs.insert(o, v); }
            }
        }
        fn now_ms(&mut self) -> u64 { self.t += 1; self.t }
    }

    #[test]
    fn c228_ordem_de_ligar_a_traducao() {
        let mut s = Sim { regs: HashMap::new(), t: 0, cmds: Vec::new() };
        s.regs.insert(R_CAP, 0x0040_0000 | (4 << 8)); // SAGAW: 48 bits
        s.regs.insert(R_ECAP, (0x10 << 8) | (1 << 6) | 1); // IRO = 0x10 -> IOTLB em 0x100; PT; coerente
        let c = caps(&mut s).unwrap();
        assert_eq!(c, Caps { levels: 4, passthrough: true, coherent: true, rwbf: false, iotlb: 0x100, version: 0 });
        enable(&mut s, &c, 0x5555_0000).unwrap();
        assert_eq!(s.r64(R_RTADDR), 0x5555_0000);
        assert_eq!(s.cmds, ["srtp", "ccmd", "iotlb", "te"], "raiz, caches limpos, só então a tradução");
        assert!(s.r32(R_GSTS) & TE != 0);
        invalidate(&mut s, &c).unwrap();
        disable(&mut s).unwrap();
        assert_eq!(s.cmds.last(), Some(&"te-off"));
        // unidade que não responde: prazo, não trava
        struct Dead(u64);
        impl VtdRegs for Dead { fn r32(&mut self, o: usize) -> u32 { if o == R_CAP { 4 << 8 } else { 0 } } fn w32(&mut self, _: usize, _: u32) {} fn now_ms(&mut self) -> u64 { self.0 += 10; self.0 } }
        let mut d = Dead(0);
        let c = caps(&mut d).unwrap();
        assert!(matches!(enable(&mut d, &c, 0x1000), Err(VtdError::Timeout(_))));
    }
}
