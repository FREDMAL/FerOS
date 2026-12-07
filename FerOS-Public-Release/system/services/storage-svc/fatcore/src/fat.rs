//! FAT12/FAT16/FAT32 com nomes longos (VFAT), leitura e escrita.
use crate::cache::Cache;
use crate::{fold, from_utf16, le16, le32, split_path, utf16_units, Block, Entry, Fs, FsError, Res};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::{format, string::String, vec, vec::Vec};

const A_HIDDEN: u8 = 0x02;
const A_SYSTEM: u8 = 0x04;
const A_VOL: u8 = 0x08;
const A_DIR: u8 = 0x10;
const A_ARCH: u8 = 0x20;
const A_LFN: u8 = 0x0F;
const MAX_FILE: u64 = 0xFFFF_FFFF;

#[derive(Clone, Debug)]
struct Node {
    /// Primeiro cluster (0 = raiz FAT16 se for pasta, ou arquivo vazio).
    first: u32,
    size: u32,
    dir: bool,
    /// Onde esta a entrada curta (setor relativo, deslocamento); `None` na raiz.
    slot: Option<(u64, usize)>,
}

#[derive(Clone, Debug)]
struct Item {
    name: String,
    short: [u8; 11],
    attr: u8,
    first: u32,
    size: u32,
    /// Todas as entradas (nomes longos + a curta): (setor relativo, deslocamento).
    slots: Vec<(u64, usize)>,
}

pub struct Fat {
    base: u64,
    kind: u8,
    bps: usize,
    spc: u32,
    rsv: u32,
    nfats: u32,
    spf: u32,
    root_cluster: u32,
    root_lba: u64,
    root_sectors: u32,
    data_start: u64,
    clusters: u32,
    label: String,
    cache: Cache,
    fat: BTreeMap<u32, Vec<u8>>,
    fat_dirty: BTreeSet<u32>,
    hint: u32,
    date: u16,
    time: u16,
    fsinfo: u32,
    dirty_flag: bool,
    node_cache: Option<(String, Node)>,
    chain_pos: Option<(u32, u32, u32)>,
}

fn short_char_ok(c: char) -> bool { c.is_ascii_uppercase() || c.is_ascii_digit() || "$%'-_@~`!(){}^#&".contains(c) }
fn lfn_char_ok(c: char) -> bool { !(c < ' ' || "\\/:*?\"<>|".contains(c) || c == '\u{7f}') }

fn lfn_checksum(short: &[u8; 11]) -> u8 {
    let mut s = 0u8;
    for &c in short { s = (s >> 1).wrapping_add((s & 1) << 7).wrapping_add(c); }
    s
}

fn short_to_string(short: &[u8; 11], ntres: u8) -> String {
    let conv = |b: &[u8], lower: bool| -> String {
        let mut s: String = b.iter().map(|&c| if c == 0x05 { '\u{e5}' } else { c as char }).collect();
        while s.ends_with(' ') { s.pop(); }
        if lower { s.to_lowercase() } else { s }
    };
    let base = conv(&short[0..8], ntres & 0x08 != 0);
    let ext = conv(&short[8..11], ntres & 0x10 != 0);
    if ext.is_empty() { base } else { format!("{}.{}", base, ext) }
}

