//! ISO9660 somente leitura, com nomes Joliet (UTF-16) ou Rock Ridge (NM); sem eles usa os nomes ISO simples.
use crate::cache::Cache;
use crate::{fold, from_utf16, le32, split_path, Block, Entry, Fs, FsError, Res};
use alloc::{string::String, vec, vec::Vec};

const LB: usize = 2048;

#[derive(Clone, Debug)]
struct Node { extent: u32, size: u32, dir: bool }

pub struct Iso {
    base: u64,
    root: Node,
    joliet: bool,
    label: String,
    total_lb: u64,
    cache: Cache,
}

/// `true` se ha um descritor ISO9660 ("CD001") no setor 16 logico a partir de `start`.
pub fn looks_like_iso(b: &mut dyn Block, start: u64) -> bool {
    let bs = b.block_size() as u64;
    if bs == 0 || LB as u64 % bs != 0 { return false; }
    let spl = LB as u64 / bs;
    let mut v = Vec::new();
    b.read(start + 16 * spl, 1, &mut v).is_ok() && v.len() >= 6 && &v[1..6] == b"CD001"
}

impl Iso {
    pub fn mount(b: &mut dyn Block, start: u64, len: u64) -> Res<Iso> {
        let bs = b.block_size() as u64;
        if bs == 0 || LB as u64 % bs != 0 { return Err(FsError::Corrupt("tamanho de setor incompativel com ISO9660")); }
        let spl = LB as u64 / bs;
        let mut pvd: Option<Vec<u8>> = None;
        let mut svd: Option<Vec<u8>> = None;
        for i in 16..48u64 {
            let mut v = Vec::new();
            b.read(start + i * spl, spl as u32, &mut v)?;
            if v.len() < LB || &v[1..6] != b"CD001" { break; }
            match v[0] {
                1 if pvd.is_none() => pvd = Some(v.clone()),
                2 if svd.is_none() && (&v[88..91] == b"%/@" || &v[88..91] == b"%/C" || &v[88..91] == b"%/E") => svd = Some(v.clone()),
                255 => break,
                _ => {}
            }
        }
        let pvd = pvd.ok_or(FsError::Corrupt("sem descritor primario ISO9660"))?;
        let (d, joliet) = match &svd { Some(s) => (s, true), None => (&pvd, false) };
        let rec = &d[156..190];
        let root = Node { extent: le32(rec, 2), size: le32(rec, 10), dir: true };
        let total_lb = le32(&pvd, 80) as u64;
        let lab = &pvd[40..72];
        let label: String = lab.iter().map(|&c| c as char).collect::<String>().trim_matches(|c| c == ' ' || c == '\0').into();
        if total_lb == 0 || total_lb * spl > len.max(total_lb * spl) { return Err(FsError::Corrupt("ISO9660 invalida")); }
        Ok(Iso { base: start, root, joliet, label, total_lb, cache: Cache::new() })
    }

    fn read_bytes(&mut self, b: &mut dyn Block, extent: u32, off: u64, out: &mut [u8]) -> Res<()> {
        let bs = b.block_size() as u64;
        let abs = extent as u64 * LB as u64 + off;
        let (s0, s1) = (abs / bs, (abs + out.len() as u64 - 1) / bs);
        let mut buf = vec![0u8; (s1 - s0 + 1) as usize * bs as usize];
        self.cache.read(b, self.base + s0, (s1 - s0 + 1) as u32, &mut buf)?;
        let o = (abs - s0 * bs) as usize;
        out.copy_from_slice(&buf[o..o + out.len()]);
        Ok(())
    }

    fn dir_entries(&mut self, b: &mut dyn Block, d: &Node) -> Res<Vec<(String, Node)>> {
        if d.size as usize > 16 << 20 || d.extent as u64 >= self.total_lb.max(1) * 2 { return Err(FsError::Corrupt("pasta ISO9660 invalida")); }
        let mut buf = vec![0u8; d.size as usize];
        if !buf.is_empty() { self.read_bytes(b, d.extent, 0, &mut buf)?; }
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < buf.len() {
            let l = buf[i] as usize;
            if l == 0 { i = (i / LB + 1) * LB; continue; } // preenchimento ate o fim do bloco
            if l < 34 || i + l > buf.len() { break; }
            let r = &buf[i..i + l];
            i += l;
            let nlen = r[32] as usize;
            if 33 + nlen > l { continue; }
            let raw = &r[33..33 + nlen];
            if nlen == 1 && (raw[0] == 0 || raw[0] == 1) { continue; }
            let flags = r[25];
            let mut name = if self.joliet {
                let u: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                from_utf16(&u)
            } else { raw.iter().map(|&c| c as char).collect() };
            if let Some(p) = name.rfind(';') { name.truncate(p); }
            if name.ends_with('.') { name.pop(); }
            if !self.joliet {
                // Rock Ridge: entrada NM no campo de uso do sistema
                let sua = &r[(33 + nlen + (1 - nlen % 2) * 1 ).min(l)..];
                let mut rr = String::new();
                let mut j = 0;
                while j + 4 <= sua.len() {
                    let (sig, sl) = (&sua[j..j + 2], sua[j + 2] as usize);
                    if sl < 4 || j + sl > sua.len() { break; }
                    if sig == b"NM" && sl > 5 { rr.extend(sua[j + 5..j + sl].iter().map(|&c| c as char)); }
                    j += sl;
                }
                if !rr.is_empty() { name = rr; }
            }
            if name.is_empty() { continue; }
            out.push((name, Node { extent: le32(r, 2), size: le32(r, 10), dir: flags & 2 != 0 }));
        }
        Ok(out)
    }
    fn lookup(&mut self, b: &mut dyn Block, path: &str) -> Res<Node> {
        let mut cur = self.root.clone();
        for comp in split_path(path) {
            if !cur.dir { return Err(FsError::NotDir); }
            let want = fold(comp);
            cur = self.dir_entries(b, &cur)?.into_iter().find(|(n, _)| fold(n) == want).ok_or(FsError::NotFound)?.1;
        }
        Ok(cur)
    }
}

impl Fs for Iso {
    fn kind(&self) -> &'static str { "ISO9660" }
    fn label(&self) -> String { self.label.clone() }
    fn writable(&self) -> bool { false }
    fn list(&mut self, b: &mut dyn Block, path: &str) -> Res<Vec<Entry>> {
        let d = self.lookup(b, path)?;
        if !d.dir { return Err(FsError::NotDir); }
        Ok(self.dir_entries(b, &d)?.into_iter().map(|(name, n)| Entry { name, dir: n.dir, size: if n.dir { 0 } else { n.size as u64 } }).collect())
    }
    fn stat(&mut self, b: &mut dyn Block, path: &str) -> Res<(bool, u64)> { let n = self.lookup(b, path)?; Ok((n.dir, n.size as u64)) }
    fn read(&mut self, b: &mut dyn Block, path: &str, offset: u64, buf: &mut [u8]) -> Res<usize> {
        let n = self.lookup(b, path)?;
        if n.dir { return Err(FsError::IsDir); }
        if offset >= n.size as u64 || buf.is_empty() { return Ok(0); }
        let take = (buf.len() as u64).min(n.size as u64 - offset) as usize;
        self.read_bytes(b, n.extent, offset, &mut buf[..take])?;
        Ok(take)
    }
    fn create(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn write(&mut self, _: &mut dyn Block, _: &str, _: u64, _: &[u8]) -> Res<usize> { Err(FsError::ReadOnly) }
    fn mkdir(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn unlink(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn rmdir(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn sync(&mut self, _: &mut dyn Block) -> Res<()> { Ok(()) }
}
