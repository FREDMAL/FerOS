//! NTFS somente leitura: MFT (com lista de atributos), dados residentes e nao residentes (arquivos fragmentados e esparsos),
//! arquivos comprimidos (LZNT1), indices de pasta ($INDEX_ROOT + $INDEX_ALLOCATION) e nomes Win32/Unicode.
//! Arquivos criptografados (EFS) e pontos de reanalise nao sao lidos (devolvem erro claro).
use crate::cache::Cache;
use crate::{fold, from_utf16, le16, le32, le64, split_path, Block, Entry, Fs, FsError, Res};
use alloc::{collections::BTreeSet, string::String, vec, vec::Vec};

const T_ATTR_LIST: u32 = 0x20;
const T_VOLNAME: u32 = 0x60;
const T_VOLINFO: u32 = 0x70;
const T_DATA: u32 = 0x80;
const T_INDEX_ROOT: u32 = 0x90;
const T_INDEX_ALLOC: u32 = 0xA0;
const ROOT_REC: u64 = 5;
const MAX_DIR_ENTRIES: usize = 200_000;

#[derive(Clone, Debug)]
struct Run { len: u64, lcn: Option<u64> }

#[derive(Clone, Debug)]
enum Body {
    Res(Vec<u8>),
    Non { start_vcn: u64, runs: Vec<Run>, size: u64, init: u64, unit: u16 },
}

#[derive(Clone, Debug)]
struct Attr { ty: u32, name: Vec<u16>, flags: u16, body: Body }

/// Os dados de um atributo, prontos para ler.
#[derive(Clone, Debug)]
enum Stream {
    Res(Vec<u8>),
    Non { key: u64, runs: Vec<Run>, size: u64, init: u64, compressed: bool, unit: u32 },
}
impl Stream {
    fn size(&self) -> u64 { match self { Stream::Res(v) => v.len() as u64, Stream::Non { size, .. } => *size } }
}

#[derive(Clone, Debug)]
struct Node { rec: u64, dir: bool }

struct IEntry { rec: u64, name: String, flags: u32, size: u64 }

pub struct Ntfs {
    base: u64,
    bps: usize,
    cs: u64,
    rec_size: usize,
    idx_size: usize,
    mft: Vec<Run>,
    label: String,
    dirty: bool,
    cache: Cache,
    /// ultimo arquivo aberto: leituras sequenciais nao refazem a busca no caminho
    last: Option<(String, Stream)>,
    /// ultima unidade de compressao descompactada: (arquivo, numero da unidade, bytes)
    unit: Option<(u64, u64, Vec<u8>)>,
}

fn apply_fixups(buf: &mut [u8], magic: &[u8; 4], what: &'static str) -> Res<()> {
    if buf.len() < 48 || &buf[0..4] != magic { return Err(FsError::Corrupt(what)); }
    let (uo, un) = (le16(buf, 4) as usize, le16(buf, 6) as usize);
    if un < 2 || uo + un * 2 > buf.len() || (un - 1) * 512 > buf.len() { return Err(FsError::Corrupt("fixup NTFS invalido")); }
    let usn = le16(buf, uo);
    for i in 1..un {
        let end = i * 512;
        if le16(buf, end - 2) != usn { return Err(FsError::Corrupt("registro NTFS com escrita pela metade")); }
        let (a, b2) = (buf[uo + i * 2], buf[uo + i * 2 + 1]);
        buf[end - 2] = a; buf[end - 1] = b2;
    }
    Ok(())
}