impl Fat {
    pub fn mount(b: &mut dyn Block, base: u64, len: u64) -> Res<Fat> {
        let mut s = Vec::new();
        b.read(base, 1, &mut s)?;
        if s.len() < 512 || s[510] != 0x55 || s[511] != 0xAA { return Err(FsError::Corrupt("sem assinatura 55AA")); }
        if s[0] != 0xEB && s[0] != 0xE9 { return Err(FsError::Corrupt("sem salto de boot")); }
        let bps = le16(&s, 11) as usize;
        if !matches!(bps, 512 | 1024 | 2048 | 4096) || bps != b.block_size() as usize { return Err(FsError::Corrupt("bytes por setor diferente do dispositivo")); }
        let spc = s[13] as u32;
        let rsv = le16(&s, 14) as u32;
        let nfats = s[16] as u32;
        let root_ent = le16(&s, 17) as u32;
        let total = if le16(&s, 19) != 0 { le16(&s, 19) as u64 } else { le32(&s, 32) as u64 };
        let spf = if le16(&s, 22) != 0 { le16(&s, 22) as u32 } else { le32(&s, 36) };
        if spc == 0 || !spc.is_power_of_two() || spc > 128 || rsv == 0 || !(1..=2).contains(&nfats) || spf == 0 || total == 0 { return Err(FsError::Corrupt("BPB invalido")); }
        if total > len { return Err(FsError::Corrupt("o sistema de arquivos e maior que a particao")); }
        let root_sectors = (root_ent * 32).div_ceil(bps as u32);
        let meta = rsv as u64 + nfats as u64 * spf as u64 + root_sectors as u64;
        if meta >= total { return Err(FsError::Corrupt("metadados maiores que o volume")); }
        let clusters = ((total - meta) / spc as u64) as u32;
        // C22: a contagem de clusters decide (especificação), MAS um volume com cara de FAT32 (sem raiz fixa e com o
        // tamanho da FAT no campo de 32 bits) é FAT32 mesmo pequeno: é o que `mkfs.fat -F 32` e o `mformat -F` gravam
        // num pendrive pequeno, e o Linux e o Windows o leem assim (antes saía "FAT16" com rótulo e raiz errados)
        let fat32_shape = root_ent == 0 && le16(&s, 22) == 0 && le32(&s, 36) != 0;
        let kind = if fat32_shape { 32 } else if clusters < 4085 { 12 } else if clusters < 65525 { 16 } else { 32 };
        let (root_cluster, label_off) = if kind == 32 {
            if root_ent != 0 || le16(&s, 22) != 0 { return Err(FsError::Corrupt("FAT32 com raiz fixa")); }
            (le32(&s, 44), 71)
        } else { (0, 43) };
        if kind == 32 && (root_cluster < 2 || root_cluster >= clusters + 2) { return Err(FsError::Corrupt("cluster raiz invalido")); }
        let fsinfo = if kind == 32 { le16(&s, 48) as u32 } else { 0 };
        let mut label: String = s[label_off..label_off + 11].iter().map(|&c| c as char).collect::<String>().trim().into();
        if label == "NO NAME" { label.clear(); }
        let mut f = Fat {
            base, kind, bps, spc, rsv, nfats, spf, root_cluster, root_lba: rsv as u64 + nfats as u64 * spf as u64, root_sectors,
            data_start: meta, clusters, label, cache: Cache::new(), fat: BTreeMap::new(), fat_dirty: BTreeSet::new(), hint: 2,
            date: (2026 - 1980) << 9 | 1 << 5 | 1, time: 0, fsinfo, dirty_flag: false, node_cache: None, chain_pos: None,
        };
        // rotulo do volume gravado na raiz (tem prioridade sobre o do boot)
        if let Ok(items) = f.raw_dir(b, &f.root_node()) {
            if let Some(v) = items.iter().find(|i| i.attr & A_VOL != 0 && i.attr != A_LFN) { let l = short_to_string(&v.short, 0); if !l.is_empty() { f.label = l; } }
        }
        Ok(f)
    }

    fn root_node(&self) -> Node { Node { first: if self.kind == 32 { self.root_cluster } else { 0 }, size: 0, dir: true, slot: None } }
    fn cluster_bytes(&self) -> usize { self.spc as usize * self.bps }
    fn valid(&self, c: u32) -> bool { c >= 2 && c < self.clusters + 2 }
    fn is_eoc(&self, v: u32) -> bool { match self.kind { 32 => v >= 0x0FFF_FFF8, 16 => v >= 0xFFF8, _ => v >= 0xFF8 } }
    fn eoc(&self) -> u32 { match self.kind { 32 => 0x0FFF_FFFF, 16 => 0xFFFF, _ => 0xFFF } }
    fn clus_lba(&self, c: u32) -> u64 { self.data_start + (c as u64 - 2) * self.spc as u64 }

    fn rd(&mut self, b: &mut dyn Block, rel: u64, count: u32) -> Res<Vec<u8>> {
        let mut v = vec![0u8; count as usize * self.bps];
        self.cache.read(b, self.base + rel, count, &mut v)?;
        Ok(v)
    }
    fn wr(&mut self, b: &mut dyn Block, rel: u64, data: &[u8]) -> Res<()> { self.cache.write(b, self.base + rel, data) }

