//! Tabelas de paginas x86_64 de 4 niveis, independentes de hardware.
//!
//! Todo acesso a "memoria fisica" passa pelo trait `PhysMem`: no kernel ele e
//! implementado sobre um pool estatico de frames (identity map); nos testes de
//! host, sobre uma arena em `Vec`. O mesmo codigo de mapeamento, traducao e
//! validacao roda nos dois ambientes.
//!
//! Politica de permissoes: o bit U/S e o bit W efetivos sao o AND de todos os
//! niveis; o NX efetivo e o OR. Entradas intermediarias criadas aqui sao
//! permissivas (`P|W`, e `U` apenas na subarvore de usuario); quem decide e a
//! folha. Subarvores do kernel nunca recebem `U`, entao nenhuma folha abaixo
//! delas pode ser acessivel ao Ring 3.
//!
//! C16: o contrato do modelo C5 (`mem::vmm`) e implementado aqui: `Perm` <-> `MapFlags`, `map_checked` (valida W^X e
//! alinhamento pelo modelo antes de escrever a folha) e `ModelPageTables` (`PageTableBackend`).

use crate::mem::address::{PhysAddr, VirtAddr};
use crate::mem::vmm::{validate_mapping, MapFlags, PageSize, PageTableBackend, VmError};

pub const PAGE_SIZE: u64 = crate::mem::pmm::PAGE_SIZE;
pub const HUGE_2M: u64 = 2 * 1024 * 1024;
pub const ENTRIES: usize = 512;

pub const PRESENT: u64 = 1 << 0;
pub const WRITE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
pub const HUGE: u64 = 1 << 7;
pub const NX: u64 = 1 << 63;
/// Pagina global (nao e descartada da TLB ao trocar CR3).
pub const GLOBAL: u64 = 1 << 8;
/// Bit AVL (ignorado pela CPU): a folha aponta para memoria de DISPOSITIVO (ex.: framebuffer),
/// que nao pertence ao pool e nunca deve ser devolvida por `destroy_user_space`.
pub const DEVICE: u64 = 1 << 9;
/// Write-through + cache desligado (MMIO de dispositivo precisa de acesso sem cache).
pub const PWT: u64 = 1 << 3;
pub const PCD: u64 = 1 << 4;
/// Bit PAT de uma folha de 4 KiB (bit 7): com a PAT programada por `arch::enable_pat_wc`, o indice 4 vira write-combining.
pub const PAT_4K: u64 = 1 << 7;
/// A PAT foi programada com write-combining (indice 4)? Se nao, o framebuffer do usuario fica sem cache (lento, mas correto).
/// Bytes da abertura grafica expostos ao Ring 3 em FB_BASE (alem de `pitch*height`); 0 = so o framebuffer. Definido no boot.
pub static FB_WINDOW: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Paginas a mapear em FB_BASE: o maior entre o buffer (`fb_pages`) e a janela da abertura.
pub fn fb_map_pages(fb_pages: u64) -> u64 { fb_pages.max(FB_WINDOW.load(core::sync::atomic::Ordering::Relaxed) / PAGE_SIZE) }

pub static FB_WC: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

/// Permissoes de uma pagina (visao do software).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Perm {
    pub write: bool,
    pub user: bool,
    pub exec: bool,
}

impl Perm {
    pub const KERNEL_RX: Perm = Perm { write: false, user: false, exec: true };
    pub const KERNEL_RO: Perm = Perm { write: false, user: false, exec: false };
    pub const KERNEL_RW: Perm = Perm { write: true, user: false, exec: false };
    pub const USER_RX: Perm = Perm { write: false, user: true, exec: true };
    pub const USER_RO: Perm = Perm { write: false, user: true, exec: false };
    pub const USER_RW: Perm = Perm { write: true, user: true, exec: false };

    /// C16: a permissao no vocabulario do modelo C5 (`mem::vmm::MapFlags`). Toda pagina presente e legivel.
    pub const fn model(self) -> MapFlags {
        let mut f = MapFlags::READ.0;
        if self.write { f |= MapFlags::WRITE.0; }
        if self.user { f |= MapFlags::USER.0; }
        if self.exec { f |= MapFlags::EXECUTE.0; }
        MapFlags(f)
    }