fn decode_runs(d: &[u8]) -> Res<Vec<Run>> {
    let mut runs = Vec::new();
    let (mut i, mut lcn) = (0usize, 0i64);
    while i < d.len() && d[i] != 0 {
        let (ls, os) = ((d[i] & 0x0F) as usize, (d[i] >> 4) as usize);
        i += 1;
        if ls == 0 || ls > 8 || os > 8 || i + ls + os > d.len() { return Err(FsError::Corrupt("lista de extensoes NTFS invalida")); }
        let mut len = 0u64;
        for k in 0..ls { len |= (d[i + k] as u64) << (8 * k); }
        i += ls;
        if os == 0 { runs.push(Run { len, lcn: None }); continue; }
        let mut off = 0i64;
        for k in 0..os { off |= (d[i + k] as i64) << (8 * k); }
        if d[i + os - 1] & 0x80 != 0 && os < 8 { off -= 1i64 << (8 * os); }
        i += os;
        lcn = lcn.checked_add(off).ok_or(FsError::Corrupt("extensao NTFS fora do limite"))?;
        if lcn < 0 { return Err(FsError::Corrupt("extensao NTFS negativa")); }
        runs.push(Run { len, lcn: Some(lcn as u64) });
    }
    Ok(runs)
}

fn parse_attrs(rec: &[u8]) -> Res<Vec<Attr>> {
    let mut out = Vec::new();
    let mut p = le16(rec, 20) as usize;
    while p + 8 <= rec.len() {
        let ty = le32(rec, p);
        if ty == 0xFFFF_FFFF { break; }
        let alen = le32(rec, p + 4) as usize;
        if alen < 16 || p + alen > rec.len() { return Err(FsError::Corrupt("atributo NTFS invalido")); }
        let a = &rec[p..p + alen];
        let nl = a[9] as usize;
        let no = le16(a, 10) as usize;
        if nl > 0 && no + nl * 2 > alen { return Err(FsError::Corrupt("nome de atributo NTFS invalido")); }
        let name: Vec<u16> = (0..nl).map(|i| le16(a, no + i * 2)).collect();
        let flags = le16(a, 12);
        let body = if a[8] == 0 {
            if alen < 24 { return Err(FsError::Corrupt("atributo residente curto")); }
            let (vl, vo) = (le32(a, 16) as usize, le16(a, 20) as usize);
            if vo + vl > alen { return Err(FsError::Corrupt("valor residente fora do atributo")); }
            Body::Res(a[vo..vo + vl].to_vec())
        } else {
            if alen < 64 { return Err(FsError::Corrupt("atributo nao residente curto")); }
            let ro = le16(a, 32) as usize;
            if ro > alen { return Err(FsError::Corrupt("lista de extensoes fora do atributo")); }
            Body::Non { start_vcn: le64(a, 16), runs: decode_runs(&a[ro..])?, size: le64(a, 48), init: le64(a, 56), unit: le16(a, 34) }
        };
        out.push(Attr { ty, name, flags, body });
        p += alen;
    }
    Ok(out)
}

fn is_i30(n: &[u16]) -> bool { n.len() == 4 && n.iter().zip("$I30".chars()).all(|(a, c)| *a == c as u16) }

/// Junta as partes (extensoes) de um atributo e entrega o fluxo de dados.
fn find_stream(attrs: &[Attr], ty: u32, i30: bool, key: u64) -> Option<Stream> {
    let mut parts: Vec<&Attr> = attrs.iter().filter(|a| a.ty == ty && if i30 { is_i30(&a.name) } else { a.name.is_empty() }).collect();
    if parts.is_empty() { return None; }
    if let Body::Res(v) = &parts[0].body { return Some(Stream::Res(v.clone())); }
    parts.sort_by_key(|a| if let Body::Non { start_vcn, .. } = &a.body { *start_vcn } else { 0 });
    let mut runs = Vec::new();
    let (mut size, mut init, mut unit, mut flags) = (0, 0, 0, 0);
    for (i, a) in parts.iter().enumerate() {
        if let Body::Non { runs: r, size: s, init: n, unit: u, .. } = &a.body {
            if i == 0 { size = *s; init = *n; unit = *u; flags = a.flags; }
            runs.extend(r.iter().cloned());
        }
    }
    Some(Stream::Non { key, runs, size, init, compressed: flags & 1 != 0, unit: unit as u32 })
}