    // ───────────── FAT ─────────────
    fn fat_sector(&mut self, b: &mut dyn Block, idx: u32) -> Res<&mut Vec<u8>> {
        if !self.fat.contains_key(&idx) {
            if idx >= self.spf { return Err(FsError::Corrupt("cluster fora da FAT")); }
            let v = self.rd(b, self.rsv as u64 + idx as u64, 1)?;
            if self.fat.len() > 256 { let keep: BTreeSet<u32> = self.fat_dirty.clone(); self.fat.retain(|k, _| keep.contains(k)); }
            self.fat.insert(idx, v);
        }
        Ok(self.fat.get_mut(&idx).unwrap())
    }
    fn fat_byte(&mut self, b: &mut dyn Block, off: usize) -> Res<u8> {
        let bps = self.bps;
        Ok(self.fat_sector(b, (off / bps) as u32)?[off % bps])
    }
    fn fat_put_byte(&mut self, b: &mut dyn Block, off: usize, v: u8) -> Res<()> {
        let bps = self.bps;
        let idx = (off / bps) as u32;
        self.fat_sector(b, idx)?[off % bps] = v;
        self.fat_dirty.insert(idx);
        Ok(())
    }
    fn fat_get(&mut self, b: &mut dyn Block, c: u32) -> Res<u32> {
        if self.kind == 12 {
            let o = c as usize + c as usize / 2;
            let (lo, hi) = (self.fat_byte(b, o)? as u32, self.fat_byte(b, o + 1)? as u32);
            let w = lo | (hi << 8);
            return Ok(if c & 1 == 0 { w & 0xFFF } else { w >> 4 });
        }
        let off = if self.kind == 32 { c as usize * 4 } else { c as usize * 2 };
        let (bps, kind) = (self.bps, self.kind);
        let sec = self.fat_sector(b, (off / bps) as u32)?;
        let o = off % bps;
        Ok(if kind == 32 { le32(sec, o) & 0x0FFF_FFFF } else { le16(sec, o) as u32 })
    }
    fn fat_set(&mut self, b: &mut dyn Block, c: u32, v: u32) -> Res<()> {
        if self.kind == 12 {
            let o = c as usize + c as usize / 2;
            let (lo, hi) = (self.fat_byte(b, o)?, self.fat_byte(b, o + 1)?);
            let v = v & 0xFFF;
            let (nlo, nhi) = if c & 1 == 0 { (v as u8, (hi & 0xF0) | (v >> 8) as u8) } else { ((lo & 0x0F) | ((v << 4) as u8 & 0xF0), (v >> 4) as u8) };
            self.fat_put_byte(b, o, nlo)?;
            self.fat_put_byte(b, o + 1, nhi)?;
            return Ok(());
        }
        let off = if self.kind == 32 { c as usize * 4 } else { c as usize * 2 };
        let (bps, kind) = (self.bps, self.kind);
        let idx = (off / bps) as u32;
        let sec = self.fat_sector(b, idx)?;
        let o = off % bps;
        if kind == 32 { let old = le32(sec, o); let n = (old & 0xF000_0000) | (v & 0x0FFF_FFFF); sec[o..o + 4].copy_from_slice(&n.to_le_bytes()); } else { sec[o..o + 2].copy_from_slice(&(v as u16).to_le_bytes()); }
        self.fat_dirty.insert(idx);
        Ok(())
    }
    fn flush_fat(&mut self, b: &mut dyn Block) -> Res<()> {
        let dirty: Vec<u32> = self.fat_dirty.iter().copied().collect();
        for idx in dirty {
            let data = self.fat.get(&idx).cloned().unwrap_or_default();
            for n in 0..self.nfats { let lba = self.rsv as u64 + n as u64 * self.spf as u64 + idx as u64; self.wr(b, lba, &data)?; }
        }
        self.fat_dirty.clear();
        Ok(())
    }
    fn next_cluster(&mut self, b: &mut dyn Block, c: u32) -> Res<Option<u32>> {
        let v = self.fat_get(b, c)?;
        if self.is_eoc(v) { return Ok(None); }
        if !self.valid(v) { return Err(FsError::Corrupt("cadeia de clusters invalida")); }
        Ok(Some(v))
    }
    fn chain(&mut self, b: &mut dyn Block, first: u32) -> Res<Vec<u32>> {
        let mut v = Vec::new();
        let mut c = first;
        if c == 0 { return Ok(v); }
        loop {
            if !self.valid(c) { return Err(FsError::Corrupt("cluster invalido")); }
            v.push(c);
            if v.len() > self.clusters as usize { return Err(FsError::Corrupt("cadeia circular")); }
            match self.next_cluster(b, c)? { Some(n) => c = n, None => break }
        }
        Ok(v)
    }
    /// Cluster de indice `k` da cadeia que comeca em `first` (usa a posicao anterior para leituras sequenciais).
    fn cluster_at(&mut self, b: &mut dyn Block, first: u32, k: u32) -> Res<Option<u32>> {
        let (mut idx, mut c) = match self.chain_pos { Some((f, i, cl)) if f == first && i <= k => (i, cl), _ => (0, first) };
        if c == 0 { return Ok(None); }
        while idx < k { match self.next_cluster(b, c)? { Some(n) => { c = n; idx += 1; } None => return Ok(None) } }
        self.chain_pos = Some((first, idx, c));
        Ok(Some(c))
    }
    fn alloc_cluster(&mut self, b: &mut dyn Block, prev: u32) -> Res<u32> {
        let n = self.clusters;
        for k in 0..n {
            let c = 2 + (self.hint - 2 + k) % n;
            if self.fat_get(b, c)? == 0 {
                self.fat_set(b, c, self.eoc())?;
                if prev != 0 { self.fat_set(b, prev, c)?; }
                self.hint = if c + 1 >= n + 2 { 2 } else { c + 1 };
                return Ok(c);
            }
        }
        Err(FsError::NoSpace)
    }
    fn free_chain(&mut self, b: &mut dyn Block, first: u32) -> Res<()> {
        let ch = self.chain(b, first)?;
        for c in ch { self.fat_set(b, c, 0)?; }
        self.chain_pos = None;
        Ok(())
    }

