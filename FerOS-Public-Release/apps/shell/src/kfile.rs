//! C22.5: arquivo do disco do sistema lido **aos pedaços**, com cache de blocos (o mesmo jeito do pendrive).
//!
//! Antes, abrir um vídeo (ou uma música, ou ler o cabeçalho de um vídeo para a biblioteca) lia o arquivo INTEIRO para a
//! RAM, de uma vez, no fio da interface — do tempo em que a raiz do sistema era a memória e o kernel só lia arquivos em
//! sequência. Com o FerOS instalado, `/downloads` e `/videos` estão no NextFS do disco (eMMC/SSD): um vídeo de 100 MB
//! levava segundos para começar, com a tela parada. O NextFS lê a partir de qualquer posição (`lseek`), então agora só o
//! pedaço que o demuxer/decodificador pede é lido, quando ele pede.
use alloc::vec::Vec;
use fer_rt::sys;
use mp3core::Source;

/// Blocos de 64 KiB, até 32 no cache (2 MiB). Pequenos de propósito: o som de um MP4 vem em pedaços de poucos KB
/// espalhados entre os quadros do vídeo (num H.264 de 6 Mbit/s, ~6 blocos diferentes por segundo de áudio); com blocos de
/// 256 KiB o som sozinho lia 1,5 MB do disco por segundo.
pub const BLOCK: u64 = 64 << 10;
const BLOCKS: usize = 32;
const SEEK_SET: u64 = 0;

pub struct KFile { fd: i64, len: u64, cache: Vec<(u64, Vec<u8>, u64)>, tick: u64, pub reads: u32 }

impl KFile {
    /// Abre `path` (arquivo do sistema). `None` se não existe ou é vazio.
    pub fn open(path: &str) -> Option<KFile> {
        let (_, len) = sys::stat(path).ok()?;
        if len == 0 { return None; }
        let fd = sys::open(path, fer_rt::abi::O_READ);
        if fd < 0 { return None; }
        Some(KFile { fd, len, cache: Vec::new(), tick: 0, reads: 0 })
    }

    /// Lê direto em `buf` a partir de `off`, sem passar pelo cache (o FerMedia já pede blocos grandes e guarda os seus).
    pub fn read_direct(&mut self, off: u64, buf: &mut [u8]) -> usize {
        if off >= self.len || buf.is_empty() { return 0; }
        let want = (buf.len() as u64).min(self.len - off) as usize;
        if sys::lseek(self.fd as u64, off as i64, SEEK_SET) != off as i64 { return 0; }
        let mut got = 0;
        while got < want {
            let n = sys::read(self.fd as u64, &mut buf[got..want]);
            if n <= 0 { break; }
            got += n as usize;
        }
        self.reads += 1;
        got
    }

    fn block(&mut self, b: u64) -> Option<usize> {
        if let Some(i) = self.cache.iter().position(|c| c.0 == b) { return Some(i); }
        let start = b * BLOCK;
        if start >= self.len { return None; }
        let want = BLOCK.min(self.len - start) as usize;
        let mut v = if self.cache.len() >= BLOCKS {
            let k = (0..self.cache.len()).min_by_key(|&k| self.cache[k].2).unwrap();
            let mut v = self.cache.swap_remove(k).1; v.clear(); v
        } else { Vec::new() };
        v.resize(want, 0);
        if sys::lseek(self.fd as u64, start as i64, SEEK_SET) != start as i64 { return None; }
        let mut got = 0;
        while got < want {
            let n = sys::read(self.fd as u64, &mut v[got..]);
            if n <= 0 { break; }
            got += n as usize;
        }
        v.truncate(got);
        if got == 0 { return None; }
        self.reads += 1;
        self.cache.push((b, v, self.tick));
        Some(self.cache.len() - 1)
    }
}

impl Source for KFile {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let mut done = 0;
        while done < buf.len() {
            let pos = off + done as u64;
            if pos >= self.len { break; }
            let b = pos / BLOCK;
            self.tick += 1;
            let Some(i) = self.block(b) else { break };
            self.cache[i].2 = self.tick;
            let blk = &self.cache[i].1;
            let o = (pos - b * BLOCK) as usize;
            if o >= blk.len() { break; }
            let n = (blk.len() - o).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&blk[o..o + n]);
            done += n;
        }
        if done == 0 && off < self.len { return Err(()); }
        Ok(done)
    }
}

impl Drop for KFile {
    fn drop(&mut self) { if self.fd >= 0 { sys::close(self.fd as u64); self.fd = -1; } }
}