    /// C16: `MapFlags` do modelo -> `Perm` do mecanismo. `GLOBAL`/`NO_CACHE` sem `DEVICE` nao tem folha propria aqui.
    pub const fn from_model(flags: MapFlags) -> Option<Perm> {
        if !flags.is_valid() || flags.contains(MapFlags::GLOBAL) || (flags.contains(MapFlags::NO_CACHE) && !flags.contains(MapFlags::DEVICE)) {
            return None;
        }
        Some(Perm { write: flags.contains(MapFlags::WRITE), user: flags.contains(MapFlags::USER), exec: flags.contains(MapFlags::EXECUTE) })
    }

    pub const fn leaf_flags(self) -> u64 {
        PRESENT | if self.write { WRITE } else { 0 } | if self.user { USER } else { 0 } | if self.exec { 0 } else { NX }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    Misaligned,
    NonCanonical,
    AlreadyMapped,
    NotMapped,
    /// A regiao esta coberta por uma pagina grande; use `split_huge_2m` antes.
    HugePage,
    /// C16: o modelo C5 (`mem::vmm::validate_mapping`) recusou: W+X, flags invalidas ou tamanho nao suportado.
    Policy,
    /// Tentativa de pendurar mapeamento de usuario em tabela intermediaria do kernel.
    Conflict,
    NoMemory,
}

/// Acesso a frames fisicos. `frame`/`phys` sao enderecos fisicos de 4 KiB.
pub trait PhysMem {
    fn table_read(&self, frame: u64, idx: usize) -> u64;
    fn table_write(&mut self, frame: u64, idx: usize, val: u64);
    /// Frame novo, zerado, ou `None` se o pool acabou.
    fn alloc_frame(&mut self) -> Option<u64>;
    fn free_frame(&mut self, frame: u64);
    /// `n` frames FISICAMENTE contiguos, zerados (DMA). Devolve o endereco do primeiro.
    fn alloc_contiguous(&mut self, _n: usize) -> Option<u64> { None }
    /// Frames livres agora (`None` = não sabe; o heap de um processo novo não é ajustado).
    fn free_frames(&self) -> Option<usize> { None }
    /// Copia dentro de UM frame (`phys % 4096 + len <= 4096`).
    fn read_bytes(&self, phys: u64, out: &mut [u8]);
    fn write_bytes(&mut self, phys: u64, data: &[u8]);
}

#[inline]
fn index(virt: u64, level: u32) -> usize { ((virt >> (12 + 9 * (level - 1))) & 0x1ff) as usize }

/// Enderecos de 48 bits canonicos: bits 63:47 todos iguais.
pub fn is_canonical(virt: u64) -> bool {
    let top = (virt as i64) >> 47;
    top == 0 || top == -1
}

/// Resultado de `translate`: endereco fisico exato e permissoes efetivas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Translation {
    pub phys: u64,
    pub perm: Perm,
    pub huge: bool,
}

/// Percorre as tabelas a partir de `root` (frame do PML4).
pub fn translate<M: PhysMem>(mem: &M, root: u64, virt: u64) -> Option<Translation> {
    if !is_canonical(virt) { return None; }
    let (mut frame, mut write, mut user, mut nx) = (root, true, true, false);
    for level in (1..=4).rev() {
        let e = mem.table_read(frame, index(virt, level));
        if e & PRESENT == 0 { return None; }
        write &= e & WRITE != 0;
        user &= e & USER != 0;
        nx |= e & NX != 0;
        let huge = e & HUGE != 0 && (level == 2 || level == 3);
        if level == 1 || huge {
            let (base, span) = match (level, huge) {
                (3, true) => (e & 0x000f_ffff_c000_0000, 1u64 << 30),
                (2, true) => (e & 0x000f_ffff_ffe0_0000, HUGE_2M),
                _ => (e & ADDR_MASK, PAGE_SIZE),
            };
            return Some(Translation { phys: base + (virt & (span - 1)), perm: Perm { write, user, exec: !nx }, huge });
        }
        if e & HUGE != 0 { return None; } // PS em nivel 4 e invalido
        frame = e & ADDR_MASK;
    }
    None
}