    // ───────────── diretorios ─────────────
    fn dir_lbas(&mut self, b: &mut dyn Block, dir: &Node) -> Res<Vec<u64>> {
        if dir.first == 0 { return Ok((0..self.root_sectors as u64).map(|i| self.root_lba + i).collect()); }
        let ch = self.chain(b, dir.first)?;
        Ok(ch.iter().flat_map(|&c| (0..self.spc as u64).map(move |i| (c, i))).map(|(c, i)| self.clus_lba(c) + i).collect())
    }
    /// Le a pasta inteira (bytes e a lista de setores).
    fn dir_bytes(&mut self, b: &mut dyn Block, dir: &Node) -> Res<(Vec<u8>, Vec<u64>)> {
        let lbas = self.dir_lbas(b, dir)?;
        let mut out = Vec::with_capacity(lbas.len() * self.bps);
        let mut i = 0;
        while i < lbas.len() {
            // pedacos contiguos de uma vez
            let mut j = i + 1;
            while j < lbas.len() && lbas[j] == lbas[j - 1] + 1 && j - i < 128 { j += 1; }
            out.extend_from_slice(&self.rd(b, lbas[i], (j - i) as u32)?);
            i = j;
        }
        Ok((out, lbas))
    }
    fn raw_dir(&mut self, b: &mut dyn Block, dir: &Node) -> Res<Vec<Item>> {
        let (buf, lbas) = self.dir_bytes(b, dir)?;
        let bps = self.bps;
        let slot_of = |i: usize| (lbas[i * 32 / bps], (i * 32) % bps);
        let mut items = Vec::new();
        let mut parts: Vec<(u8, [u16; 13])> = Vec::new();
        let mut lslots: Vec<(u64, usize)> = Vec::new();
        let mut lchk = 0u8;
        for i in 0..buf.len() / 32 {
            let e = &buf[i * 32..i * 32 + 32];
            if e[0] == 0 { break; }
            if e[0] == 0xE5 { parts.clear(); lslots.clear(); continue; }
            if e[11] == A_LFN {
                let seq = e[0];
                if seq & 0x40 != 0 { parts.clear(); lslots.clear(); lchk = e[13]; }
                if e[13] != lchk { parts.clear(); lslots.clear(); continue; }
                let mut u = [0u16; 13];
                for (k, o) in [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() { u[k] = le16(e, *o); }
                parts.push((seq & 0x3F, u));
                lslots.push(slot_of(i));
                continue;
            }
            let mut short = [0u8; 11];
            short.copy_from_slice(&e[0..11]);
            let attr = e[11];
            let mut name = short_to_string(&short, e[12]);
            let mut slots = Vec::new();
            if !parts.is_empty() && lfn_checksum(&short) == lchk {
                // as partes chegam da ultima para a primeira: ordena por numero de sequencia
                let mut p = parts.clone();
                p.sort_by_key(|x| x.0);
                if p.iter().enumerate().all(|(k, x)| x.0 as usize == k + 1) {
                    let mut u: Vec<u16> = Vec::new();
                    for (_, c) in &p { for &w in c { if w == 0 || w == 0xFFFF { break; } u.push(w); } }
                    if !u.is_empty() { name = from_utf16(&u); }
                    slots = lslots.clone();
                }
            }
            parts.clear(); lslots.clear();
            slots.push(slot_of(i));
            let first = ((le16(e, 20) as u32) << 16) | le16(e, 26) as u32;
            items.push(Item { name, short, attr, first: if self.kind == 32 { first } else { first & 0xFFFF }, size: le32(e, 28), slots });
        }
        Ok(items)
    }
    fn visible_dir(&mut self, b: &mut dyn Block, dir: &Node) -> Res<Vec<Item>> {
        Ok(self.raw_dir(b, dir)?.into_iter().filter(|i| i.attr & A_VOL == 0 && i.name != "." && i.name != "..").collect())
    }

    fn lookup(&mut self, b: &mut dyn Block, path: &str) -> Res<Node> {
        if let Some((p, n)) = &self.node_cache { if p == path { return Ok(n.clone()); } }
        let mut cur = self.root_node();
        let comps = split_path(path);
        for (i, comp) in comps.iter().enumerate() {
            if !cur.dir { return Err(FsError::NotDir); }
            let want = fold(comp);
            let items = self.visible_dir(b, &cur)?;
            let it = items.iter().find(|it| fold(&it.name) == want).or_else(|| items.iter().find(|it| fold(&short_to_string(&it.short, 0)) == want)).ok_or(FsError::NotFound)?;
            cur = Node { first: it.first, size: it.size, dir: it.attr & A_DIR != 0, slot: it.slots.last().copied() };
            let _ = i;
        }
        if !comps.is_empty() { self.node_cache = Some((path.into(), cur.clone())); }
        Ok(cur)
    }
    fn split_parent<'a>(&mut self, b: &mut dyn Block, path: &'a str) -> Res<(Node, &'a str)> {
        let comps = split_path(path);
        let name = *comps.last().ok_or(FsError::BadName)?;
        let ppath_len = path.trim_end_matches('/').rfind('/').unwrap_or(0);
        let parent = self.lookup(b, &path.trim_end_matches('/')[..ppath_len])?;
        if !parent.dir { return Err(FsError::NotDir); }
        Ok((parent, name))
    }

