//! exFAT somente leitura.
use crate::cache::Cache;
use crate::{fold, from_utf16, le16, le32, le64, split_path, Block, Entry, Fs, FsError, Res};
use alloc::{string::String, vec, vec::Vec};

#[derive(Clone, Debug)]
struct Node { first: u32, size: u64, dir: bool, contiguous: bool }

pub struct Exfat {
    base: u64,
    bps: usize,
    spc: u32,
    fat_off: u64,
    fat_len: u64,
    heap_off: u64,
    clusters: u32,
    root: u32,
    label: String,
    cache: Cache,
}

impl Exfat {
    pub fn mount(b: &mut dyn Block, base: u64, len: u64) -> Res<Exfat> {
        let mut s = Vec::new();
        b.read(base, 1, &mut s)?;
        if s.len() < 512 || &s[3..11] != b"EXFAT   " || s[510] != 0x55 || s[511] != 0xAA { return Err(FsError::Corrupt("nao e exFAT")); }
        let (bs, cs) = (s[108] as u32, s[109] as u32);
        if !(9..=12).contains(&bs) || cs > 25 || bs + cs > 25 { return Err(FsError::Corrupt("geometria exFAT invalida")); }
        if (1u64 << bs) != b.block_size() as u64 { return Err(FsError::Corrupt("setor exFAT diferente do dispositivo")); }
        let total = le64(&s, 72);
        if total == 0 || total > len { return Err(FsError::Corrupt("volume exFAT maior que a particao")); }
        let (fat_off, fat_len, heap_off, clusters, root) = (le32(&s, 80) as u64, le32(&s, 84) as u64, le32(&s, 88) as u64, le32(&s, 92), le32(&s, 96));
        if clusters == 0 || root < 2 || root >= clusters + 2 || heap_off >= total { return Err(FsError::Corrupt("campos exFAT invalidos")); }
        let mut f = Exfat { base, bps: 1 << bs, spc: 1 << cs, fat_off, fat_len, heap_off, clusters, root, label: String::new(), cache: Cache::new() };
        let rn = Node { first: root, size: 0, dir: true, contiguous: false };
        if let Ok(buf) = f.read_all(b, &rn) {
            for e in buf.chunks_exact(32) {
                if e[0] == 0 { break; }
                if e[0] == 0x83 { let n = (e[1] as usize).min(11); let u: Vec<u16> = (0..n).map(|i| le16(e, 2 + i * 2)).collect(); f.label = from_utf16(&u); break; }
            }
        }
        Ok(f)
    }
    fn cb(&self) -> usize { self.spc as usize * self.bps }
    fn valid(&self, c: u32) -> bool { c >= 2 && c < self.clusters + 2 }
    fn lba(&self, c: u32) -> u64 { self.heap_off + (c as u64 - 2) * self.spc as u64 }
    fn rd(&mut self, b: &mut dyn Block, rel: u64, count: u32) -> Res<Vec<u8>> {
        let mut v = vec![0u8; count as usize * self.bps];
        self.cache.read(b, self.base + rel, count, &mut v)?;
        Ok(v)
    }
    fn next(&mut self, b: &mut dyn Block, c: u32) -> Res<Option<u32>> {
        let off = c as u64 * 4;
        let sec = off / self.bps as u64;
        if sec >= self.fat_len { return Err(FsError::Corrupt("cluster fora da FAT")); }
        let s = self.rd(b, self.fat_off + sec, 1)?;
        let v = le32(&s, (off % self.bps as u64) as usize);
        if v >= 0xFFFF_FFF8 { return Ok(None); }
        if !self.valid(v) { return Err(FsError::Corrupt("cadeia exFAT invalida")); }
        Ok(Some(v))
    }
    fn cluster_at(&mut self, b: &mut dyn Block, n: &Node, k: u32) -> Res<Option<u32>> {
        if n.first == 0 { return Ok(None); }
        if n.contiguous { let c = n.first + k; return Ok(if self.valid(c) { Some(c) } else { None }); }
        let mut c = n.first;
        for _ in 0..k { match self.next(b, c)? { Some(x) => c = x, None => return Ok(None) } }
        Ok(Some(c))
    }
    fn read_all(&mut self, b: &mut dyn Block, n: &Node) -> Res<Vec<u8>> {
        let mut out = Vec::new();
        let mut c = n.first;
        let mut guard = 0u32;
        loop {
            if !self.valid(c) { break; }
            let d = self.rd(b, self.lba(c), self.spc)?;
            out.extend_from_slice(&d);
            guard += 1;
            if guard > self.clusters || out.len() > 64 << 20 { break; }
            if n.contiguous { if (guard as u64) * self.cb() as u64 >= n.size.max(1) { break; } c += 1; } else { match self.next(b, c)? { Some(x) => c = x, None => break } }
        }
        Ok(out)
    }
    fn dir_entries(&mut self, b: &mut dyn Block, dir: &Node) -> Res<Vec<(String, Node)>> {
        let buf = self.read_all(b, dir)?;
        let mut out = Vec::new();
        let mut i = 0;
        while i + 32 <= buf.len() {
            let e = &buf[i * 1..i + 32];
            if e[0] == 0 { break; }
            if e[0] == 0x85 {
                let cnt = e[1] as usize;
                let attr = le16(e, 4);
                if i + 32 * (cnt + 1) > buf.len() || cnt < 2 { i += 32; continue; }
                let st = &buf[i + 32..i + 64];
                if st[0] != 0xC0 { i += 32; continue; }
                let nlen = st[3] as usize;
                let mut u: Vec<u16> = Vec::new();
                for k in 2..=cnt { let ne = &buf[i + 32 * k..i + 32 * k + 32]; if ne[0] != 0xC1 { break; } for j in 0..15 { u.push(le16(ne, 2 + j * 2)); } }
                u.truncate(nlen);
                let hidden = attr & 0x06 != 0;
                if !hidden {
                    out.push((from_utf16(&u), Node { first: le32(st, 20), size: le64(st, 24), dir: attr & 0x10 != 0, contiguous: st[1] & 2 != 0 }));
                }
                i += 32 * (cnt + 1);
                continue;
            }
            i += 32;
        }
        Ok(out)
    }
    fn lookup(&mut self, b: &mut dyn Block, path: &str) -> Res<Node> {
        let mut cur = Node { first: self.root, size: 0, dir: true, contiguous: false };
        for comp in split_path(path) {
            if !cur.dir { return Err(FsError::NotDir); }
            let want = fold(comp);
            let ents = self.dir_entries(b, &cur)?;
            cur = ents.into_iter().find(|(n, _)| fold(n) == want).ok_or(FsError::NotFound)?.1;
        }
        Ok(cur)
    }
}