/// Descompacta LZNT1 (blocos de 4096 bytes).
pub fn lznt1(src: &[u8], cap: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(cap);
    let mut i = 0usize;
    while i + 2 <= src.len() && out.len() < cap {
        let h = le16(src, i) as usize;
        if h == 0 { break; }
        let clen = (h & 0x0FFF) + 1;
        i += 2;
        let end = (i + clen).min(src.len());
        let start_out = out.len();
        if h & 0x8000 == 0 {
            out.extend_from_slice(&src[i..end]);
            i = end;
            continue;
        }
        while i < end {
            let flags = src[i];
            i += 1;
            for bit in 0..8 {
                if i >= end { break; }
                if flags & (1 << bit) == 0 {
                    out.push(src[i]);
                    i += 1;
                } else {
                    if i + 2 > end { i = end; break; }
                    let tok = le16(src, i) as usize;
                    i += 2;
                    let pos = out.len() - start_out;
                    let mut lg = 0;
                    let mut t = pos.saturating_sub(1);
                    while t >= 0x10 { lg += 1; t >>= 1; }
                    let len = (tok & (0x0FFF >> lg)) + 3;
                    let off = (tok >> (12 - lg)) + 1;
                    if off > pos { return out; }
                    for _ in 0..len { let c = out[out.len() - off]; out.push(c); }
                }
            }
        }
    }
    out
}

impl Ntfs {
    pub fn mount(b: &mut dyn Block, base: u64, len: u64) -> Res<Ntfs> {
        let mut s = Vec::new();
        b.read(base, 1, &mut s)?;
        if s.len() < 512 || &s[3..11] != b"NTFS    " { return Err(FsError::Corrupt("nao e NTFS")); }
        if s[510] != 0x55 || s[511] != 0xAA { return Err(FsError::Corrupt("boot NTFS sem assinatura 55AA")); }
        let bps = le16(&s, 11) as usize;
        if !(512..=4096).contains(&bps) || !bps.is_power_of_two() { return Err(FsError::Corrupt("tamanho de setor NTFS invalido")); }
        if bps != b.block_size() as usize { return Err(FsError::Corrupt("setor NTFS diferente do dispositivo")); }
        let spc = match s[13] { 0 => return Err(FsError::Corrupt("setores por cluster NTFS zero")), n if n <= 0x80 => n as u64, n => 1u64 << (256 - n as u32).min(20) };
        if !spc.is_power_of_two() { return Err(FsError::Corrupt("cluster NTFS invalido")); }
        let cs = spc * bps as u64;
        if cs > 2 << 20 { return Err(FsError::Corrupt("cluster NTFS grande demais")); }
        let total = le64(&s, 40);
        if total == 0 || total > len { return Err(FsError::Corrupt("volume NTFS maior que a particao")); }
        let mft_lcn = le64(&s, 48);
        let sized = |v: u8| -> usize { if (v as i8) > 0 { v as usize * cs as usize } else { 1usize << (-(v as i8) as u32).min(20) } };
        let (rec_size, idx_size) = (sized(s[64]), sized(s[68]));
        if !(1024..=65536).contains(&rec_size) || !rec_size.is_power_of_two() { return Err(FsError::Corrupt("registro MFT com tamanho invalido")); }
        if !(512..=1 << 20).contains(&idx_size) || !idx_size.is_power_of_two() { return Err(FsError::Corrupt("bloco de indice NTFS com tamanho invalido")); }
        if mft_lcn.saturating_mul(spc) >= total { return Err(FsError::Corrupt("MFT fora do volume")); }
        let first = Run { len: (rec_size as u64).div_ceil(cs), lcn: Some(mft_lcn) };
        let mut f = Ntfs { base, bps, cs, rec_size, idx_size, mft: vec![first], label: String::new(), dirty: false, cache: Cache::new(), last: None, unit: None };
        // o registro 0 ($MFT) diz onde esta o resto da MFT
        let (_, attrs) = f.load(b, 0).map_err(|_| FsError::Corrupt("nao consegui ler o registro $MFT"))?;
        match find_stream(&attrs, T_DATA, false, 0) {
            Some(Stream::Non { runs, .. }) if !runs.is_empty() => f.mft = runs,
            _ => return Err(FsError::Corrupt("$MFT sem dados")),
        }
        if let Ok((_, va)) = f.load(b, 3) {
            for a in &va {
                match (a.ty, &a.body) {
                    (T_VOLNAME, Body::Res(v)) => { let u: Vec<u16> = v.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(); f.label = from_utf16(&u); }
                    (T_VOLINFO, Body::Res(v)) if v.len() >= 12 => f.dirty = le16(v, 10) & 1 != 0,
                    _ => {}
                }
            }
        }
        // a raiz precisa existir e ser uma pasta
        let (fl, _) = f.load(b, ROOT_REC).map_err(|_| FsError::Corrupt("pasta raiz NTFS ilegivel"))?;
        if fl & 2 == 0 { return Err(FsError::Corrupt("registro 5 do NTFS nao e pasta")); }
        Ok(f)
    }