    // ───────────── escrita de entradas ─────────────
    fn clean_name(name: &str) -> Res<String> {
        let n: String = name.trim_end_matches(|c| c == ' ' || c == '.').trim_start_matches(' ').into();
        if n.is_empty() || n == "." || n == ".." || n.chars().count() > 255 || !n.chars().all(lfn_char_ok) { return Err(FsError::BadName); }
        Ok(n)
    }
    /// (nome curto, flags de caixa, precisa de nome longo?)
    fn make_short(name: &str, taken: &BTreeSet<[u8; 11]>) -> ([u8; 11], u8, bool) {
        let (base, ext) = match name.rfind('.') { Some(p) if p > 0 => (&name[..p], &name[p + 1..]), _ => (name, "") };
        let up = |s: &str| -> Vec<char> { s.chars().flat_map(|c| c.to_uppercase()).collect() };
        let (ub, ue) = (up(base), up(ext));
        let exact = ub.len() <= 8 && ue.len() <= 3 && !base.contains('.') && ub.iter().chain(ue.iter()).all(|&c| short_char_ok(c));
        let has_upper = name.chars().any(|c| c.is_uppercase());
        let has_lower = name.chars().any(|c| c.is_lowercase());
        let mk = |b: &[char], e: &[char]| -> [u8; 11] {
            let mut s = [b' '; 11];
            for (i, &c) in b.iter().take(8).enumerate() { s[i] = c as u8; }
            for (i, &c) in e.iter().take(3).enumerate() { s[8 + i] = c as u8; }
            s
        };
        if exact {
            let s = mk(&ub, &ue);
            if !taken.contains(&s) {
                let lower_b = base.chars().all(|c| !c.is_uppercase());
                let lower_e = ext.chars().all(|c| !c.is_uppercase());
                if !has_upper || !has_lower { return (s, if has_upper { 0 } else { (if lower_b && base.chars().any(|c| c.is_lowercase()) { 0x08 } else { 0 }) | (if lower_e && ext.chars().any(|c| c.is_lowercase()) { 0x10 } else { 0 }) }, false); }
                return (s, 0, true);
            }
        }
        // perda de informacao: BASE~N.EXT
        let clean = |v: &[char]| -> Vec<char> { v.iter().copied().filter(|&c| c != ' ' && c != '.').map(|c| if short_char_ok(c) { c } else { '_' }).collect() };
        let cb = clean(&ub);
        let ce: Vec<char> = clean(&ue).into_iter().take(3).collect();
        for n in 1..1_000_000u32 {
            let tail = format!("~{}", n);
            let keep = 8usize.saturating_sub(tail.len()).min(cb.len());
            let mut b: Vec<char> = cb[..keep].to_vec();
            b.extend(tail.chars());
            let s = mk(&b, &ce);
            if !taken.contains(&s) { return (s, 0, true); }
        }
        (mk(&['_'], &[]), 0, true)
    }