/// Desce ate a tabela de nivel 1 que cobre `virt`, criando intermediarias se `create`.
fn walk_to_pt<M: PhysMem>(mem: &mut M, root: u64, virt: u64, create: bool, user: bool) -> Result<u64, MapError> {
    let mut frame = root;
    for level in (2..=4).rev() {
        let i = index(virt, level);
        let e = mem.table_read(frame, i);
        if e & PRESENT != 0 {
            if e & HUGE != 0 && level != 4 { return Err(MapError::HugePage); }
            if user && e & USER == 0 { return Err(MapError::Conflict); }
            frame = e & ADDR_MASK;
        } else {
            if !create { return Err(MapError::NotMapped); }
            let new = mem.alloc_frame().ok_or(MapError::NoMemory)?;
            mem.table_write(frame, i, new | PRESENT | WRITE | if user { USER } else { 0 });
            frame = new;
        }
    }
    Ok(frame)
}

pub fn map_4k<M: PhysMem>(mem: &mut M, root: u64, virt: u64, phys: u64, perm: Perm) -> Result<(), MapError> {
    if virt % PAGE_SIZE != 0 || phys % PAGE_SIZE != 0 { return Err(MapError::Misaligned); }
    if !is_canonical(virt) { return Err(MapError::NonCanonical); }
    let pt = walk_to_pt(mem, root, virt, true, perm.user)?;
    let i = index(virt, 1);
    if mem.table_read(pt, i) & PRESENT != 0 { return Err(MapError::AlreadyMapped); }
    mem.table_write(pt, i, (phys & ADDR_MASK) | perm.leaf_flags());
    Ok(())
}

/// C16: mapeamento conferido pelo modelo C5 antes de tocar as tabelas: `validate_mapping` (alinhamento e W^X) e depois
/// `map_4k` (ou `map_mmio_4k` com `DEVICE`). E o caminho dos carregadores de imagem de usuario.
pub fn map_checked<M: PhysMem>(mem: &mut M, root: u64, virt: u64, phys: u64, flags: MapFlags) -> Result<(), MapError> {
    match validate_mapping(VirtAddr(virt), PhysAddr(phys), PageSize::Size4KiB, flags) {
        Ok(()) => {}
        Err(VmError::Unaligned) => return Err(MapError::Misaligned),
        Err(_) => return Err(MapError::Policy),
    }
    let perm = Perm::from_model(flags).ok_or(MapError::Policy)?;
    if flags.contains(MapFlags::DEVICE) { map_mmio_4k(mem, root, virt, phys, perm) } else { map_4k(mem, root, virt, phys, perm) }
}

/// C16: as tabelas de paginas reais de UM espaco de enderecos vistas pelo contrato do modelo C5
/// (`mem::vmm::PageTableBackend`). Paginas grandes ficam para o `split_huge_2m`/mapa do kernel: aqui sao `Policy`.
pub struct ModelPageTables<'a, M: PhysMem> {
    pub mem: &'a mut M,
    pub root: u64,
}

impl<M: PhysMem> PageTableBackend for ModelPageTables<'_, M> {
    type Error = MapError;
    fn map_page(&mut self, v: VirtAddr, p: PhysAddr, size: PageSize, flags: MapFlags) -> Result<(), MapError> {
        if size != PageSize::Size4KiB { return Err(MapError::Policy); }
        map_checked(self.mem, self.root, v.0, p.0, flags)
    }
    fn unmap_page(&mut self, v: VirtAddr, size: PageSize) -> Result<(), MapError> {
        if size != PageSize::Size4KiB { return Err(MapError::Policy); }
        unmap_4k(self.mem, self.root, v.0).map(|_| ())
    }
}