    pub fn dirty(&self) -> bool { self.dirty }

    // ───── leitura de baixo nivel ─────
    fn read_vol(&mut self, b: &mut dyn Block, off: u64, buf: &mut [u8]) -> Res<()> {
        if buf.is_empty() { return Ok(()); }
        let bps = self.bps as u64;
        let (s0, s1) = (off / bps, (off + buf.len() as u64 - 1) / bps);
        let mut tmp = vec![0u8; (s1 - s0 + 1) as usize * self.bps];
        self.cache.read(b, self.base + s0, (s1 - s0 + 1) as u32, &mut tmp)?;
        let o = (off - s0 * bps) as usize;
        buf.copy_from_slice(&tmp[o..o + buf.len()]);
        Ok(())
    }

    /// (cluster fisico ou esparso, quantos clusters restam nesta extensao a partir de `vcn`)
    fn locate(runs: &[Run], vcn: u64) -> Option<(Option<u64>, u64)> {
        let mut at = 0u64;
        for r in runs {
            if vcn < at + r.len { let k = vcn - at; return Some((r.lcn.map(|l| l + k), r.len - k)); }
            at += r.len;
        }
        None
    }

    /// Le `buf.len()` bytes (ja limitado ao tamanho) de um fluxo nao residente sem compressao.
    fn read_nonres(&mut self, b: &mut dyn Block, runs: &[Run], init: u64, off: u64, buf: &mut [u8]) -> Res<()> {
        let cs = self.cs;
        let mut done = 0usize;
        while done < buf.len() {
            let pos = off + done as u64;
            let (lcn, left) = Self::locate(runs, pos / cs).ok_or(FsError::Corrupt("arquivo NTFS truncado"))?;
            let within = pos % cs;
            let n = ((left * cs - within) as usize).min(buf.len() - done).min(1 << 20);
            let real = if pos >= init { 0 } else { n.min((init - pos) as usize) };
            match lcn {
                Some(l) if real > 0 => { self.read_vol(b, l * cs + within, &mut buf[done..done + real])?; buf[done + real..done + n].fill(0); }
                _ => buf[done..done + n].fill(0),
            }
            done += n;
        }
        Ok(())
    }

    fn mft_read(&mut self, b: &mut dyn Block, off: u64, buf: &mut [u8]) -> Res<()> {
        let runs = self.mft.clone();
        self.read_nonres(b, &runs, u64::MAX, off, buf)
    }

    fn record(&mut self, b: &mut dyn Block, n: u64) -> Res<Vec<u8>> {
        let mut rec = vec![0u8; self.rec_size];
        self.mft_read(b, n * self.rec_size as u64, &mut rec)?;
        apply_fixups(&mut rec, b"FILE", "registro MFT sem a assinatura FILE")?;
        Ok(rec)
    }