    fn write_entries(&mut self, b: &mut dyn Block, parent: &Node, name: &str, attr: u8, first: u32, size: u32) -> Res<(u64, usize)> {
        let name = Self::clean_name(name)?;
        let items = self.raw_dir(b, parent)?;
        let want = fold(&name);
        if items.iter().any(|i| i.attr & A_VOL == 0 && (fold(&i.name) == want || fold(&short_to_string(&i.short, 0)) == want)) { return Err(FsError::Exists); }
        let taken: BTreeSet<[u8; 11]> = items.iter().map(|i| i.short).collect();
        let (short, ntres, need_lfn) = Self::make_short(&name, &taken);
        let units = utf16_units(&name);
        let nl = if need_lfn { units.len().div_ceil(13) } else { 0 };
        let need = nl + 1;
        let (mut buf, mut lbas) = self.dir_bytes(b, parent)?;
        // procura `need` entradas livres seguidas (ou o fim da pasta)
        let total = buf.len() / 32;
        let mut run = 0usize;
        let mut at = None;
        let mut ended = false;
        for i in 0..total {
            let f = buf[i * 32];
            if f == 0 { ended = true; }
            if ended || f == 0xE5 { run += 1; if run == need { at = Some(i + 1 - need); break; } } else { run = 0; }
        }
        if at.is_none() {
            // estende a pasta com um cluster novo (a raiz FAT16 nao cresce)
            if parent.first == 0 { return Err(FsError::NoSpace); }
            let last = *self.chain(b, parent.first)?.last().ok_or(FsError::Corrupt("pasta sem clusters"))?;
            let c = self.alloc_cluster(b, last)?;
            let z = vec![0u8; self.cluster_bytes()];
            let l = self.clus_lba(c);
            self.wr(b, l, &z)?;
            buf.extend_from_slice(&z);
            lbas.extend((0..self.spc as u64).map(|i| l + i));
            // as entradas livres no fim antigo continuam valendo (run)
            let tot2 = buf.len() / 32;
            let start = total - run.min(need - 1);
            at = Some(start);
            if start + need > tot2 { return Err(FsError::NoSpace); }
        }
        let at = at.unwrap();
        let chk = lfn_checksum(&short);
        let mut pad = units.clone();
        if pad.len() % 13 != 0 { pad.push(0); while pad.len() % 13 != 0 { pad.push(0xFFFF); } }
        for k in 0..nl {
            // ultima parte primeiro
            let part = nl - 1 - k;
            let o = (at + k) * 32;
            let e = &mut buf[o..o + 32];
            e.fill(0);
            e[0] = (part as u8 + 1) | if part == nl - 1 { 0x40 } else { 0 };
            e[11] = A_LFN; e[13] = chk;
            for (j, off) in [1usize, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() { e[*off..*off + 2].copy_from_slice(&pad[part * 13 + j].to_le_bytes()); }
        }
        let o = (at + nl) * 32;
        {
            let e = &mut buf[o..o + 32];
            e.fill(0);
            e[0..11].copy_from_slice(&short);
            e[11] = attr; e[12] = ntres;
            e[14..16].copy_from_slice(&self.time.to_le_bytes()); e[16..18].copy_from_slice(&self.date.to_le_bytes()); e[18..20].copy_from_slice(&self.date.to_le_bytes());
            e[22..24].copy_from_slice(&self.time.to_le_bytes()); e[24..26].copy_from_slice(&self.date.to_le_bytes());
            e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes()); e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
            e[28..32].copy_from_slice(&size.to_le_bytes());
        }
        // grava os setores tocados
        let bps = self.bps;
        let (s0, s1) = (at * 32 / bps, ((at + need) * 32 - 1) / bps);
        for s in s0..=s1 { let d = buf[s * bps..(s + 1) * bps].to_vec(); self.wr(b, lbas[s], &d)?; }
        Ok((lbas[o / bps], o % bps))
    }

    fn update_entry(&mut self, b: &mut dyn Block, slot: (u64, usize), first: Option<u32>, size: Option<u32>) -> Res<()> {
        let mut s = self.rd(b, slot.0, 1)?;
        let e = &mut s[slot.1..slot.1 + 32];
        if let Some(f) = first { e[20..22].copy_from_slice(&((f >> 16) as u16).to_le_bytes()); e[26..28].copy_from_slice(&(f as u16).to_le_bytes()); }
        if let Some(sz) = size { e[28..32].copy_from_slice(&sz.to_le_bytes()); }
        e[22..24].copy_from_slice(&self.time.to_le_bytes()); e[24..26].copy_from_slice(&self.date.to_le_bytes()); e[18..20].copy_from_slice(&self.date.to_le_bytes());
        e[11] |= A_ARCH;
        self.wr(b, slot.0, &s)
    }
    fn mark_deleted(&mut self, b: &mut dyn Block, slots: &[(u64, usize)]) -> Res<()> {
        let mut by: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for &(l, o) in slots { by.entry(l).or_default().push(o); }
        for (l, offs) in by { let mut s = self.rd(b, l, 1)?; for o in offs { s[o] = 0xE5; } self.wr(b, l, &s)?; }
        Ok(())
    }

    /// Marca o volume como "em uso" antes da primeira escrita (e zera as dicas do FSInfo).
    fn touch_dirty(&mut self, b: &mut dyn Block) -> Res<()> {
        if self.dirty_flag { return Ok(()); }
        if self.kind == 12 { self.dirty_flag = true; return Ok(()); }
        let bit = if self.kind == 32 { 0x0800_0000 } else { 0x8000 };
        let v = self.fat_get_raw1(b)?;
        self.fat_set_raw1(b, v & !bit)?;
        self.flush_fat(b)?;
        if self.fsinfo != 0 {
            let mut s = self.rd(b, self.fsinfo as u64, 1)?;
            if le32(&s, 0) == 0x4161_5252 && le32(&s, 484) == 0x6141_7272 { s[488..496].fill(0xFF); self.wr(b, self.fsinfo as u64, &s)?; }
        }
        self.dirty_flag = true;
        Ok(())
    }
    fn fat_get_raw1(&mut self, b: &mut dyn Block) -> Res<u32> {
        let kind = self.kind;
        let sec = self.fat_sector(b, 0)?;
        Ok(if kind == 32 { le32(sec, 4) } else { le16(sec, 2) as u32 })
    }
    fn fat_set_raw1(&mut self, b: &mut dyn Block, v: u32) -> Res<()> {
        let kind = self.kind;
        let sec = self.fat_sector(b, 0)?;
        if kind == 32 { sec[4..8].copy_from_slice(&v.to_le_bytes()); } else { sec[2..4].copy_from_slice(&(v as u16).to_le_bytes()); }
        self.fat_dirty.insert(0);
        Ok(())
    }