/// Como `map_4k`, mas para memoria de dispositivo: marca a folha com `DEVICE`.
pub fn map_device_4k<M: PhysMem>(mem: &mut M, root: u64, virt: u64, phys: u64, perm: Perm) -> Result<(), MapError> {
    if perm.exec { return Err(MapError::Conflict); } // dispositivo nunca e executavel
    map_4k(mem, root, virt, phys, perm)?;
    let pt = walk_to_pt(mem, root, virt, false, false)?;
    let i = index(virt, 1);
    let e = mem.table_read(pt, i);
    mem.table_write(pt, i, e | DEVICE);
    Ok(())
}

/// MMIO de dispositivo para o usuario: como `map_device_4k`, mais `PCD|PWT` (sem cache).
pub fn map_mmio_4k<M: PhysMem>(mem: &mut M, root: u64, virt: u64, phys: u64, perm: Perm) -> Result<(), MapError> {
    map_device_4k(mem, root, virt, phys, perm)?;
    let pt = walk_to_pt(mem, root, virt, false, false)?;
    let i = index(virt, 1);
    let e = mem.table_read(pt, i);
    mem.table_write(pt, i, e | PCD | PWT);
    Ok(())
}

/// Framebuffer para o usuario. ANTES era memoria comum (write-back): as escritas ficavam no cache da CPU e o controlador de video
/// (que nao enxerga o cache) so via o quadro quando as linhas eram expulsas — atraso, "fantasmas" e rasgos na tela real.
/// Agora e write-combining (PAT) quando disponivel; senao sem cache (PCD|PWT).
pub fn map_fb_4k<M: PhysMem>(mem: &mut M, root: u64, virt: u64, phys: u64, perm: Perm) -> Result<(), MapError> {
    map_device_4k(mem, root, virt, phys, perm)?;
    let pt = walk_to_pt(mem, root, virt, false, false)?;
    let i = index(virt, 1);
    let e = mem.table_read(pt, i);
    let bits = if FB_WC.load(core::sync::atomic::Ordering::Relaxed) { PAT_4K } else { PCD | PWT };
    mem.table_write(pt, i, e | bits);
    Ok(())
}

/// Entrada folha (nivel 1) que mapeia `virt`, se existir como pagina de 4 KiB.
pub fn leaf_entry<M: PhysMem>(mem: &M, root: u64, virt: u64) -> Option<u64> {
    let mut frame = root;
    for level in (2..=4).rev() {
        let e = mem.table_read(frame, index(virt, level));
        if e & PRESENT == 0 || e & HUGE != 0 { return None; }
        frame = e & ADDR_MASK;
    }
    let e = mem.table_read(frame, index(virt, 1));
    if e & PRESENT == 0 { None } else { Some(e) }
}

/// Remove o mapeamento e devolve o frame que estava mapeado (nao o libera).
pub fn unmap_4k<M: PhysMem>(mem: &mut M, root: u64, virt: u64) -> Result<u64, MapError> {
    if virt % PAGE_SIZE != 0 { return Err(MapError::Misaligned); }
    let pt = walk_to_pt(mem, root, virt, false, false)?;
    let i = index(virt, 1);
    let e = mem.table_read(pt, i);
    if e & PRESENT == 0 { return Err(MapError::NotMapped); }
    mem.table_write(pt, i, 0);
    Ok(e & ADDR_MASK)
}

/// Troca as permissoes de uma pagina 4 KiB ja mapeada, mantendo o frame.
pub fn set_perm_4k<M: PhysMem>(mem: &mut M, root: u64, virt: u64, perm: Perm) -> Result<(), MapError> {
    let pt = walk_to_pt(mem, root, virt, false, false)?;
    let i = index(virt, 1);
    let e = mem.table_read(pt, i);
    if e & PRESENT == 0 { return Err(MapError::NotMapped); }
    mem.table_write(pt, i, (e & ADDR_MASK) | perm.leaf_flags());
    Ok(())
}