    /// Atributos do registro `n` (juntando os registros de extensao quando ha lista de atributos). Devolve (flags do registro, atributos).
    fn load(&mut self, b: &mut dyn Block, n: u64) -> Res<(u16, Vec<Attr>)> {
        let rec = self.record(b, n)?;
        let flags = le16(&rec, 22);
        if flags & 1 == 0 { return Err(FsError::NotFound); }
        let mut attrs = parse_attrs(&rec)?;
        if let Some(al) = attrs.iter().find(|a| a.ty == T_ATTR_LIST).cloned() {
            let data = match find_stream(core::slice::from_ref(&al), T_ATTR_LIST, false, n) {
                Some(Stream::Res(v)) => v,
                Some(Stream::Non { runs, size, init, .. }) if size <= 4 << 20 => { let mut v = vec![0u8; size as usize]; self.read_nonres(b, &runs, init, 0, &mut v)?; v }
                _ => return Err(FsError::Corrupt("lista de atributos NTFS invalida")),
            };
            let mut seen: BTreeSet<u64> = BTreeSet::new();
            seen.insert(n);
            let mut p = 0usize;
            while p + 26 <= data.len() {
                let elen = le16(&data, p + 4) as usize;
                if elen < 26 { break; }
                let r = le64(&data, p + 16) & 0x0000_FFFF_FFFF_FFFF;
                if seen.insert(r) {
                    let ext = self.record(b, r)?;
                    for a in parse_attrs(&ext)? { if a.ty != T_ATTR_LIST { attrs.push(a); } }
                }
                p += elen;
            }
        }
        Ok((flags, attrs))
    }

    // ───── pastas ─────
    fn parse_node(&self, buf: &[u8], nh: usize, out: &mut Vec<IEntry>, subs: &mut Vec<u64>) -> Res<()> {
        if nh + 16 > buf.len() { return Err(FsError::Corrupt("no de indice NTFS curto")); }
        let (eo, total) = (le32(buf, nh) as usize, le32(buf, nh + 4) as usize);
        let end = (nh + total).min(buf.len());
        let mut p = nh + eo;
        while p + 16 <= end {
            let elen = le16(buf, p + 8) as usize;
            let klen = le16(buf, p + 10) as usize;
            let fl = le16(buf, p + 12);
            if elen < 16 || p + elen > buf.len() { break; }
            if fl & 2 == 0 && klen >= 66 && p + 16 + klen <= buf.len() {
                let k = &buf[p + 16..p + 16 + klen];
                let nl = k[64] as usize;
                let ns = k[65];
                if ns != 2 && 66 + nl * 2 <= klen {
                    let u: Vec<u16> = (0..nl).map(|i| le16(k, 66 + i * 2)).collect();
                    let rec = le64(buf, p) & 0x0000_FFFF_FFFF_FFFF;
                    out.push(IEntry { rec, name: from_utf16(&u), flags: le32(k, 56), size: le64(k, 48) });
                }
            }
            if fl & 1 != 0 && elen >= 24 { subs.push(le64(buf, p + elen - 8)); }
            if fl & 2 != 0 { break; }
            p += elen;
        }
        Ok(())
    }