    fn zero_cluster(&mut self, b: &mut dyn Block, c: u32) -> Res<()> { let z = vec![0u8; self.cluster_bytes()]; let l = self.clus_lba(c); self.wr(b, l, &z) }
}

impl Fs for Fat {
    fn kind(&self) -> &'static str { match self.kind { 32 => "FAT32", 16 => "FAT16", _ => "FAT12" } }
    fn label(&self) -> String { self.label.clone() }
    fn writable(&self) -> bool { true }
    fn set_clock(&mut self, d: u16, t: u16) { self.date = d; self.time = t; }

    fn list(&mut self, b: &mut dyn Block, path: &str) -> Res<Vec<Entry>> {
        let dir = self.lookup(b, path)?;
        if !dir.dir { return Err(FsError::NotDir); }
        Ok(self.visible_dir(b, &dir)?.into_iter().filter(|i| i.attr & (A_HIDDEN | A_SYSTEM) == 0).map(|i| Entry { dir: i.attr & A_DIR != 0, size: if i.attr & A_DIR != 0 { 0 } else { i.size as u64 }, name: i.name }).collect())
    }
    fn stat(&mut self, b: &mut dyn Block, path: &str) -> Res<(bool, u64)> { let n = self.lookup(b, path)?; Ok((n.dir, n.size as u64)) }

    fn read(&mut self, b: &mut dyn Block, path: &str, offset: u64, buf: &mut [u8]) -> Res<usize> {
        let n = self.lookup(b, path)?;
        if n.dir { return Err(FsError::IsDir); }
        if offset >= n.size as u64 || buf.is_empty() { return Ok(0); }
        let take = (buf.len() as u64).min(n.size as u64 - offset) as usize;
        let cb = self.cluster_bytes() as u64;
        let (mut off, mut done) = (offset, 0usize);
        while done < take {
            let k = (off / cb) as u32;
            let c = self.cluster_at(b, n.first, k)?.ok_or(FsError::Corrupt("arquivo mais curto que o tamanho da entrada"))?;
            let within = (off % cb) as usize;
            let len = (cb as usize - within).min(take - done);
            let (s0, s1) = (within / self.bps, (within + len - 1) / self.bps);
            let data = self.rd(b, self.clus_lba(c) + s0 as u64, (s1 - s0 + 1) as u32)?;
            let o = within - s0 * self.bps;
            buf[done..done + len].copy_from_slice(&data[o..o + len]);
            done += len; off += len as u64;
        }
        Ok(done)
    }

    fn create(&mut self, b: &mut dyn Block, path: &str) -> Res<()> {
        self.touch_dirty(b)?;
        self.node_cache = None;
        let (parent, name) = self.split_parent(b, path)?;
        match self.lookup(b, path) {
            Ok(n) if n.dir => return Err(FsError::IsDir),
            Ok(n) => {
                if n.first != 0 { self.free_chain(b, n.first)?; }
                if let Some(s) = n.slot { self.update_entry(b, s, Some(0), Some(0))?; }
                self.flush_fat(b)?;
                self.node_cache = None;
                return Ok(());
            }
            Err(FsError::NotFound) => {}
            Err(e) => return Err(e),
        }
        self.write_entries(b, &parent, name, A_ARCH, 0, 0)?;
        self.node_cache = None;
        Ok(())
    }

    fn write(&mut self, b: &mut dyn Block, path: &str, offset: u64, data: &[u8]) -> Res<usize> {
        if data.is_empty() { return Ok(0); }
        self.touch_dirty(b)?;
        let n = self.lookup(b, path)?;
        if n.dir { return Err(FsError::IsDir); }
        let end = offset.checked_add(data.len() as u64).ok_or(FsError::TooLarge)?;
        if end > MAX_FILE { return Err(FsError::TooLarge); }
        let cb = self.cluster_bytes() as u64;
        let need = end.div_ceil(cb) as u32;
        let have = self.chain(b, n.first)?;
        let mut clusters = have.clone();
        let mut first = n.first;
        let mut fresh: Vec<u32> = Vec::new();
        // estende a cadeia (tudo ou nada)
        while (clusters.len() as u32) < need {
            let prev = clusters.last().copied().unwrap_or(0);
            match self.alloc_cluster(b, prev) {
                Ok(c) => { if prev == 0 { first = c; } clusters.push(c); fresh.push(c); }
                Err(e) => {
                    for &c in fresh.iter().rev() { let _ = self.fat_set(b, c, 0); }
                    if let Some(&l) = have.last() { let eoc = self.eoc(); let _ = self.fat_set(b, l, eoc); }
                    let _ = self.flush_fat(b);
                    return Err(e);
                }
            }
        }
        let old = n.size as u64;
        for (j, &c) in clusters.iter().enumerate() {
            let (cs, ce) = (j as u64 * cb, (j as u64 + 1) * cb);
            let is_fresh = fresh.contains(&c);
            let covered = offset <= cs && end >= ce;
            if ce <= offset || cs >= end {
                if is_fresh { self.zero_cluster(b, c)?; } // buraco entre o fim antigo e o novo trecho
                continue;
            }
            let lba = self.clus_lba(c);
            if covered { let s = (cs - offset) as usize; self.wr(b, lba, &data[s..s + cb as usize])?; continue; }
            let mut buf = if is_fresh || cs >= old { vec![0u8; cb as usize] } else { self.rd(b, lba, self.spc)? };
            if !is_fresh && old < ce && old > cs { buf[(old - cs) as usize..].fill(0); }
            let (a, z) = (offset.max(cs), end.min(ce));
            buf[(a - cs) as usize..(z - cs) as usize].copy_from_slice(&data[(a - offset) as usize..(z - offset) as usize]);
            self.wr(b, lba, &buf)?;
        }
        self.flush_fat(b)?;
        let new_size = end.max(old) as u32;
        if let Some(s) = n.slot {
            if new_size != n.size || first != n.first { self.update_entry(b, s, if first != n.first { Some(first) } else { None }, Some(new_size))?; }
        }
        self.node_cache = None;
        Ok(data.len())
    }

