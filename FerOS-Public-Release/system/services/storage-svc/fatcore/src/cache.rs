//! Janela de leitura de setores (leituras sequenciais viram transferencias grandes no USB) com escrita direta (write-through).
use crate::{Block, FsError, Res};
use alloc::vec::Vec;

const WIN_BYTES: usize = 64 * 1024;

#[derive(Default)]
pub struct Cache {
    lba: u64,
    n: u32,
    data: Vec<u8>,
}

impl Cache {
    pub fn new() -> Cache { Cache::default() }
    pub fn invalidate(&mut self) { self.n = 0; self.data.clear(); }

    /// Le `count` setores a partir de `lba` (absoluto no dispositivo) para `out` (que deve ter `count * bs` bytes).
    pub fn read(&mut self, b: &mut dyn Block, lba: u64, count: u32, out: &mut [u8]) -> Res<()> {
        let bs = b.block_size() as usize;
        if out.len() != count as usize * bs { return Err(FsError::Corrupt("buffer de leitura com tamanho errado")); }
        if lba + count as u64 > b.blocks() { return Err(FsError::Io("leitura alem do fim do dispositivo".into())); }
        if self.n > 0 && lba >= self.lba && lba + count as u64 <= self.lba + self.n as u64 {
            let o = (lba - self.lba) as usize * bs;
            out.copy_from_slice(&self.data[o..o + out.len()]);
            return Ok(());
        }
        let win = (WIN_BYTES / bs) as u32;
        if count >= win {
            self.invalidate();
            let mut v = Vec::with_capacity(out.len());
            let mut done = 0u32;
            while done < count { let n = (count - done).min(win); b.read(lba + done as u64, n, &mut v)?; done += n; }
            out.copy_from_slice(&v);
            return Ok(());
        }
        let n = win.min((b.blocks() - lba).min(u32::MAX as u64) as u32);
        let mut v = Vec::with_capacity(n as usize * bs);
        b.read(lba, n, &mut v)?;
        if v.len() != n as usize * bs { return Err(FsError::Io("leitura curta do dispositivo".into())); }
        out.copy_from_slice(&v[..out.len()]);
        self.lba = lba; self.n = n; self.data = v;
        Ok(())
    }

    /// Escreve direto no dispositivo e atualiza a janela se ela cobre o trecho.
    pub fn write(&mut self, b: &mut dyn Block, lba: u64, data: &[u8]) -> Res<()> {
        let bs = b.block_size() as usize;
        if data.len() % bs != 0 { return Err(FsError::Corrupt("escrita fora do tamanho de setor")); }
        let count = (data.len() / bs) as u64;
        if lba + count > b.blocks() { return Err(FsError::Io("escrita alem do fim do dispositivo".into())); }
        b.write(lba, data)?;
        let (w0, w1) = (self.lba, self.lba + self.n as u64);
        if self.n > 0 && lba < w1 && lba + count > w0 {
            let (s, e) = (lba.max(w0), (lba + count).min(w1));
            let (src, dst) = (((s - lba) as usize) * bs, ((s - w0) as usize) * bs);
            let len = ((e - s) as usize) * bs;
            self.data[dst..dst + len].copy_from_slice(&data[src..src + len]);
        }
        Ok(())
    }
}