    /// Todas as entradas visiveis da pasta `rec`; se `want` vier, para assim que achar esse nome.
    fn entries(&mut self, b: &mut dyn Block, rec: u64, attrs: &[Attr], want: Option<&str>) -> Res<Vec<IEntry>> {
        let root = attrs.iter().find(|a| a.ty == T_INDEX_ROOT && is_i30(&a.name)).ok_or(FsError::NotDir)?;
        let Body::Res(rv) = &root.body else { return Err(FsError::Corrupt("$INDEX_ROOT nao residente")) };
        if rv.len() < 32 { return Err(FsError::Corrupt("$INDEX_ROOT curto")); }
        let mut all: Vec<IEntry> = Vec::new();
        let mut subs: Vec<u64> = Vec::new();
        self.parse_node(rv, 16, &mut all, &mut subs)?;
        let hit = |all: &Vec<IEntry>, w: &Option<&str>| w.is_some_and(|w| all.iter().any(|e| fold(&e.name) == w));
        let want_f = want.map(fold);
        let wr = want_f.as_deref();
        if hit(&all, &wr) || subs.is_empty() { return Ok(Self::visible(all)); }
        let alloc = find_stream(attrs, T_INDEX_ALLOC, true, rec).ok_or(FsError::Corrupt("pasta NTFS sem $INDEX_ALLOCATION"))?;
        let Stream::Non { runs, size, init, .. } = alloc else { return Err(FsError::Corrupt("$INDEX_ALLOCATION residente")) };
        let ibs = self.idx_size as u64;
        let unit = if ibs >= self.cs { self.cs } else { 512 };
        let mut seen: BTreeSet<u64> = BTreeSet::new();
        while let Some(vcn) = subs.pop() {
            if !seen.insert(vcn) || all.len() > MAX_DIR_ENTRIES { continue; }
            let off = vcn.saturating_mul(unit);
            if off + ibs > size { return Err(FsError::Corrupt("bloco de indice fora do $INDEX_ALLOCATION")); }
            let mut blk = vec![0u8; ibs as usize];
            self.read_nonres(b, &runs, init, off, &mut blk)?;
            apply_fixups(&mut blk, b"INDX", "bloco de indice sem assinatura INDX")?;
            self.parse_node(&blk, 24, &mut all, &mut subs)?;
            if hit(&all, &wr) { break; }
        }
        Ok(Self::visible(all))
    }

    fn visible(all: Vec<IEntry>) -> Vec<IEntry> {
        all.into_iter().filter(|e| e.rec >= 16 && e.flags & 0x06 == 0 && !e.name.is_empty()).collect()
    }

    fn dir_of(&mut self, b: &mut dyn Block, n: &Node, want: Option<&str>) -> Res<Vec<IEntry>> {
        let (fl, attrs) = self.load(b, n.rec)?;
        if fl & 2 == 0 { return Err(FsError::NotDir); }
        self.entries(b, n.rec, &attrs, want)
    }

    fn lookup(&mut self, b: &mut dyn Block, path: &str) -> Res<Node> {
        let mut cur = Node { rec: ROOT_REC, dir: true };
        for comp in split_path(path) {
            if !cur.dir { return Err(FsError::NotDir); }
            let w = fold(comp);
            let es = self.dir_of(b, &cur, Some(comp))?;
            let e = es.into_iter().find(|e| fold(&e.name) == w).ok_or(FsError::NotFound)?;
            cur = Node { rec: e.rec, dir: e.flags & 0x1000_0000 != 0 };
        }
        Ok(cur)
    }

    fn stream_of(&mut self, b: &mut dyn Block, n: &Node) -> Res<Stream> {
        let (fl, attrs) = self.load(b, n.rec)?;
        if fl & 2 != 0 { return Err(FsError::IsDir); }
        if let Some(a) = attrs.iter().find(|a| a.ty == T_DATA && a.name.is_empty()) {
            if a.flags & 0x4000 != 0 { return Err(FsError::Corrupt("arquivo criptografado (EFS) nao pode ser lido")); }
        }
        match find_stream(&attrs, T_DATA, false, n.rec) {
            Some(s) => Ok(s),
            None => Ok(Stream::Res(Vec::new())),
        }
    }