/// Divide a pagina de 2 MiB que contem `virt` em 512 paginas de 4 KiB equivalentes.
pub fn split_huge_2m<M: PhysMem>(mem: &mut M, root: u64, virt: u64) -> Result<(), MapError> {
    let mut frame = root;
    for level in (3..=4).rev() {
        let e = mem.table_read(frame, index(virt, level));
        if e & PRESENT == 0 { return Err(MapError::NotMapped); }
        if e & HUGE != 0 && level == 3 { return Err(MapError::HugePage); } // 1 GiB: nao suportado
        frame = e & ADDR_MASK;
    }
    let i = index(virt, 2);
    let e = mem.table_read(frame, i);
    if e & PRESENT == 0 { return Err(MapError::NotMapped); }
    if e & HUGE == 0 { return Ok(()); } // ja e 4 KiB
    let base = e & 0x000f_ffff_ffe0_0000;
    // Preserva tambem os atributos de cache (PWT/PCD) e Global; o bit PAT de 2 MiB (bit 12) vira o bit PAT de 4 KiB (bit 7).
    // Antes so W/U/NX eram copiados: dividir uma pagina SEM cache (MMIO/framebuffer) a deixava write-back.
    let pat = if e & (1 << 12) != 0 { PAT_4K } else { 0 };
    let leaf = (e & (WRITE | USER | NX | PWT | PCD | GLOBAL)) | pat | PRESENT;
    let pt = mem.alloc_frame().ok_or(MapError::NoMemory)?;
    for k in 0..ENTRIES as u64 { mem.table_write(pt, k as usize, (base + k * PAGE_SIZE) | leaf); }
    mem.table_write(frame, i, pt | PRESENT | WRITE | (e & USER));
    Ok(())
}

/// Libera toda a arvore de usuario de `root` (PML4 indices 1..512) e o proprio PML4.
/// O indice 0 e a identidade do kernel, compartilhada entre processos: nunca e tocada.
/// Frames folha da subarvore de usuario pertencem ao processo e tambem sao liberados.
pub fn destroy_user_space<M: PhysMem>(mem: &mut M, root: u64) {
    fn free_tree<M: PhysMem>(mem: &mut M, frame: u64, level: u32) {
        for i in 0..ENTRIES {
            let e = mem.table_read(frame, i);
            if e & PRESENT == 0 { continue; }
            if level == 1 {
                if e & DEVICE == 0 { mem.free_frame(e & ADDR_MASK); }
            } else if e & HUGE == 0 {
                free_tree(mem, e & ADDR_MASK, level - 1);
            }
        }
        mem.free_frame(frame);
    }
    for i in 1..ENTRIES {
        let e = mem.table_read(root, i);
        if e & PRESENT != 0 && e & HUGE == 0 { free_tree(mem, e & ADDR_MASK, 3); }
        mem.table_write(root, i, 0);
    }
    mem.free_frame(root);
}

