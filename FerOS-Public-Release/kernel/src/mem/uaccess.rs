//! Acesso seguro a memoria de usuario.
//!
//! Regras (ABI): um ponteiro de usuario so e aceito se
//!  1. `[addr, addr+len)` nao da overflow e fica dentro da janela de usuario
//!     `[USER_BASE, USER_END)`;
//!  2. TODAS as paginas tocadas estao presentes e com U/S efetivo = 1 (kernel nunca
//!     e acessivel por engano);
//!  3. para escrita, o bit W efetivo tambem e 1 (paginas somente-leitura, como o
//!     codigo do processo, sao recusadas).
//! A validacao ocorre por varredura de tabelas antes de qualquer copia, de modo que
//! uma falha nao deixa copia parcial. Nao depende de SMAP; o kernel e single-core
//! sem preempcao durante a syscall, logo nao ha janela entre validar e copiar.
use crate::mem::paging::{translate, PhysMem, PAGE_SIZE};
use crate::fs::vfs::VfsError;

/// Janela de enderecos de usuario: exatamente o slot PML4[1] (512 GiB).
pub const USER_BASE: u64 = 0x0000_0080_0000_0000;
pub const USER_END: u64 = 0x0000_0100_0000_0000;

pub trait UserMem {
    fn check(&self, addr: u64, len: u64, write: bool) -> Result<(), VfsError>;
    fn read(&self, addr: u64, out: &mut [u8]) -> Result<(), VfsError>;
    fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), VfsError>;
}

/// Espaco de enderecos de um processo: memoria fisica + raiz (PML4) do processo.
pub struct UserSpace<'a, M: PhysMem> {
    pub mem: &'a mut M,
    pub root: u64,
}

impl<'a, M: PhysMem> UserSpace<'a, M> {
    pub fn new(mem: &'a mut M, root: u64) -> Self { Self { mem, root } }
}

impl<M: PhysMem> UserMem for UserSpace<'_, M> {
    fn check(&self, addr: u64, len: u64, write: bool) -> Result<(), VfsError> {
        if len == 0 { return Ok(()); }
        let end = addr.checked_add(len).ok_or(VfsError::Fault)?;
        if addr < USER_BASE || end > USER_END { return Err(VfsError::Fault); }
        let mut page = addr & !(PAGE_SIZE - 1);
        while page < end {
            match translate(&*self.mem, self.root, page) {
                Some(t) if t.perm.user && (!write || t.perm.write) => {}
                _ => return Err(VfsError::Fault),
            }
            page += PAGE_SIZE;
        }
        Ok(())
    }

    fn read(&self, addr: u64, out: &mut [u8]) -> Result<(), VfsError> {
        self.check(addr, out.len() as u64, false)?;
        let mut done = 0usize;
        while done < out.len() {
            let va = addr + done as u64;
            let t = translate(&*self.mem, self.root, va).ok_or(VfsError::Fault)?;
            let take = (out.len() - done).min((PAGE_SIZE - va % PAGE_SIZE) as usize);
            self.mem.read_bytes(t.phys, &mut out[done..done + take]);
            done += take;
        }
        Ok(())
    }

    fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), VfsError> {
        self.check(addr, data.len() as u64, true)?;
        let mut done = 0usize;
        while done < data.len() {
            let va = addr + done as u64;
            let t = translate(&*self.mem, self.root, va).ok_or(VfsError::Fault)?;
            let take = (data.len() - done).min((PAGE_SIZE - va % PAGE_SIZE) as usize);
            self.mem.write_bytes(t.phys, &data[done..done + take]);
            done += take;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::mem::paging::testmem::Arena;
    use crate::mem::paging::{map_4k, Perm};

    /// Espaco com uma pagina de cada tipo dentro da janela de usuario.
    fn setup() -> (Arena, u64) {
        let mut m = Arena::new(32);
        let root = m.alloc_frame().unwrap();
        for (i, perm) in [Perm::USER_RW, Perm::USER_RO, Perm::USER_RX].into_iter().enumerate() {
            let f = m.alloc_frame().unwrap();
            map_4k(&mut m, root, USER_BASE + i as u64 * 0x1000, f, perm).unwrap();
        }
        (m, root)
    }

    #[test]
    fn supervisor_pages_inside_user_window_are_rejected() {
        // Monta a pagina de kernel numa subarvore SEM bit U (como seria um mapeamento do kernel).
        let mut m = Arena::new(32);
        let root = m.alloc_frame().unwrap();
        let k = m.alloc_frame().unwrap();
        map_4k(&mut m, root, USER_BASE + 0x1000, k, Perm::KERNEL_RW).unwrap();
        let us = UserSpace::new(&mut m, root);
        assert_eq!(us.check(USER_BASE + 0x1000, 8, false), Err(VfsError::Fault));
        assert_eq!(us.check(USER_BASE + 0x1000, 8, true), Err(VfsError::Fault));
        let mut b = [0u8; 4];
        assert_eq!(us.read(USER_BASE + 0x1000, &mut b), Err(VfsError::Fault));
    }

    #[test]
    fn leaf_without_user_bit_under_user_tables_is_rejected() {
        // Intermediarias com U (arvore de usuario) mas folha supervisor: o bit da folha decide.
        let (mut m, root) = setup();
        let f = m.alloc_frame().unwrap();
        map_4k(&mut m, root, USER_BASE + 0x3000, f, Perm::KERNEL_RW).unwrap();
        let us = UserSpace::new(&mut m, root);
        assert_eq!(us.check(USER_BASE + 0x3000, 1, false), Err(VfsError::Fault));
        assert_eq!(us.check(USER_BASE, 1, false), Ok(())); // vizinha de usuario continua valida
    }

    #[test]
    fn read_only_and_unmapped_pages() {
        let (mut m, root) = setup();
        let mut us = UserSpace::new(&mut m, root);
        assert!(us.check(USER_BASE, 4096, true).is_ok()); // RW
        assert_eq!(us.check(USER_BASE + 0x1000, 1, true), Err(VfsError::Fault)); // RO: escrita recusada
        assert!(us.check(USER_BASE + 0x1000, 1, false).is_ok()); // RO: leitura ok
        assert_eq!(us.write(USER_BASE + 0x2000, b"x"), Err(VfsError::Fault)); // RX
        assert_eq!(us.check(USER_BASE + 0x4000, 1, false), Err(VfsError::Fault)); // nao mapeada
        // intervalo que cruza de pagina valida para nao mapeada falha por inteiro, sem copia parcial
        us.write(USER_BASE + 0xff0, &[1u8; 16]).unwrap();
        assert_eq!(us.write(USER_BASE + 0x2ff0, &[9u8; 32]), Err(VfsError::Fault));
        let mut b = [0u8; 16];
        us.read(USER_BASE + 0xff0, &mut b).unwrap();
        assert_eq!(b, [1u8; 16]);
    }

    #[test]
    fn range_arithmetic_edge_cases() {
        let (mut m, root) = setup();
        let us = UserSpace::new(&mut m, root);
        assert!(us.check(0, 0, true).is_ok()); // len 0 nunca toca memoria
        assert!(us.check(u64::MAX, 0, false).is_ok());
        assert_eq!(us.check(u64::MAX, 1, false), Err(VfsError::Fault)); // overflow
        assert_eq!(us.check(USER_BASE - 1, 2, false), Err(VfsError::Fault)); // comeca fora da janela
        assert_eq!(us.check(USER_END - 1, 2, false), Err(VfsError::Fault)); // termina fora da janela
        assert_eq!(us.check(USER_BASE, u64::MAX, false), Err(VfsError::Fault));
        assert_eq!(us.check(0xffff_8000_0000_0000, 8, false), Err(VfsError::Fault));
    }

    #[test]
    fn copy_roundtrip_across_page_boundary() {
        let mut m = Arena::new(32);
        let root = m.alloc_frame().unwrap();
        for i in 0..2 {
            let f = m.alloc_frame().unwrap();
            map_4k(&mut m, root, USER_BASE + i * 0x1000, f, Perm::USER_RW).unwrap();
        }
        let mut us = UserSpace::new(&mut m, root);
        let data: std::vec::Vec<u8> = (0..300u32).map(|x| x as u8).collect();
        us.write(USER_BASE + 0x1000 - 100, &data).unwrap(); // cruza a fronteira
        let mut out = std::vec![0u8; 300];
        us.read(USER_BASE + 0x1000 - 100, &mut out).unwrap();
        assert_eq!(out, data);
    }
}