impl Fs for Exfat {
    fn kind(&self) -> &'static str { "exFAT" }
    fn label(&self) -> String { self.label.clone() }
    fn writable(&self) -> bool { false }
    fn list(&mut self, b: &mut dyn Block, path: &str) -> Res<Vec<Entry>> {
        let d = self.lookup(b, path)?;
        if !d.dir { return Err(FsError::NotDir); }
        Ok(self.dir_entries(b, &d)?.into_iter().map(|(name, n)| Entry { name, dir: n.dir, size: if n.dir { 0 } else { n.size } }).collect())
    }
    fn stat(&mut self, b: &mut dyn Block, path: &str) -> Res<(bool, u64)> { let n = self.lookup(b, path)?; Ok((n.dir, n.size)) }
    fn read(&mut self, b: &mut dyn Block, path: &str, offset: u64, buf: &mut [u8]) -> Res<usize> {
        let n = self.lookup(b, path)?;
        if n.dir { return Err(FsError::IsDir); }
        if offset >= n.size || buf.is_empty() { return Ok(0); }
        let take = (buf.len() as u64).min(n.size - offset) as usize;
        let cb = self.cb() as u64;
        let (mut off, mut done) = (offset, 0usize);
        while done < take {
            let c = self.cluster_at(b, &n, (off / cb) as u32)?.ok_or(FsError::Corrupt("arquivo exFAT truncado"))?;
            let within = (off % cb) as usize;
            let len = (cb as usize - within).min(take - done);
            let (s0, s1) = (within / self.bps, (within + len - 1) / self.bps);
            let d = self.rd(b, self.lba(c) + s0 as u64, (s1 - s0 + 1) as u32)?;
            let o = within - s0 * self.bps;
            buf[done..done + len].copy_from_slice(&d[o..o + len]);
            done += len; off += len as u64;
        }
        Ok(done)
    }
    fn create(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn write(&mut self, _: &mut dyn Block, _: &str, _: u64, _: &[u8]) -> Res<usize> { Err(FsError::ReadOnly) }
    fn mkdir(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn unlink(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn rmdir(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn sync(&mut self, _: &mut dyn Block) -> Res<()> { Ok(()) }
}