#[cfg(test)]
pub(crate) mod testmem {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    /// "Memoria fisica" simulada: frame `n` tem endereco `(n + 1) * 4096` (0 e invalido).
    pub struct Arena {
        frames: std::vec::Vec<[u8; 4096]>,
        used: std::vec::Vec<bool>,
    }
    impl Arena {
        pub fn new(n: usize) -> Self { Self { frames: std::vec![[0; 4096]; n], used: std::vec![false; n] } }
        pub fn free_count(&self) -> usize { self.used.iter().filter(|u| !**u).count() }
        fn slot(&self, phys: u64) -> usize { (phys / 4096 - 1) as usize }
        pub fn is_allocated(&self, phys: u64) -> bool { self.used[self.slot(phys)] }
    }
    impl PhysMem for Arena {
        fn table_read(&self, frame: u64, idx: usize) -> u64 {
            let f = &self.frames[self.slot(frame)];
            u64::from_le_bytes(f[idx * 8..idx * 8 + 8].try_into().unwrap())
        }
        fn table_write(&mut self, frame: u64, idx: usize, val: u64) {
            let s = self.slot(frame);
            self.frames[s][idx * 8..idx * 8 + 8].copy_from_slice(&val.to_le_bytes());
        }
        fn alloc_frame(&mut self) -> Option<u64> {
            let i = self.used.iter().position(|u| !*u)?;
            self.used[i] = true;
            self.frames[i] = [0; 4096];
            Some((i as u64 + 1) * 4096)
        }
        fn alloc_contiguous(&mut self, n: usize) -> Option<u64> {
            let start = (0..self.used.len().checked_sub(n.checked_sub(1)?)?).find(|&i| self.used[i..i + n].iter().all(|u| !*u))?;
            for i in start..start + n { self.used[i] = true; self.frames[i] = [0; 4096]; }
            Some((start as u64 + 1) * 4096)
        }
        fn free_frame(&mut self, frame: u64) {
            let s = self.slot(frame);
            assert!(self.used[s], "double free de frame {frame:#x}");
            self.used[s] = false;
        }
        fn read_bytes(&self, phys: u64, out: &mut [u8]) {
            let (s, o) = (self.slot(phys & !4095), (phys % 4096) as usize);
            out.copy_from_slice(&self.frames[s][o..o + out.len()]);
        }
        fn write_bytes(&mut self, phys: u64, data: &[u8]) {
            let (s, o) = (self.slot(phys & !4095), (phys % 4096) as usize);
            self.frames[s][o..o + data.len()].copy_from_slice(data);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::testmem::Arena;
    use super::*;

    #[test]
    fn map_translate_unmap_with_effective_permissions() {
        let mut m = Arena::new(32);
        let root = m.alloc_frame().unwrap();
        let data = m.alloc_frame().unwrap();
        let va = 0x80_0040_0000u64;
        map_4k(&mut m, root, va, data, Perm::USER_RW).unwrap();
        let t = translate(&m, root, va + 0x123).unwrap();
        assert_eq!(t.phys, data + 0x123);
        assert_eq!(t.perm, Perm::USER_RW);
        assert_eq!(translate(&m, root, va + 0x1000), None);
        assert_eq!(map_4k(&mut m, root, va, data, Perm::USER_RW), Err(MapError::AlreadyMapped));
        assert_eq!(unmap_4k(&mut m, root, va).unwrap(), data);
        assert_eq!(translate(&m, root, va), None);
        assert_eq!(unmap_4k(&mut m, root, va), Err(MapError::NotMapped));
    }

    #[test]
    fn rejects_misaligned_and_non_canonical() {
        let mut m = Arena::new(8);
        let root = m.alloc_frame().unwrap();
        let f = m.alloc_frame().unwrap();
        assert_eq!(map_4k(&mut m, root, 0x1001, f, Perm::KERNEL_RW), Err(MapError::Misaligned));
        assert_eq!(map_4k(&mut m, root, 0x1000, f + 1, Perm::KERNEL_RW), Err(MapError::Misaligned));
        assert_eq!(map_4k(&mut m, root, 0x0001_0000_0000_0000, f, Perm::KERNEL_RW), Err(MapError::NonCanonical));
        assert!(is_canonical(0xffff_8000_0000_0000) && is_canonical(0x7fff_ffff_f000) && !is_canonical(0x8000_0000_0000));
        assert_eq!(translate(&m, root, 0x8000_0000_0000), None);
    }

    #[test]
    fn exec_and_write_bits_follow_perm() {
        let mut m = Arena::new(16);
        let root = m.alloc_frame().unwrap();
        let f = m.alloc_frame().unwrap();
        for (i, p) in [Perm::USER_RX, Perm::USER_RO, Perm::KERNEL_RX, Perm::KERNEL_RW].into_iter().enumerate() {
            let va = 0x80_0000_0000u64 + i as u64 * 0x20_0000; // uma PT por pagina
            map_4k(&mut m, root, va, f, p).unwrap();
            let t = translate(&m, root, va).unwrap();
            assert_eq!(t.perm.exec, p.exec);
            assert_eq!(t.perm.write, p.write);
            assert_eq!(t.perm.user, p.user); // a folha decide, mesmo com intermediarias U
        }
    }

    #[test]
    fn kernel_subtree_never_becomes_user_accessible() {
        let mut m = Arena::new(16);
        let root = m.alloc_frame().unwrap();
        let f = m.alloc_frame().unwrap();
        map_4k(&mut m, root, 0x10_0000, f, Perm::KERNEL_RW).unwrap(); // cria intermediarias SEM U
        // Mapear usuario sob a mesma tabela intermediaria do kernel e recusado
        assert_eq!(map_4k(&mut m, root, 0x10_1000, f, Perm::USER_RW), Err(MapError::Conflict));
        // E a folha de kernel nao e acessivel ao usuario
        assert!(!translate(&m, root, 0x10_0000).unwrap().perm.user);
    }

    #[test]
    fn split_huge_page_keeps_uncached_attributes() {
        let mut m = Arena::new(16);
        let root = m.alloc_frame().unwrap();
        let pdpt = m.alloc_frame().unwrap();
        let pd = m.alloc_frame().unwrap();
        m.table_write(root, 0, pdpt | PRESENT | WRITE);
        m.table_write(pdpt, 0, pd | PRESENT | WRITE);
        m.table_write(pd, 2, 0x40_0000 | PRESENT | WRITE | HUGE | NX | PCD | PWT | (1 << 12));
        split_huge_2m(&mut m, root, 0x40_0000).unwrap();
        let leaf = leaf_entry(&m, root, 0x41_0000).unwrap();
        assert_eq!(leaf & (PCD | PWT), PCD | PWT, "MMIO sem cache continua sem cache depois de dividir");
        assert_ne!(leaf & PAT_4K, 0, "PAT de 2 MiB vira PAT de 4 KiB");
        assert_eq!(leaf & ADDR_MASK, 0x41_0000);
    }

    #[test]
    fn split_huge_page_preserves_translation_and_flags() {
        let mut m = Arena::new(16);
        let root = m.alloc_frame().unwrap();
        let pdpt = m.alloc_frame().unwrap();
        let pd = m.alloc_frame().unwrap();
        m.table_write(root, 0, pdpt | PRESENT | WRITE);
        m.table_write(pdpt, 0, pd | PRESENT | WRITE);
        m.table_write(pd, 1, 0x20_0000 | PRESENT | WRITE | HUGE | NX); // 2..4 MiB, RW NX
        let before = translate(&m, root, 0x20_0000 + 0x5_4321).unwrap();
        assert!(before.huge);
        split_huge_2m(&mut m, root, 0x20_0000).unwrap();
        let after = translate(&m, root, 0x20_0000 + 0x5_4321).unwrap();
        assert!(!after.huge);
        assert_eq!((after.phys, after.perm), (before.phys, before.perm));
        // agora da para ajustar uma pagina so: RX numa, o resto continua RW NX
        set_perm_4k(&mut m, root, 0x20_3000, Perm::KERNEL_RX).unwrap();
        assert!(translate(&m, root, 0x20_3000).unwrap().perm.exec);
        assert!(!translate(&m, root, 0x20_3000).unwrap().perm.write);
        assert!(!translate(&m, root, 0x20_4000).unwrap().perm.exec);
    }

    #[test]
    fn map_into_unsplit_huge_page_is_refused() {
        let mut m = Arena::new(16);
        let root = m.alloc_frame().unwrap();
        let pdpt = m.alloc_frame().unwrap();
        let pd = m.alloc_frame().unwrap();
        m.table_write(root, 0, pdpt | PRESENT | WRITE);
        m.table_write(pdpt, 0, pd | PRESENT | WRITE);
        m.table_write(pd, 0, PRESENT | WRITE | HUGE);
        let f = m.alloc_frame().unwrap();
        assert_eq!(map_4k(&mut m, root, 0x1000, f, Perm::KERNEL_RW), Err(MapError::HugePage));
    }

    #[test]
    fn device_pages_are_never_freed_and_never_executable() {
        let mut m = Arena::new(32);
        let kroot = m.alloc_frame().unwrap();
        let kpdpt = m.alloc_frame().unwrap();
        m.table_write(kroot, 0, kpdpt | PRESENT | WRITE);
        let root = m.alloc_frame().unwrap();
        m.table_write(root, 0, m.table_read(kroot, 0));
        let fb = 0xfd00_0000u64; // fora da Arena: free_frame nele entraria em panico
        map_device_4k(&mut m, root, 0x80_0600_0000, fb, Perm::USER_RW).unwrap();
        map_device_4k(&mut m, root, 0x80_0600_1000, fb + 4096, Perm::USER_RW).unwrap();
        let t = translate(&m, root, 0x80_0600_1008).unwrap();
        assert_eq!(t.phys, fb + 4096 + 8);
        assert!(t.perm.write && t.perm.user && !t.perm.exec);
        assert_eq!(map_device_4k(&mut m, root, 0x80_0600_2000, fb, Perm::USER_RX), Err(MapError::Conflict));
        destroy_user_space(&mut m, root); // nao pode tentar liberar o framebuffer
    }

    #[test]
    fn destroy_user_space_frees_everything_but_shared_kernel_slot() {
        let mut m = Arena::new(32);
        // "kernel": PML4[0] -> pdpt compartilhado
        let kroot = m.alloc_frame().unwrap();
        let kpdpt = m.alloc_frame().unwrap();
        m.table_write(kroot, 0, kpdpt | PRESENT | WRITE);
        let baseline = m.free_count();
        let root = m.alloc_frame().unwrap();
        m.table_write(root, 0, m.table_read(kroot, 0));
        for k in 0..3u64 {
            let f = m.alloc_frame().unwrap();
            map_4k(&mut m, root, 0x80_0040_0000 + k * 4096, f, Perm::USER_RW).unwrap();
        }
        assert!(m.free_count() < baseline - 3);
        destroy_user_space(&mut m, root);
        assert_eq!(m.free_count(), baseline); // sem vazamento de frames
        assert!(m.is_allocated(kpdpt)); // tabela compartilhada do kernel intacta
    }

    // ---- C16: ligacao com o modelo C5 (mem::vmm) ----

    #[test]
    fn c16_perm_round_trips_through_model_flags() {
        for p in [Perm::KERNEL_RX, Perm::KERNEL_RO, Perm::KERNEL_RW, Perm::USER_RX, Perm::USER_RO, Perm::USER_RW] {
            assert_eq!(Perm::from_model(p.model()), Some(p));
            assert!(validate_mapping(VirtAddr(0x1000), PhysAddr(0x2000), PageSize::Size4KiB, p.model()).is_ok(), "{:?} respeita W^X", p);
        }
        assert_eq!(Perm::from_model(MapFlags::READ.union(MapFlags::GLOBAL)), None);
    }

    #[test]
    fn c16_model_backend_maps_real_tables_and_refuses_w_plus_x() {
        let mut m = Arena::new(32);
        let root = m.alloc_frame().unwrap();
        let data = m.alloc_frame().unwrap();
        let va = 0x80_0000_0000u64;
        {
            let mut pt = ModelPageTables { mem: &mut m, root };
            let rw = MapFlags::READ.union(MapFlags::WRITE).union(MapFlags::USER);
            assert_eq!(pt.map_page(VirtAddr(va), PhysAddr(data), PageSize::Size4KiB, rw), Ok(()));
            let wx = MapFlags::WRITE.union(MapFlags::EXECUTE).union(MapFlags::USER);
            assert_eq!(pt.map_page(VirtAddr(va + 0x1000), PhysAddr(data), PageSize::Size4KiB, wx), Err(MapError::Policy));
            assert_eq!(pt.map_page(VirtAddr(va + 0x10), PhysAddr(data), PageSize::Size4KiB, rw), Err(MapError::Misaligned));
            assert_eq!(pt.map_page(VirtAddr(va), PhysAddr(data), PageSize::Size2MiB, rw), Err(MapError::Policy));
        }
        let t = translate(&m, root, va).unwrap();
        assert_eq!((t.phys, t.perm), (data, Perm::USER_RW));
        assert_eq!(translate(&m, root, va + 0x1000), None, "W+X nunca chegou as tabelas");
        let mut pt = ModelPageTables { mem: &mut m, root };
        assert_eq!(pt.unmap_page(VirtAddr(va), PageSize::Size4KiB), Ok(()));
        assert_eq!(translate(&m, root, va), None);
    }
}