    fn mkdir(&mut self, b: &mut dyn Block, path: &str) -> Res<()> {
        self.touch_dirty(b)?;
        self.node_cache = None;
        let (parent, name) = self.split_parent(b, path)?;
        if self.lookup(b, path).is_ok() { return Err(FsError::Exists); }
        let c = self.alloc_cluster(b, 0)?;
        let r: Res<()> = (|| {
            self.zero_cluster(b, c)?;
            let mut z = vec![0u8; self.bps];
            let mk = |name: &[u8; 11], first: u32, s: &Self| -> [u8; 32] {
                let mut e = [0u8; 32];
                e[0..11].copy_from_slice(name); e[11] = A_DIR;
                e[14..16].copy_from_slice(&s.time.to_le_bytes()); e[16..18].copy_from_slice(&s.date.to_le_bytes()); e[18..20].copy_from_slice(&s.date.to_le_bytes());
                e[22..24].copy_from_slice(&s.time.to_le_bytes()); e[24..26].copy_from_slice(&s.date.to_le_bytes());
                e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes()); e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
                e
            };
            z[0..32].copy_from_slice(&mk(b".          ", c, self));
            let pf = if parent.first == self.root_cluster && self.kind == 32 { 0 } else { parent.first };
            z[32..64].copy_from_slice(&mk(b"..         ", pf, self));
            let l = self.clus_lba(c);
            self.wr(b, l, &z)?;
            self.write_entries(b, &parent, name, A_DIR, c, 0)?;
            Ok(())
        })();
        if let Err(e) = r { let _ = self.fat_set(b, c, 0); let _ = self.flush_fat(b); return Err(e); }
        self.flush_fat(b)?;
        self.node_cache = None;
        Ok(())
    }

    fn unlink(&mut self, b: &mut dyn Block, path: &str) -> Res<()> {
        self.touch_dirty(b)?;
        self.node_cache = None;
        let (parent, name) = self.split_parent(b, path)?;
        let items = self.visible_dir(b, &parent)?;
        let want = fold(name);
        let it = items.iter().find(|i| fold(&i.name) == want).ok_or(FsError::NotFound)?.clone();
        if it.attr & A_DIR != 0 { return Err(FsError::IsDir); }
        if it.first != 0 { self.free_chain(b, it.first)?; }
        self.mark_deleted(b, &it.slots)?;
        self.flush_fat(b)?;
        self.node_cache = None;
        Ok(())
    }

    fn rmdir(&mut self, b: &mut dyn Block, path: &str) -> Res<()> {
        self.touch_dirty(b)?;
        self.node_cache = None;
        let (parent, name) = self.split_parent(b, path)?;
        let items = self.visible_dir(b, &parent)?;
        let want = fold(name);
        let it = items.iter().find(|i| fold(&i.name) == want).ok_or(FsError::NotFound)?.clone();
        if it.attr & A_DIR == 0 { return Err(FsError::NotDir); }
        let dir = Node { first: it.first, size: 0, dir: true, slot: None };
        if !self.visible_dir(b, &dir)?.is_empty() { return Err(FsError::NotEmpty); }
        if it.first != 0 { self.free_chain(b, it.first)?; }
        self.mark_deleted(b, &it.slots)?;
        self.flush_fat(b)?;
        self.node_cache = None;
        Ok(())
    }

    fn sync(&mut self, b: &mut dyn Block) -> Res<()> {
        self.flush_fat(b)?;
        if self.dirty_flag && self.kind == 12 { self.dirty_flag = false; }
        if self.dirty_flag {
            let bit = if self.kind == 32 { 0x0800_0000 } else { 0x8000 };
            let v = self.fat_get_raw1(b)?;
            self.fat_set_raw1(b, v | bit)?;
            self.flush_fat(b)?;
            self.dirty_flag = false;
        }
        Ok(())
    }
}
