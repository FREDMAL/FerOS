//! C3.174 — Áreas do Kernel Kit (`create_area`, `clone_area`, `delete_area`, `area_for`, `get_area_info`).
//!
//! Uma área é memória mapeada num team; `clone_area` mapeia a MESMA memória física em outro team, com um id próprio
//! (como no BeOS). É o que os pipelines produtor/consumidor usam para trocar dados grandes sem cópia: o Media Kit
//! manda pela porta só o id do buffer; os pixels/amostras ficam na área compartilhada.
//!
//! Esta tabela guarda só os metadados (ids, nomes, team, proteção, origem). As páginas físicas e os mapeamentos vêm
//! da `ShmTable` (C3.126), que já mapeia no MESMO endereço virtual em todos os processos e libera os frames quando o
//! último dono sai.
use super::{KitError, Name};

pub const MAX_AREAS: usize = 128;
pub const B_READ_AREA: u32 = 1;
pub const B_WRITE_AREA: u32 = 2;
/// Outro team pode clonar (extensão Haiku; no BeOS qualquer team clonava).
pub const B_CLONEABLE_AREA: u32 = 0x100;
/// Maior área (páginas): limite da `ShmTable` (16 MiB contíguos).
pub const MAX_AREA_PAGES: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub id: i32,
    pub team: u32,
    pub name: Name,
    pub address: u64,
    pub pages: u32,
    pub protection: u32,
    /// Id da área original (a própria, se não é clone).
    pub source: i32,
}

pub struct AreaTable { areas: [Option<Area>; MAX_AREAS], generation: i32 }

impl Default for AreaTable { fn default() -> Self { Self::new() } }

impl AreaTable {
    pub const fn new() -> Self { AreaTable { areas: [None; MAX_AREAS], generation: 0 } }

    fn idx(&self, id: i32) -> Result<usize, KitError> {
        if id <= 0 { return Err(KitError::BadAreaId); }
        let i = id as usize % MAX_AREAS;
        match &self.areas[i] { Some(a) if a.id == id => Ok(i), _ => Err(KitError::BadAreaId) }
    }
    pub fn get(&self, id: i32) -> Result<&Area, KitError> { self.idx(id).map(|i| self.areas[i].as_ref().unwrap()) }
    pub fn iter(&self) -> impl Iterator<Item = &Area> { self.areas.iter().flatten() }

    fn new_id(&mut self, i: usize) -> i32 {
        self.generation = self.generation.wrapping_add(1).max(1);
        let id = ((self.generation as i64 % (i32::MAX as i64 / MAX_AREAS as i64)) * MAX_AREAS as i64 + i as i64) as i32;
        if id <= 0 { i as i32 + MAX_AREAS as i32 } else { id }
    }

    pub fn validate_new(&self, pages: u32, protection: u32) -> Result<(), KitError> {
        if pages == 0 || pages > MAX_AREA_PAGES { return Err(KitError::BadValue); }
        if protection & (B_READ_AREA | B_WRITE_AREA) == 0 { return Err(KitError::BadValue); }
        if self.areas.iter().all(|a| a.is_some()) { return Err(KitError::NoMemory); }
        Ok(())
    }

    /// Registra uma área recém-mapeada em `address`.
    pub fn insert(&mut self, team: u32, name: Name, address: u64, pages: u32, protection: u32, source: Option<i32>) -> Result<i32, KitError> {
        let i = self.areas.iter().position(|a| a.is_none()).ok_or(KitError::NoMemory)?;
        let id = self.new_id(i);
        self.areas[i] = Some(Area { id, team, name, address, pages, protection, source: source.unwrap_or(id) });
        Ok(id)
    }

    /// Pode `team` clonar `source`? Devolve a área de origem. O mesmo team não pode mapear a mesma memória duas vezes
    /// (o endereço é o mesmo em todos os processos).
    pub fn can_clone(&self, team: u32, source: i32) -> Result<Area, KitError> {
        let a = *self.get(source)?;
        if a.team != team && a.protection & B_CLONEABLE_AREA == 0 { return Err(KitError::NotAllowed); }
        if self.iter().any(|x| x.team == team && x.address == a.address) { return Err(KitError::NotAllowed); }
        Ok(a)
    }

    /// Remove a área (do próprio team). Devolve o que o kernel precisa desmapear.
    pub fn remove(&mut self, team: u32, id: i32) -> Result<Area, KitError> {
        let i = self.idx(id)?;
        let a = self.areas[i].unwrap();
        if team != 0 && a.team != team { return Err(KitError::NotAllowed); }
        self.areas[i] = None;
        Ok(a)
    }

    /// `area_for(address)`: a área do team que contém o endereço.
    pub fn area_for(&self, team: u32, addr: u64) -> Option<i32> {
        self.iter().find(|a| a.team == team && addr >= a.address && addr < a.address + a.pages as u64 * 4096).map(|a| a.id)
    }

    /// Team terminou: esquece as áreas dele (as páginas a `ShmTable` libera com o último dono).
    pub fn team_died(&mut self, team: u32) -> usize {
        let mut n = 0;
        for a in self.areas.iter_mut() { if a.is_some_and(|x| x.team == team) { *a = None; n += 1; } }
        n
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::kobj::name;

    #[test]
    fn clones_get_their_own_id_and_permissions_are_enforced() {
        let mut t = AreaTable::new();
        assert_eq!(t.validate_new(0, B_READ_AREA), Err(KitError::BadValue));
        assert_eq!(t.validate_new(1, 0), Err(KitError::BadValue));
        let a = t.insert(1, name("buffers"), 0x1000_0000, 8, B_READ_AREA | B_WRITE_AREA | B_CLONEABLE_AREA, None).unwrap();
        let p = t.insert(1, name("privada"), 0x1000_8000, 1, B_READ_AREA | B_WRITE_AREA, None).unwrap();
        assert_eq!(t.can_clone(2, p), Err(KitError::NotAllowed), "nao clonavel por outro team");
        let src = t.can_clone(2, a).unwrap();
        let c = t.insert(2, name("clone"), src.address, src.pages, B_READ_AREA, Some(a)).unwrap();
        assert_ne!(c, a);
        assert_eq!(t.get(c).unwrap().source, a);
        assert_eq!(t.can_clone(2, a), Err(KitError::NotAllowed), "o mesmo team nao mapeia duas vezes");
        assert_eq!(t.area_for(2, 0x1000_0000 + 5000), Some(c));
        assert_eq!(t.area_for(2, 0x1000_8000), None);
        assert_eq!(t.remove(2, a), Err(KitError::NotAllowed));
        assert_eq!(t.remove(2, c).unwrap().address, 0x1000_0000);
        assert_eq!(t.team_died(1), 2);
        assert!(t.get(a).is_err());
    }
}
