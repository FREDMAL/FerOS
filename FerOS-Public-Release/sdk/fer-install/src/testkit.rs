//! Disco esparso na memória para os testes (um disco de 2 GiB só ocupa os setores escritos).
use crate::Block;
use alloc::{collections::BTreeMap, string::String, vec::Vec};

pub struct SparseDisk { pub total: u64, pub sectors: BTreeMap<u64, [u8; 512]>, pub writes: u64, pub fail_after: Option<u64> }
impl SparseDisk {
    pub fn new(total: u64) -> Self { SparseDisk { total, sectors: BTreeMap::new(), writes: 0, fail_after: None } }
}
impl Block for SparseDisk {
    fn block_size(&self) -> u32 { 512 }
    fn blocks(&self) -> u64 { self.total }
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
        if lba + count as u64 > self.total { return Err("fora do disco".into()); }
        for l in lba..lba + count as u64 { out.extend_from_slice(self.sectors.get(&l).unwrap_or(&[0; 512])); }
        Ok(())
    }
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String> {
        if data.len() % 512 != 0 || lba + (data.len() / 512) as u64 > self.total { return Err("escrita invalida".into()); }
        if let Some(n) = self.fail_after { if self.writes >= n { return Err("disco removido".into()); } }
        self.writes += 1;
        for (i, c) in data.chunks(512).enumerate() {
            let l = lba + i as u64;
            if c.iter().all(|&x| x == 0) { self.sectors.remove(&l); } else { self.sectors.insert(l, c.try_into().unwrap()); }
        }
        Ok(())
    }
}