    fn read_compressed(&mut self, b: &mut dyn Block, key: u64, runs: &[Run], unit: u32, init: u64, off: u64, buf: &mut [u8]) -> Res<()> {
        let ucl = 1u64 << unit.min(16);
        let ub = ucl * self.cs;
        let mut done = 0usize;
        while done < buf.len() {
            let pos = off + done as u64;
            let u = pos / ub;
            if !matches!(&self.unit, Some((k, n, _)) if *k == key && *n == u) {
                let mut real: Vec<u64> = Vec::new();
                for k in 0..ucl { if let Some((Some(l), _)) = Self::locate(runs, u * ucl + k) { real.push(l); } }
                let data = if real.is_empty() || u * ub >= init {
                    vec![0u8; ub as usize]
                } else {
                    let mut raw = vec![0u8; real.len() * self.cs as usize];
                    for (i, l) in real.iter().enumerate() { let cs = self.cs as usize; self.read_vol(b, l * self.cs, &mut raw[i * cs..(i + 1) * cs])?; }
                    if real.len() as u64 == ucl { raw } else { let mut d = lznt1(&raw, ub as usize); d.resize(ub as usize, 0); d }
                };
                self.unit = Some((key, u, data));
            }
            let d = &self.unit.as_ref().unwrap().2;
            let within = (pos % ub) as usize;
            let n = (ub as usize - within).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&d[within..within + n]);
            done += n;
        }
        Ok(())
    }

    fn read_stream(&mut self, b: &mut dyn Block, st: &Stream, offset: u64, buf: &mut [u8]) -> Res<usize> {
        let size = st.size();
        if offset >= size || buf.is_empty() { return Ok(0); }
        let take = (buf.len() as u64).min(size - offset) as usize;
        match st {
            Stream::Res(v) => buf[..take].copy_from_slice(&v[offset as usize..offset as usize + take]),
            Stream::Non { key, runs, init, compressed, unit, .. } => {
                if *compressed { self.read_compressed(b, *key, runs, *unit, *init, offset, &mut buf[..take])?; } else { self.read_nonres(b, runs, *init, offset, &mut buf[..take])?; }
            }
        }
        Ok(take)
    }
}

impl Fs for Ntfs {
    fn kind(&self) -> &'static str { "NTFS" }
    fn label(&self) -> String { self.label.clone() }
    fn writable(&self) -> bool { false }
    fn note(&self) -> &'static str { if self.dirty { "NTFS marcado como sujo (Windows nao desligou direito ou hibernou); o conteudo pode estar desatualizado" } else { "" } }
    fn list(&mut self, b: &mut dyn Block, path: &str) -> Res<Vec<Entry>> {
        let n = self.lookup(b, path)?;
        if !n.dir { return Err(FsError::NotDir); }
        Ok(self.dir_of(b, &n, None)?.into_iter().map(|e| { let d = e.flags & 0x1000_0000 != 0; Entry { name: e.name, dir: d, size: if d { 0 } else { e.size } } }).collect())
    }
    fn stat(&mut self, b: &mut dyn Block, path: &str) -> Res<(bool, u64)> {
        let n = self.lookup(b, path)?;
        if n.dir { return Ok((true, 0)); }
        Ok((false, self.stream_of(b, &n)?.size()))
    }
    fn read(&mut self, b: &mut dyn Block, path: &str, offset: u64, buf: &mut [u8]) -> Res<usize> {
        let st = match &self.last {
            Some((p, s)) if p == path => s.clone(),
            _ => {
                let n = self.lookup(b, path)?;
                if n.dir { return Err(FsError::IsDir); }
                let s = self.stream_of(b, &n)?;
                self.last = Some((path.into(), s.clone()));
                s
            }
        };
        self.read_stream(b, &st, offset, buf)
    }
    fn create(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn write(&mut self, _: &mut dyn Block, _: &str, _: u64, _: &[u8]) -> Res<usize> { Err(FsError::ReadOnly) }
    fn mkdir(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn unlink(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn rmdir(&mut self, _: &mut dyn Block, _: &str) -> Res<()> { Err(FsError::ReadOnly) }
    fn sync(&mut self, _: &mut dyn Block) -> Res<()> { Ok(()) }
}
