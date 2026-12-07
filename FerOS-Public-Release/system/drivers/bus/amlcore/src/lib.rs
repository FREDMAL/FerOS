//! Interpretador MINIMO de AML. Carrega o namespace de DSDT/SSDT e executa metodos (If/While/Store/aritmetica/Buffer/Package/Field...).
//! NAO e um interpretador completo: opcodes nao suportados devolvem erro com o offset (nunca panico). Todo acesso a hardware passa pelo
//! trait `Host`; o `Sandbox` devolve 0 / o ultimo valor escrito e REGISTRA cada acesso, entao rodar com ele nao toca em nada.
#![cfg_attr(not(test), no_std)]
extern crate alloc;
pub mod battery;
pub mod engine;
use alloc::{collections::BTreeMap, format, rc::Rc, string::{String, ToString}, vec, vec::Vec};
use core::cell::RefCell;

pub type Buf = Rc<RefCell<Vec<u8>>>;
pub type Pkg = Rc<RefCell<Vec<Val>>>;

#[derive(Clone, Debug)]
pub enum Place { Byte(Buf, usize), Elem(Pkg, usize) }
#[derive(Clone, Debug)]
pub enum Val { Un, Int(u64), Str(String), Buf(Buf), Pkg(Pkg), Ref(Place) }
#[derive(Debug)]
pub enum Flow { Break, Continue, Return(Val) }
#[derive(Debug)]
pub enum E { Flow(Flow), Msg(String) }
pub type R<T> = Result<T, E>;
fn bad<T>(m: impl Into<String>) -> R<T> { Err(E::Msg(m.into())) }

pub trait Host {
    fn read(&mut self, space: u8, addr: u64, bits: u32) -> u64;
    fn write(&mut self, space: u8, addr: u64, bits: u32, v: u64);
    fn notify(&mut self, _path: &str, _v: u64) {}
    fn osi(&mut self, _s: &str) -> bool { false }
}

/// Host seguro: nao toca em hardware. Devolve o ultimo valor escrito no mesmo (espaco, endereco) ou 0, e registra os acessos.
#[derive(Default)]
pub struct Sandbox { pub log: Vec<(u8, u64, u32, bool, u64)>, pub regs: BTreeMap<(u8, u64), u64>, pub notifies: Vec<(String, u64)>, pub osi_year: u32,
    /// Leitura REAL (so leitura) de memoria fisica, se o chamador fornecer: `Some(valor)` se o endereco e permitido. Escritas continuam so no sandbox.
    pub memfn: Option<fn(u64, u32) -> Option<u64>>, pub mem_miss: Vec<u64>, pub mem_hits: usize }
impl Sandbox { pub fn new() -> Self { Sandbox { osi_year: 2015, ..Default::default() } } }
impl Host for Sandbox {
    fn read(&mut self, space: u8, addr: u64, bits: u32) -> u64 {
        let mut v = self.regs.get(&(space, addr)).copied();
        if v.is_none() && space == 0 {
            if let Some(f) = self.memfn { match f(addr, bits) { Some(x) => { self.mem_hits += 1; v = Some(x); } None => { if self.mem_miss.len() < 64 && !self.mem_miss.contains(&(addr & !0xFFF)) { self.mem_miss.push(addr & !0xFFF); } } } }
        }
        let v = v.unwrap_or(0);
        if self.log.len() < 4096 { self.log.push((space, addr, bits, false, v)); }
        v
    }
    fn write(&mut self, space: u8, addr: u64, bits: u32, v: u64) {
        self.regs.insert((space, addr), v);
        if self.log.len() < 4096 { self.log.push((space, addr, bits, true, v)); }
    }
    fn notify(&mut self, path: &str, v: u64) { if self.notifies.len() < 256 { self.notifies.push((path.into(), v)); } }
    fn osi(&mut self, s: &str) -> bool {
        if let Some(r) = s.strip_prefix("Windows ") {
            let y: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            return y.parse::<u32>().map_or(false, |y| y <= self.osi_year);
        }
        matches!(s, "Module Device" | "Processor Device" | "3.0 Thermal Model" | "3.0 _SCP Extensions" | "Processor Aggregator Device")
    }
}

#[derive(Clone, Debug)]
enum Kind {
    Scope, Device, Other,
    Name(Val),
    Method { tbl: usize, start: usize, end: usize, args: u8 },
    Region { space: u8, off: u64, len: u64 },
    Field { region: usize, bit: u64, bits: u32, acc: u8, upd: u8 },
    IdxField { idx: usize, data: usize, bit: u64, bits: u32, acc: u8, upd: u8 },
    BufField { buf: Buf, bit: u64, bits: u64 },
    Alias(usize),
    Builtin(u8),
}
struct Node { name: [u8; 4], parent: usize, kind: Kind }
enum LNode { Val(Val), Bits(Buf, u64, u64) }
struct Ctx { tbl: usize, scope: usize, locals: [Val; 8], args: [Val; 7], names: Vec<([u8; 4], LNode)>, top: bool }
struct Path { root: bool, carets: usize, segs: Vec<[u8; 4]> }

fn rb(t: &[u8], p: usize) -> R<u8> { t.get(p).copied().ok_or_else(|| E::Msg(format!("fim da tabela @{:#x}", p))) }
fn ru16(t: &[u8], p: usize) -> R<u64> { Ok(rb(t, p)? as u64 | (rb(t, p + 1)? as u64) << 8) }
fn ru32(t: &[u8], p: usize) -> R<u64> { Ok(ru16(t, p)? | ru16(t, p + 2)? << 16) }
fn is_lead(b: u8) -> bool { b.is_ascii_uppercase() || b == b'_' || b == 0x5C || b == 0x5E || b == 0x2E || b == 0x2F }
fn key(s: [u8; 4]) -> u32 { u32::from_le_bytes(s) }
fn seg_str(s: &[u8; 4]) -> String { s.iter().map(|&c| if c.is_ascii_graphic() { c as char } else { '?' }).collect() }

fn pkg_len(t: &[u8], p: &mut usize) -> R<usize> {
    let b = rb(t, *p)?; *p += 1;
    let n = (b >> 6) as usize;
    if n == 0 { return Ok((b & 0x3f) as usize); }
    let mut l = (b & 0x0f) as usize;
    for i in 0..n { l |= (rb(t, *p)? as usize) << (4 + 8 * i); *p += 1; }
    Ok(l)
}
fn parse_path(t: &[u8], p: &mut usize) -> R<Path> {
    let (mut root, mut carets) = (false, 0);
    if rb(t, *p)? == 0x5C { root = true; *p += 1; } else { while rb(t, *p)? == 0x5E { carets += 1; *p += 1; } }
    let n = match rb(t, *p)? { 0x00 => { *p += 1; 0 } 0x2E => { *p += 1; 2 } 0x2F => { let n = rb(t, *p + 1)? as usize; *p += 2; n } b if b.is_ascii_uppercase() || b == b'_' => 1, b => return bad(format!("nome invalido {:#x} @{:#x}", b, *p)) };
    let mut segs = Vec::new();
    for _ in 0..n {
        let s = t.get(*p..*p + 4).ok_or_else(|| E::Msg("nome cortado".into()))?;
        if !(s[0].is_ascii_uppercase() || s[0] == b'_') { return bad(format!("segmento invalido @{:#x}", *p)); }
        segs.push([s[0], s[1], s[2], s[3]]);
        *p += 4;
    }
    Ok(Path { root, carets, segs })
}

pub struct Interp<H: Host> {
    pub host: H,
    ns: Vec<Node>,
    map: BTreeMap<(usize, u32), usize>,
    tables: Vec<Rc<Vec<u8>>>,
    int32: bool,
    pub budget: u64,
    depth: u32,
    nest: u32,
    timer: u64,
    pub errors: Vec<String>,
}

impl<H: Host> Interp<H> {
    pub fn new(host: H) -> Self {
        let mut s = Interp { host, ns: Vec::new(), map: BTreeMap::new(), tables: Vec::new(), int32: false, budget: 5_000_000, depth: 0, nest: 0, timer: 0, errors: Vec::new() };
        s.ns.push(Node { name: *b"\\___", parent: 0, kind: Kind::Scope });
        for n in [b"_SB_", b"_GPE", b"_PR_", b"_TZ_", b"_SI_"] { s.add(0, *n, Kind::Scope); }
        s.add(0, *b"_OSI", Kind::Builtin(0));
        s.add(0, *b"_REV", Kind::Name(Val::Int(2)));
        s.add(0, *b"_OS_", Kind::Name(Val::Str("Microsoft Windows NT".into())));
        s.add(0, *b"_GL_", Kind::Other);
        s
    }
    fn add(&mut self, parent: usize, name: [u8; 4], kind: Kind) -> usize {
        if let Some(&i) = self.map.get(&(parent, key(name))) {
            if !matches!(kind, Kind::Scope) { self.ns[i].kind = kind; }
            return i;
        }
        self.ns.push(Node { name, parent, kind });
        let i = self.ns.len() - 1;
        self.map.insert((parent, key(name)), i);
        i
    }
    pub fn node_count(&self) -> usize { self.ns.len() }
    pub fn path(&self, mut n: usize) -> String {
        let mut parts = Vec::new();
        while n != 0 { parts.push(seg_str(&self.ns[n].name)); n = self.ns[n].parent; }
        parts.reverse();
        format!("\\{}", parts.join("."))
    }
    pub fn devices(&self) -> Vec<usize> { (0..self.ns.len()).filter(|&i| matches!(self.ns[i].kind, Kind::Device)).collect() }
    pub fn child(&self, n: usize, name: &str) -> Option<usize> {
        let b = name.as_bytes();
        if b.len() != 4 { return None; }
        self.map.get(&(n, key([b[0], b[1], b[2], b[3]]))).copied()
    }
    pub fn children(&self, n: usize) -> Vec<String> { (0..self.ns.len()).filter(|&i| i != 0 && self.ns[i].parent == n).map(|i| seg_str(&self.ns[i].name)).collect() }
    pub fn find(&self, path: &str) -> Option<usize> {
        let mut cur = 0;
        for s in path.trim_start_matches('\\').split('.') {
            if s.is_empty() { continue; }
            let mut seg = [b'_'; 4];
            for (i, c) in s.bytes().take(4).enumerate() { seg[i] = c; }
            cur = *self.map.get(&(cur, key(seg)))?;
        }
        Some(cur)
    }
    /// Bytes do corpo de um metodo (diagnostico: da para decodificar a mao o que o firmware faz).
    pub fn method_bytes(&self, path: &str) -> Option<Vec<u8>> {
        let n = self.find(path)?;
        match self.ns[n].kind { Kind::Method { tbl, start, end, .. } => self.tables.get(tbl).and_then(|t| t.get(start..end.min(t.len()))).map(|b| b.to_vec()), _ => None }
    }
    /// Resumo de um no (diagnostico): tipo, regiao/bits dos campos, valor dos `Name`.
    pub fn describe(&self, path: &str) -> String {
        let Some(n) = self.find(path) else { return "nao existe".into() };
        match &self.ns[n].kind {
            Kind::Name(v) => format!("Name={}", match v { Val::Int(i) => format!("{:x}", i), Val::Str(x) => x.clone(), Val::Buf(_) => "buffer".into(), Val::Pkg(_) => "pacote".into(), _ => "?".into() }),
            Kind::Field { region, bit, bits, acc, .. } => match &self.ns[*region].kind {
                Kind::Region { space, off, .. } => format!("Field regiao {} esp{} base {:x} bit {} +{} acc{}", self.path(*region), space, off, bit, bits, acc),
                _ => "Field (regiao ?)".into(),
            },
            Kind::IdxField { bit, bits, .. } => format!("IndexField bit {} +{}", bit, bits),
            Kind::Method { start, end, args, .. } => format!("Method {} bytes, {} args", end - start, args),
            Kind::Region { space, off, len } => format!("Region esp{} base {:x} len {:x}", space, off, len),
            Kind::BufField { bit, bits, .. } => format!("BufField bit {} +{}", bit, bits),
            Kind::Alias(_) => "Alias".into(), Kind::Builtin(_) => "Builtin".into(), Kind::Scope => "Scope".into(), Kind::Device => "Device".into(), Kind::Other => "Other".into(),
        }
    }
    pub fn is_method(&self, n: usize) -> bool { matches!(self.ns[n].kind, Kind::Method { .. }) }

    // ---------- carga ----------
    /// Carrega uma tabela completa (com cabecalho de 36 bytes). A primeira deve ser a DSDT (a revisao define aritmetica de 32/64 bits).
    pub fn load(&mut self, table: &[u8]) {
        if self.tables.is_empty() { self.int32 = table.get(8).map_or(false, |&r| r < 2); }
        self.tables.push(Rc::new(table.to_vec()));
        let tbl = self.tables.len() - 1;
        let len = table.len();
        if let Err(e) = self.load_terms(tbl, 36, len, 0) { self.errors.push(format!("carga {}", Self::emsg(&e))); }
    }
    fn load_nested(&mut self, tbl: usize, start: usize, end: usize, scope: usize) {
        if let Err(e) = self.load_terms(tbl, start, end, scope) { let m = Self::emsg(&e); if self.errors.len() < 16 { self.errors.push(format!("carga {}", m)); } }
    }
    fn emsg(e: &E) -> String { match e { E::Msg(m) => m.clone(), E::Flow(_) => "fluxo".into() } }
    fn new_ctx(&self, tbl: usize, scope: usize, top: bool) -> Ctx {
        Ctx { tbl, scope, locals: core::array::from_fn(|_| Val::Un), args: core::array::from_fn(|_| Val::Un), names: Vec::new(), top }
    }
    fn lookup(&self, scope: usize, pa: &Path) -> Option<usize> {
        let (mut cur, rest): (usize, &[[u8; 4]]);
        if pa.root { cur = 0; rest = &pa.segs; }
        else if pa.carets > 0 { cur = scope; for _ in 0..pa.carets { cur = self.ns[cur].parent; } rest = &pa.segs; }
        else {
            let first = *pa.segs.first()?;
            let mut s = scope;
            loop {
                if let Some(&i) = self.map.get(&(s, key(first))) { cur = i; break; }
                if s == 0 { return None; }
                s = self.ns[s].parent;
            }
            rest = &pa.segs[1..];
        }
        for sg in rest { cur = *self.map.get(&(cur, key(*sg)))?; }
        while let Kind::Alias(t) = self.ns[cur].kind { cur = t; }
        Some(cur)
    }
    fn create(&mut self, scope: usize, pa: &Path, kind: Kind) -> R<usize> {
        let mut cur = if pa.root { 0 } else { let mut c = scope; for _ in 0..pa.carets { c = self.ns[c].parent; } c };
        let n = pa.segs.len();
        if n == 0 { return bad("nome vazio"); }
        for sg in &pa.segs[..n - 1] { cur = match self.map.get(&(cur, key(*sg))) { Some(&i) => i, None => self.add(cur, *sg, Kind::Scope) }; }
        Ok(self.add(cur, pa.segs[n - 1], kind))
    }
    fn load_terms(&mut self, tbl: usize, start: usize, end: usize, scope: usize) -> R<()> {
        let t = self.tables[tbl].clone();
        let mut p = start;
        let end = end.min(t.len());
        while p < end {
            let op = rb(&t, p)?;
            match op {
                0x10 => { let s = p + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let pa = parse_path(&t, &mut q)?;
                    let n = match self.lookup(scope, &pa) { Some(n) => n, None => self.create(scope, &pa, Kind::Scope)? };
                    self.load_nested(tbl, q, s + l, n); p = s + l; }
                0xA0 => { let s = p + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let end = s + l;
                    // Carga de diagnostico: define o que estiver em AMBOS os ramos (a condicao depende do estado da BIOS)
                    let mut c = self.new_ctx(tbl, scope, true);
                    match self.step(&mut c, &mut q) { Ok(_) => self.load_nested(tbl, q, end, scope), Err(e) => self.errors.push(format!("If@{:#x} {}", p, Self::emsg(&e))) }
                    p = end;
                    if t.get(p) == Some(&0xA1) { let s2 = p + 1; let mut q2 = s2; let l2 = pkg_len(&t, &mut q2)?; self.load_nested(tbl, q2, s2 + l2, scope); p = s2 + l2; } }
                0x08 => { p += 1; let pa = parse_path(&t, &mut p)?; let mut c = self.new_ctx(tbl, scope, true);
                    let v = match self.step(&mut c, &mut p) { Ok(v) => v, Err(e) => { self.errors.push(format!("Name {} {}", pa.segs.last().map_or(String::new(), seg_str), Self::emsg(&e))); return Err(e); } };
                    self.create(scope, &pa, Kind::Name(v))?; }
                0x14 => { let s = p + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let pa = parse_path(&t, &mut q)?; let flags = rb(&t, q)?; q += 1;
                    self.create(scope, &pa, Kind::Method { tbl, start: q, end: s + l, args: flags & 7 })?; p = s + l; }
                0x06 => { p += 1; let src = parse_path(&t, &mut p)?; let dst = parse_path(&t, &mut p)?;
                    if let Some(s) = self.lookup(scope, &src) { self.create(scope, &dst, Kind::Alias(s))?; } }
                0x15 => { p += 1; parse_path(&t, &mut p)?; p += 2; }
                0xA3 => p += 1,
                0x5B => { let ex = rb(&t, p + 1)?; p += 2;
                    match ex {
                        0x82 | 0x83 | 0x84 | 0x85 => { let s = p; let mut q = s; let l = pkg_len(&t, &mut q)?; let pa = parse_path(&t, &mut q)?;
                            q += match ex { 0x83 => 6, 0x84 => 3, _ => 0 };
                            let n = self.create(scope, &pa, if ex == 0x82 { Kind::Device } else { Kind::Other })?;
                            self.load_nested(tbl, q, s + l, n); p = s + l; }
                        0x01 => { let pa = parse_path(&t, &mut p)?; p += 1; self.create(scope, &pa, Kind::Other)?; }
                        0x02 => { let pa = parse_path(&t, &mut p)?; self.create(scope, &pa, Kind::Other)?; }
                        0x80 => { let pa = parse_path(&t, &mut p)?; let space = rb(&t, p)?; p += 1;
                            let mut c = self.new_ctx(tbl, scope, true);
                            let off = self.step(&mut c, &mut p).map(|v| self.int(&v)).unwrap_or(0);
                            let len = self.step(&mut c, &mut p).map(|v| self.int(&v)).unwrap_or(0);
                            self.create(scope, &pa, Kind::Region { space, off, len })?; }
                        0x81 => { let s = p; let mut q = s; let l = pkg_len(&t, &mut q)?; let rp = parse_path(&t, &mut q)?; let flags = rb(&t, q)?; q += 1;
                            match self.lookup(scope, &rp) { Some(r) => self.parse_fields(tbl, q, s + l, scope, Some(r), None, flags)?, None => self.errors.push(format!("Field: regiao {} nao achada", rp.segs.last().map_or(String::new(), seg_str))) }
                            p = s + l; }
                        0x86 => { let s = p; let mut q = s; let l = pkg_len(&t, &mut q)?; let ip = parse_path(&t, &mut q)?; let dp = parse_path(&t, &mut q)?; let flags = rb(&t, q)?; q += 1;
                            if let (Some(i), Some(d)) = (self.lookup(scope, &ip), self.lookup(scope, &dp)) { self.parse_fields(tbl, q, s + l, scope, None, Some((i, d)), flags)?; }
                            p = s + l; }
                        0x87 | 0x88 if ex == 0x87 => { let s = p; let mut q = s; let l = pkg_len(&t, &mut q)?; p = s + l; }
                        _ => { p -= 2; let mut c = self.new_ctx(tbl, scope, true); self.step(&mut c, &mut p)?; }
                    } }
                _ => { let mut c = self.new_ctx(tbl, scope, true); self.step(&mut c, &mut p)?; }
            }
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn parse_fields(&mut self, tbl: usize, mut p: usize, end: usize, scope: usize, region: Option<usize>, index: Option<(usize, usize)>, flags: u8) -> R<()> {
        let t = self.tables[tbl].clone();
        let (mut acc, upd) = (flags & 0xf, (flags >> 5) & 3);
        let mut bit = 0u64;
        while p < end {
            match rb(&t, p)? {
                0x00 => { p += 1; bit += pkg_len(&t, &mut p)? as u64; }
                0x01 => { acc = rb(&t, p + 1)? & 0xf; p += 3; }
                0x02 => { p += 1; if rb(&t, p)? == 0x11 { let s = p + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; p = s + l; } else { parse_path(&t, &mut p)?; } }
                0x03 => { acc = rb(&t, p + 1)? & 0xf; p += 4; }
                _ => { let s = t.get(p..p + 4).ok_or_else(|| E::Msg("campo cortado".into()))?; let name = [s[0], s[1], s[2], s[3]]; p += 4;
                    let bits = pkg_len(&t, &mut p)? as u32;
                    let kind = match (region, index) {
                        (Some(r), _) => Kind::Field { region: r, bit, bits, acc, upd },
                        (_, Some((i, d))) => Kind::IdxField { idx: i, data: d, bit, bits, acc, upd },
                        _ => Kind::Other };
                    self.add(scope, name, kind);
                    bit += bits as u64; }
            }
        }
        Ok(())
    }

    // ---------- valores ----------
    pub fn int(&self, v: &Val) -> u64 {
        match v {
            Val::Int(i) => *i,
            Val::Buf(b) => b.borrow().iter().take(8).enumerate().fold(0u64, |a, (i, &x)| a | (x as u64) << (8 * i)),
            Val::Ref(Place::Byte(b, i)) => b.borrow().get(*i).copied().unwrap_or(0) as u64,
            Val::Ref(Place::Elem(p, i)) => p.borrow().get(*i).map_or(0, |x| self.int(x)),
            Val::Str(s) => u64::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or(0),
            _ => 0,
        }
    }
    fn mask(&self, v: u64) -> u64 { if self.int32 { v & 0xFFFF_FFFF } else { v } }
    fn ones(&self) -> u64 { self.mask(u64::MAX) }
    fn bytes_of(&self, v: &Val) -> Vec<u8> {
        match v { Val::Buf(b) => b.borrow().clone(), Val::Str(s) => s.as_bytes().to_vec(), other => self.int(other).to_le_bytes().to_vec() }
    }
    fn deep(v: &Val) -> Val { match v { Val::Buf(b) => Val::Buf(Rc::new(RefCell::new(b.borrow().clone()))), o => o.clone() } }

    fn chunk(&mut self, tgt: (Option<usize>, Option<(usize, usize)>), ci: u64, w: u32, wr: Option<u64>) -> R<u64> {
        match tgt {
            (Some(r), _) => {
                let (space, off) = match self.ns[r].kind { Kind::Region { space, off, .. } => (space, off), _ => return bad("campo sem regiao") };
                let mut addr = off.wrapping_add(ci * (w as u64 / 8));
                if space == 2 { let adr = self.pci_adr(r); addr = adr << 16 | (addr & 0xFFFF); }
                match wr { None => Ok(self.host.read(space, addr, w)), Some(v) => { self.host.write(space, addr, w, v); Ok(0) } }
            }
            (_, Some((i, d))) => {
                self.field_rw(i, Some(vec![(ci * (w as u64 / 8)) as u8, (ci * (w as u64 / 8) >> 8) as u8, 0, 0]))?;
                match wr { None => { let b = self.field_rw(d, None)?; Ok(b.iter().take(8).enumerate().fold(0u64, |a, (k, &x)| a | (x as u64) << (8 * k))) }
                    Some(v) => { self.field_rw(d, Some(v.to_le_bytes().to_vec()))?; Ok(0) } }
            }
            _ => bad("campo sem destino"),
        }
    }
    fn pci_adr(&self, region: usize) -> u64 {
        let dev = self.ns[region].parent;
        match self.child(dev, "_ADR").map(|n| &self.ns[n].kind) { Some(Kind::Name(Val::Int(a))) => *a, _ => 0 }
    }
    fn field_rw(&mut self, n: usize, wr: Option<Vec<u8>>) -> R<Vec<u8>> {
        let (tgt, bit, bits, acc, upd) = match self.ns[n].kind {
            Kind::Field { region, bit, bits, acc, upd } => ((Some(region), None), bit, bits as u64, acc, upd),
            Kind::IdxField { idx, data, bit, bits, acc, upd } => ((None, Some((idx, data))), bit, bits as u64, acc, upd),
            _ => return bad("nao e campo"),
        };
        if bits == 0 { return Ok(Vec::new()); }
        if bits > 4096 { return bad("campo grande demais"); }
        let w: u32 = match acc { 2 => 16, 3 => 32, 4 => 64, _ => 8 };
        let wide = w as u64;
        let mut out = vec![0u8; ((bits + 7) / 8) as usize];
        for ci in bit / wide..=(bit + bits - 1) / wide {
            let cs = ci * wide;
            let (lo, hi) = (cs.max(bit), (cs + wide).min(bit + bits));
            let full = lo == cs && hi == cs + wide;
            let wmask = if w == 64 { u64::MAX } else { (1u64 << w) - 1 };
            match &wr {
                None => { let v = self.chunk(tgt, ci, w, None)?;
                    for b in lo..hi { if (v >> (b - cs)) & 1 == 1 { let ob = (b - bit) as usize; out[ob / 8] |= 1 << (ob % 8); } } }
                Some(src) => {
                    let mut v = if full { 0 } else { match upd { 0 => self.chunk(tgt, ci, w, None)?, 1 => wmask, _ => 0 } };
                    for b in lo..hi { let ob = (b - bit) as usize; let bv = src.get(ob / 8).map_or(0, |x| (x >> (ob % 8)) & 1) as u64; v = (v & !(1u64 << (b - cs))) | (bv << (b - cs)); }
                    self.chunk(tgt, ci, w, Some(v & wmask))?;
                }
            }
        }
        Ok(out)
    }
    fn bits_to_val(&self, bytes: Vec<u8>, bits: u64) -> Val {
        if bits <= 64 { Val::Int(bytes.iter().take(8).enumerate().fold(0u64, |a, (i, &x)| a | (x as u64) << (8 * i))) } else { Val::Buf(Rc::new(RefCell::new(bytes))) }
    }
    fn bufbits_rw(buf: &Buf, bit: u64, bits: u64, wr: Option<&[u8]>) -> Vec<u8> {
        let bits = bits.min(4096);
        let mut out = vec![0u8; ((bits + 7) / 8) as usize];
        let mut b = buf.borrow_mut();
        for k in 0..bits {
            let (sb, ob) = ((bit + k) as usize, k as usize);
            if sb / 8 >= b.len() { break; }
            match wr {
                None => if (b[sb / 8] >> (sb % 8)) & 1 == 1 { out[ob / 8] |= 1 << (ob % 8); },
                Some(src) => { let v = src.get(ob / 8).map_or(0, |x| (x >> (ob % 8)) & 1); b[sb / 8] = (b[sb / 8] & !(1 << (sb % 8))) | (v << (sb % 8)); }
            }
        }
        out
    }
    fn read_node(&mut self, n: usize) -> R<Val> {
        match self.ns[n].kind.clone() {
            Kind::Name(v) => Ok(v),
            Kind::Field { bits, .. } | Kind::IdxField { bits, .. } => { let b = self.field_rw(n, None)?; Ok(self.bits_to_val(b, bits as u64)) }
            Kind::BufField { buf, bit, bits } => { let b = Self::bufbits_rw(&buf, bit, bits, None); Ok(self.bits_to_val(b, bits)) }
            _ => Ok(Val::Un),
        }
    }
    fn write_node(&mut self, n: usize, v: Val) -> R<()> {
        match self.ns[n].kind.clone() {
            Kind::Name(old) => { self.ns[n].kind = Kind::Name(Self::assign(&old, v)); Ok(()) }
            Kind::Field { .. } | Kind::IdxField { .. } => { let b = self.bytes_of(&v); self.field_rw(n, Some(b))?; Ok(()) }
            Kind::BufField { buf, bit, bits } => { let b = self.bytes_of(&v); Self::bufbits_rw(&buf, bit, bits, Some(&b)); Ok(()) }
            _ => Ok(()),
        }
    }
    /// Store em um objeto existente: buffer->buffer copia NO LUGAR (mantem os campos criados sobre ele).
    fn assign(old: &Val, v: Val) -> Val {
        match (old, &v) {
            (Val::Buf(o), Val::Buf(n)) => { if !Rc::ptr_eq(o, n) { let src = n.borrow().clone(); let mut d = o.borrow_mut(); for (i, x) in d.iter_mut().enumerate() { *x = src.get(i).copied().unwrap_or(0); } } old.clone() }
            (Val::Buf(o), Val::Int(i)) => { let mut d = o.borrow_mut(); for (k, x) in d.iter_mut().enumerate() { *x = if k < 8 { (*i >> (8 * k)) as u8 } else { 0 }; } old.clone() }
            _ => Self::deep(&v),
        }
    }
    fn write_place(&mut self, pl: &Place, v: &Val) {
        match pl {
            Place::Byte(b, i) => { if let Some(x) = b.borrow_mut().get_mut(*i) { *x = self.int(v) as u8; } }
            Place::Elem(p, i) => { if let Some(x) = p.borrow_mut().get_mut(*i) { *x = Self::deep(v); } }
        }
    }

    // ---------- execucao ----------
    fn call(&mut self, n: usize, args: Vec<Val>) -> R<Val> {
        match self.ns[n].kind.clone() {
            Kind::Builtin(0) => { let s = match args.first() { Some(Val::Str(s)) => s.clone(), _ => String::new() }; let r = self.host.osi(&s); Ok(Val::Int(if r { self.ones() } else { 0 })) }
            Kind::Method { tbl, start, end, .. } => {
                if self.depth >= 32 { return bad("recursao demais"); }
                self.depth += 1;
                let mut c = self.new_ctx(tbl, n, false);
                for (i, a) in args.into_iter().take(7).enumerate() { c.args[i] = a; }
                let mut p = start;
                let mut res = Ok(Val::Int(0));
                while p < end {
                    match self.step(&mut c, &mut p) {
                        Ok(_) => {}
                        Err(E::Flow(Flow::Return(v))) => { res = Ok(v); break; }
                        Err(E::Flow(_)) => {}
                        Err(e) => { res = Err(e); break; }
                    }
                }
                self.depth -= 1;
                res
            }
            _ => self.read_node(n),
        }
    }
    pub fn eval_node(&mut self, n: usize) -> R<Val> {
        match self.ns[n].kind {
            Kind::Method { args, .. } => self.call(n, vec![Val::Int(0); args as usize]),
            _ => self.read_node(n),
        }
    }
    /// Chama um metodo pelo caminho com argumentos inteiros (faltando argumentos ficam sem valor).
    pub fn call_path(&mut self, path: &str, args: &[u64]) -> R<Val> {
        match self.find(path) { Some(n) => self.call(n, args.iter().map(|&a| Val::Int(a)).collect()), None => bad(format!("{} nao existe", path)) }
    }
    pub fn call_node(&mut self, n: usize, args: &[u64]) -> R<Val> { self.call(n, args.iter().map(|&a| Val::Int(a)).collect()) }
    /// Avalia um nome/metodo e devolve os bytes se o resultado for um buffer (por exemplo `_AEI`).
    pub fn buffer_of(&mut self, n: usize) -> Option<Vec<u8>> { match self.eval_node(n) { Ok(Val::Buf(b)) => Some(b.borrow().clone()), _ => None } }
    pub fn eval_path(&mut self, path: &str) -> R<Val> { match self.find(path) { Some(n) => self.eval_node(n), None => bad(format!("{} nao existe", path)) } }
    /// Identificador de hardware (`_HID`, ou o primeiro `_CID` se `cid`): string ou EISAID decodificado.
    pub fn hid_of(&mut self, dev: usize, cid: bool) -> Option<String> {
        let c = self.child(dev, if cid { "_CID" } else { "_HID" })?;
        let v = self.eval_node(c).ok()?;
        let v = match v { Val::Pkg(p) => p.borrow().first().cloned()?, o => o };
        match v { Val::Str(s) => Some(s), Val::Int(i) if i != 0 => Some(eisa(i as u32)), _ => None }
    }
    pub fn crs(&mut self, dev: usize) -> R<Vec<u8>> {
        let c = match self.child(dev, "_CRS") { Some(c) => c, None => return bad("sem _CRS") };
        match self.eval_node(c)? { Val::Buf(b) => Ok(b.borrow().clone()), _ => bad("_CRS nao devolveu buffer") }
    }

    fn block(&mut self, c: &mut Ctx, p: &mut usize, end: usize) -> R<()> { while *p < end { self.step(c, p)?; } Ok(()) }
    fn target_peek_null(&self, c: &Ctx, p: usize) -> bool { self.tables[c.tbl].get(p) == Some(&0) }
    fn named_in_ctx<'a>(c: &'a Ctx, pa: &Path) -> Option<&'a LNode> {
        if !pa.root && pa.carets == 0 && pa.segs.len() == 1 { c.names.iter().rev().find(|(n, _)| *n == pa.segs[0]).map(|(_, l)| l) } else { None }
    }
    fn full_name(&self, c: &Ctx, pa: &Path) -> String {
        match self.lookup(c.scope, pa) { Some(n) => self.path(n), None => pa.segs.iter().map(seg_str).collect::<Vec<_>>().join(".") }
    }

    fn store_target(&mut self, c: &mut Ctx, p: &mut usize, v: Val) -> R<()> {
        let t = self.tables[c.tbl].clone();
        let op = rb(&t, *p)?;
        match op {
            0x00 => { *p += 1; }
            0x60..=0x67 => { *p += 1; c.locals[(op - 0x60) as usize] = Self::deep(&v); }
            0x68..=0x6E => { *p += 1; c.args[(op - 0x68) as usize] = Self::deep(&v); }
            0x5B if rb(&t, *p + 1)? == 0x31 => { *p += 2; }
            0x88 | 0x83 => { let r = self.step(c, p)?; if let Val::Ref(pl) = r { self.write_place(&pl, &v); } }
            _ => {
                let pa = parse_path(&t, p)?;
                if let Some(l) = Self::named_in_ctx(c, &pa) {
                    match l {
                        LNode::Bits(b, bit, bits) => { let by = self.bytes_of(&v); Self::bufbits_rw(&b.clone(), *bit, *bits, Some(&by)); }
                        LNode::Val(_) => { let i = c.names.iter().rposition(|(n, _)| *n == pa.segs[0]).unwrap_or(0); let old = match &c.names[i].1 { LNode::Val(o) => o.clone(), _ => Val::Un }; c.names[i].1 = LNode::Val(Self::assign(&old, v)); }
                    }
                } else if let Some(n) = self.lookup(c.scope, &pa) { self.write_node(n, v)?; }
                else { return bad(format!("destino {} nao existe", pa.segs.last().map_or(String::new(), seg_str))); }
            }
        }
        Ok(())
    }
    fn args_n(&mut self, c: &mut Ctx, p: &mut usize, n: usize) -> R<Vec<Val>> { let mut v = Vec::new(); for _ in 0..n { v.push(self.step(c, p)?); } Ok(v) }
    fn cmp(&self, a: &Val, b: &Val) -> core::cmp::Ordering {
        match (a, b) {
            (Val::Int(_), _) | (_, Val::Int(_)) => self.int(a).cmp(&self.int(b)),
            _ => self.bytes_of(a).cmp(&self.bytes_of(b)),
        }
    }
    fn create_bitfield(&mut self, c: &mut Ctx, p: &mut usize, unit: u64, bits: u64) -> R<Val> {
        let src = self.step(c, p)?;
        let idx = self.step(c, p)?; let idx = self.int(&idx);
        let t = self.tables[c.tbl].clone();
        let pa = parse_path(&t, p)?;
        let buf = match src { Val::Buf(b) => b, _ => return bad("CreateField sobre algo que nao e buffer") };
        let bit = idx * unit;
        if c.top { self.create(c.scope, &pa, Kind::BufField { buf, bit, bits })?; }
        else if let [n] = pa.segs[..] { c.names.push((n, LNode::Bits(buf, bit, bits))); }
        Ok(Val::Un)
    }

    fn step(&mut self, c: &mut Ctx, p: &mut usize) -> R<Val> {
        if self.nest >= 120 { return bad("expressao funda demais"); }
        self.nest += 1;
        let r = self.step_inner(c, p);
        self.nest -= 1;
        r
    }
    fn step_inner(&mut self, c: &mut Ctx, p: &mut usize) -> R<Val> {
        if self.budget == 0 { return bad("limite de passos"); }
        self.budget -= 1;
        let t = self.tables[c.tbl].clone();
        let at = *p;
        let op = rb(&t, at)?;
        macro_rules! bin { ($f:expr) => {{ *p += 1; let a = self.step(c, p)?; let b = self.step(c, p)?; let (x, y) = (self.int(&a), self.int(&b)); let r = self.mask($f(x, y)); self.store_target(c, p, Val::Int(r))?; Ok(Val::Int(r)) }}; }
        match op {
            0x00 => { *p += 1; Ok(Val::Int(0)) }
            0x01 => { *p += 1; Ok(Val::Int(1)) }
            0xFF => { *p += 1; Ok(Val::Int(self.ones())) }
            0x0A => { *p += 2; Ok(Val::Int(rb(&t, at + 1)? as u64)) }
            0x0B => { *p += 3; Ok(Val::Int(ru16(&t, at + 1)?)) }
            0x0C => { *p += 5; Ok(Val::Int(ru32(&t, at + 1)?)) }
            0x0E => { *p += 9; Ok(Val::Int(ru32(&t, at + 1)? | ru32(&t, at + 5)? << 32)) }
            0x0D => { let mut q = at + 1; let mut s = String::new(); loop { let b = rb(&t, q)?; q += 1; if b == 0 { break; } s.push(b as char); } *p = q; Ok(Val::Str(s)) }
            0x60..=0x67 => { *p += 1; Ok(c.locals[(op - 0x60) as usize].clone()) }
            0x68..=0x6E => { *p += 1; Ok(c.args[(op - 0x68) as usize].clone()) }
            0x11 => { let s = at + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let end = s + l;
                let sz = self.step(c, &mut q)?; let sz = (self.int(&sz) as usize).min(1 << 16);
                let mut v = vec![0u8; sz];
                for (i, b) in t.get(q..end.min(t.len())).unwrap_or(&[]).iter().enumerate() { if i < sz { v[i] = *b; } }
                *p = end; Ok(Val::Buf(Rc::new(RefCell::new(v)))) }
            0x12 | 0x13 => { let s = at + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let end = s + l;
                let n = if op == 0x12 { let n = rb(&t, q)? as usize; q += 1; n } else { let v = self.step(c, &mut q)?; (self.int(&v) as usize).min(4096) };
                let mut items = Vec::new();
                while q < end {
                    let b = rb(&t, q)?;
                    if is_lead(b) { let pa = parse_path(&t, &mut q)?; let v = match self.lookup(c.scope, &pa) { Some(i) if !matches!(self.ns[i].kind, Kind::Method { .. }) => self.read_node(i)?, _ => Val::Un }; items.push(v); }
                    else { items.push(self.step(c, &mut q)?); }
                }
                while items.len() < n { items.push(Val::Un); }
                *p = end; Ok(Val::Pkg(Rc::new(RefCell::new(items)))) }
            0x08 => { *p += 1; let pa = parse_path(&t, p)?; let v = self.step(c, p)?; if let [n] = pa.segs[..] { c.names.push((n, LNode::Val(v))); } Ok(Val::Un) }
            0x70 => { *p += 1; let v = self.step(c, p)?; self.store_target(c, p, v.clone())?; Ok(v) }
            0x71 => { *p += 1; self.step(c, p) }
            0x72 => bin!(|a: u64, b: u64| a.wrapping_add(b)),
            0x74 => bin!(|a: u64, b: u64| a.wrapping_sub(b)),
            0x77 => bin!(|a: u64, b: u64| a.wrapping_mul(b)),
            0x79 => bin!(|a: u64, b: u64| if b >= 64 { 0 } else { a << b }),
            0x7A => bin!(|a: u64, b: u64| if b >= 64 { 0 } else { a >> b }),
            0x7B => bin!(|a: u64, b: u64| a & b),
            0x7C => bin!(|a: u64, b: u64| !(a & b)),
            0x7D => bin!(|a: u64, b: u64| a | b),
            0x7E => bin!(|a: u64, b: u64| !(a | b)),
            0x7F => bin!(|a: u64, b: u64| a ^ b),
            0x85 => { *p += 1; let a = self.step(c, p)?; let b = self.step(c, p)?; let (x, y) = (self.int(&a), self.int(&b)); if y == 0 { return bad("Mod por zero"); } let r = x % y; self.store_target(c, p, Val::Int(r))?; Ok(Val::Int(r)) }
            0x78 => { *p += 1; let a = self.step(c, p)?; let b = self.step(c, p)?; let (x, y) = (self.int(&a), self.int(&b)); if y == 0 { return bad("Divide por zero"); }
                self.store_target(c, p, Val::Int(x % y))?; self.store_target(c, p, Val::Int(x / y))?; Ok(Val::Int(x / y)) }
            0x80 => { *p += 1; let a = self.step(c, p)?; let r = self.mask(!self.int(&a)); self.store_target(c, p, Val::Int(r))?; Ok(Val::Int(r)) }
            0x81 | 0x82 => { *p += 1; let a = self.step(c, p)?; let x = self.mask(self.int(&a));
                let r = if x == 0 { 0 } else if op == 0x81 { 64 - x.leading_zeros() as u64 } else { x.trailing_zeros() as u64 + 1 };
                self.store_target(c, p, Val::Int(r))?; Ok(Val::Int(r)) }
            0x75 | 0x76 => { *p += 1; let q = *p; let v = self.step(c, p)?; let x = self.int(&v); let r = self.mask(if op == 0x75 { x.wrapping_add(1) } else { x.wrapping_sub(1) }); let mut q2 = q; self.store_target(c, &mut q2, Val::Int(r))?; Ok(Val::Int(r)) }
            0x90 | 0x91 => { *p += 1; let a = self.step(c, p)?; let b = self.step(c, p)?; let (x, y) = (self.int(&a) != 0, self.int(&b) != 0); Ok(Val::Int(if (op == 0x90 && x && y) || (op == 0x91 && (x || y)) { self.ones() } else { 0 })) }
            0x92 => { let n = rb(&t, at + 1)?;
                if (0x93..=0x95).contains(&n) { *p += 2; let a = self.step(c, p)?; let b = self.step(c, p)?; let o = self.cmp(&a, &b);
                    let r = match n { 0x93 => o != core::cmp::Ordering::Equal, 0x94 => o != core::cmp::Ordering::Greater, _ => o != core::cmp::Ordering::Less };
                    Ok(Val::Int(if r { self.ones() } else { 0 })) }
                else { *p += 1; let a = self.step(c, p)?; Ok(Val::Int(if self.int(&a) == 0 { self.ones() } else { 0 })) } }
            0x93 | 0x94 | 0x95 => { *p += 1; let a = self.step(c, p)?; let b = self.step(c, p)?; let o = self.cmp(&a, &b);
                let r = match op { 0x93 => o == core::cmp::Ordering::Equal, 0x94 => o == core::cmp::Ordering::Greater, _ => o == core::cmp::Ordering::Less };
                Ok(Val::Int(if r { self.ones() } else { 0 })) }
            0x83 => { *p += 1; let v = self.step(c, p)?; Ok(match v { Val::Ref(Place::Byte(b, i)) => Val::Int(b.borrow().get(i).copied().unwrap_or(0) as u64), Val::Ref(Place::Elem(pk, i)) => pk.borrow().get(i).cloned().unwrap_or(Val::Un), o => o }) }
            0x88 => { *p += 1; let s = self.step(c, p)?; let i = self.step(c, p)?; let i = self.int(&i) as usize;
                let r = match s { Val::Buf(b) => Val::Ref(Place::Byte(b, i)), Val::Pkg(pk) => Val::Ref(Place::Elem(pk, i)),
                    Val::Str(st) => Val::Ref(Place::Byte(Rc::new(RefCell::new(st.into_bytes())), i)), _ => return bad("Index sobre tipo invalido") };
                self.store_target(c, p, r.clone())?; Ok(r) }
            0x87 => { *p += 1; let v = self.step(c, p)?; Ok(Val::Int(match &v { Val::Str(s) => s.len(), Val::Buf(b) => b.borrow().len(), Val::Pkg(k) => k.borrow().len(), _ => 0 } as u64)) }
            0x8E => { *p += 1; let v = self.step(c, p)?; Ok(Val::Int(match v { Val::Un => 0, Val::Int(_) => 1, Val::Str(_) => 2, Val::Buf(_) => 3, Val::Pkg(_) => 4, Val::Ref(_) => 3 })) }
            0x96 | 0x99 => { *p += 1; let v = self.step(c, p)?; let r = if op == 0x99 { Val::Int(self.int(&v)) } else { match v { Val::Buf(_) => v, o => Val::Buf(Rc::new(RefCell::new(self.bytes_of(&o)))) } }; self.store_target(c, p, r.clone())?; Ok(r) }
            0x98 | 0x97 => { *p += 1; let v = self.step(c, p)?; let x = self.int(&v); let s = if op == 0x98 { format!("{:X}", x) } else { format!("{}", x) }; self.store_target(c, p, Val::Str(s.clone()))?; Ok(Val::Str(s)) }
            0x73 => { *p += 1; let a = self.step(c, p)?; let b = self.step(c, p)?;
                let r = match (&a, &b) { (Val::Str(x), Val::Str(y)) => Val::Str(format!("{}{}", x, y)), _ => { let mut v = self.bytes_of(&a); v.extend(self.bytes_of(&b)); Val::Buf(Rc::new(RefCell::new(v))) } };
                self.store_target(c, p, r.clone())?; Ok(r) }
            0x9E => { *p += 1; let s = self.step(c, p)?; let i = self.step(c, p)?; let l = self.step(c, p)?; let (i, l) = (self.int(&i) as usize, self.int(&l) as usize);
                let by = self.bytes_of(&s); let sl: Vec<u8> = by.iter().skip(i).take(l).copied().collect();
                let r = if matches!(s, Val::Str(_)) { Val::Str(sl.iter().map(|&x| x as char).collect()) } else { Val::Buf(Rc::new(RefCell::new(sl))) };
                self.store_target(c, p, r.clone())?; Ok(r) }
            0x9D => { *p += 1; let v = self.step(c, p)?; self.store_target(c, p, v.clone())?; Ok(v) }
            0x86 => { *p += 1; let q = *p; let name = if is_lead(rb(&t, q)?) { let pa = parse_path(&t, p)?; self.full_name(c, &pa) } else { self.step(c, p)?; String::new() };
                let v = self.step(c, p)?; let v = self.int(&v); self.host.notify(&name, v); Ok(Val::Un) }
            0x8A | 0x8B | 0x8C | 0x8D | 0x8F => { *p += 1; let (unit, bits) = match op { 0x8A => (8, 32), 0x8B => (8, 16), 0x8C => (8, 8), 0x8D => (1, 1), _ => (8, 64) }; self.create_bitfield(c, p, unit, bits) }
            _ => self.step_more(c, p, op, at),
        }
    }
}

impl<H: Host> Interp<H> {
    fn step_more(&mut self, c: &mut Ctx, p: &mut usize, op: u8, at: usize) -> R<Val> {
        let t = self.tables[c.tbl].clone();
        match op {
            0xA0 => { let s = at + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let end = s + l;
                let pred = self.step(c, &mut q)?; let taken = self.int(&pred) != 0;
                if taken { self.block(c, &mut q, end)?; }
                *p = end;
                if t.get(end) == Some(&0xA1) { let s2 = end + 1; let mut q2 = s2; let l2 = pkg_len(&t, &mut q2)?; let end2 = s2 + l2;
                    if !taken { self.block(c, &mut q2, end2)?; }
                    *p = end2; }
                Ok(Val::Un) }
            0xA2 => { let s = at + 1; let mut q = s; let l = pkg_len(&t, &mut q)?; let end = s + l; let body = q;
                loop {
                    let mut q = body;
                    let pred = self.step(c, &mut q)?;
                    if self.int(&pred) == 0 { break; }
                    match self.block(c, &mut q, end) { Ok(()) => {}, Err(E::Flow(Flow::Break)) => break, Err(E::Flow(Flow::Continue)) => continue, Err(e) => return Err(e) }
                }
                *p = end; Ok(Val::Un) }
            0xA4 => { *p += 1; let v = self.step(c, p)?; Err(E::Flow(Flow::Return(v))) }
            0xA5 => { *p += 1; Err(E::Flow(Flow::Break)) }
            0x9F => { *p += 1; Err(E::Flow(Flow::Continue)) }
            0xA3 | 0xCC => { *p += 1; Ok(Val::Un) }
            0x5B => { let ex = rb(&t, at + 1)?; *p += 2;
                match ex {
                    0x12 => { let q = *p; let exists = if is_lead(rb(&t, q)?) { let pa = parse_path(&t, p)?; self.lookup(c.scope, &pa).is_some() || Self::named_in_ctx(c, &pa).is_some() } else { self.step(c, p)?; false };
                        let r = if exists { self.ones() } else { 0 }; if self.target_peek_null(c, *p) { *p += 1; } else { let mut q = *p; self.skip_target(c, &mut q)?; *p = q; } Ok(Val::Int(r)) }
                    0x13 => { let src = self.step(c, p)?; let idx = self.step(c, p)?; let bits = self.step(c, p)?; let (idx, bits) = (self.int(&idx), self.int(&bits));
                        let pa = parse_path(&t, p)?;
                        if let Val::Buf(b) = src { if c.top { self.create(c.scope, &pa, Kind::BufField { buf: b, bit: idx, bits })?; } else if let [n] = pa.segs[..] { c.names.push((n, LNode::Bits(b, idx, bits))); } }
                        Ok(Val::Un) }
                    0x21 | 0x22 => { self.step(c, p)?; Ok(Val::Un) }
                    0x23 => { parse_path(&t, p)?; *p += 2; Ok(Val::Int(0)) }
                    0x24 | 0x26 | 0x27 => { parse_path(&t, p)?; Ok(Val::Un) }
                    0x25 => { parse_path(&t, p)?; self.step(c, p)?; Ok(Val::Int(0)) }
                    0x28 | 0x29 => { let v = self.step(c, p)?; let n = self.int(&v);
                        let r = if ex == 0x28 { let (mut r, mut m, mut n) = (0u64, 1u64, n); while n != 0 { r = r.wrapping_add((n & 0xF).wrapping_mul(m)); m = m.wrapping_mul(10); n >>= 4; } r }
                                else { let (mut r, mut sh, mut n) = (0u64, 0u32, n); while n != 0 && sh < 64 { r |= (n % 10) << sh; n /= 10; sh += 4; } r };
                        self.store_target(c, p, Val::Int(r))?; Ok(Val::Int(r)) }
                    0x30 => Ok(Val::Int(2)),
                    0x31 => Ok(Val::Un),
                    0x33 => { self.timer += 100_000; Ok(Val::Int(self.timer)) }
                    0x01 => { parse_path(&t, p)?; *p += 1; Ok(Val::Un) }
                    _ => bad(format!("opcode 5B {:#x} @{:#x}", ex, at)),
                } }
            b if is_lead(b) => {
                let pa = parse_path(&t, p)?;
                if let Some(l) = Self::named_in_ctx(c, &pa) {
                    return Ok(match l { LNode::Val(v) => v.clone(), LNode::Bits(b, bit, bits) => { let (b, bit, bits) = (b.clone(), *bit, *bits); let by = Self::bufbits_rw(&b, bit, bits, None); self.bits_to_val(by, bits) } });
                }
                match self.lookup(c.scope, &pa) {
                    Some(n) => match self.ns[n].kind.clone() {
                        Kind::Method { args, .. } => { let a = self.args_n(c, p, args as usize)?; self.call(n, a) }
                        Kind::Builtin(_) => { let a = self.args_n(c, p, 1)?; self.call(n, a) }
                        _ => self.read_node(n),
                    },
                    None => bad(format!("nome {} nao existe @{:#x}", pa.segs.last().map_or(String::new(), seg_str), at)),
                }
            }
            _ => bad(format!("opcode {:#x} @{:#x}", op, at)),
        }
    }
    /// Pula um alvo (SuperName) sem avaliar.
    fn skip_target(&mut self, c: &mut Ctx, p: &mut usize) -> R<()> {
        let t = self.tables[c.tbl].clone();
        match rb(&t, *p)? {
            0x00 | 0x60..=0x6E => { *p += 1; }
            0x5B => { *p += 2; }
            _ => { parse_path(&t, p)?; }
        }
        Ok(())
    }
}

pub struct Report { pub dev: Vec<String>, pub aml: Vec<String> }

const ALVO: [&str; 9] = ["INT33D3", "INT33D5", "INT33D6", "PNP0C0C", "PNP0C0E", "INT344B", "PNP0C09", "MSHW0040", "INT3472"];
fn emsg_curta(e: &E) -> String { match e { E::Msg(m) => m.chars().take(60).collect(), E::Flow(_) => "fluxo".into() } }
fn curto(s: &str) -> String { let t = s.trim_start_matches("\\_SB_.").trim_start_matches("\\"); t.replace("_.", ".").trim_end_matches('_').into() }

/// Carrega as tabelas (DSDT primeiro) num interpretador SANDBOX (nenhum acesso a hardware) e gera os relatorios: lista de dispositivos e
/// detalhes dos dispositivos de botao/GPIO/EC (_STA, _CRS decodificado, filhos), metodos de evento (_GPE) e os acessos a regioes tentados.
pub fn diagnose(tables: &[&[u8]], memfn: Option<fn(u64, u32) -> Option<u64>>) -> Report {
    let mut sb = Sandbox::new();
    sb.memfn = memfn;
    let mut it = Interp::new(sb);
    for t in tables { it.load(t); }
    let mut aml = Vec::new();
    aml.push(format!("AML: {} nos, {} tabelas, {} erros de carga", it.node_count(), tables.len(), it.errors.len()));
    for e in it.errors.iter().take(4) { aml.push(format!(" ! {}", e.chars().take(70).collect::<String>())); }
    if let Some(g) = it.find("\\_GPE") {
        let mut v = it.children(g); v.sort();
        aml.push(format!("_GPE: {}", v.iter().map(|x| x.trim_end_matches('_').to_string()).collect::<Vec<_>>().join(" ")));
    }
    let mut dev = Vec::new();
    let devs = it.devices();
    dev.push(format!("{} dispositivos: caminho HID sta", devs.len()));
    let mut alvos = Vec::new();
    let mut evals: Vec<String> = Vec::new();
    for &d in &devs {
        it.budget = 300_000;
        let hid = it.hid_of(d, false).or_else(|| it.hid_of(d, true)).unwrap_or_else(|| "-".into());
        let sta = match it.child(d, "_STA") { Some(s) => { it.budget = 300_000; match it.eval_node(s) { Ok(Val::Int(v)) => format!("{:x}", v), Ok(_) => "?".into(), Err(e) => { if evals.len() < 5 { evals.push(format!(" ! {} _STA: {}", curto(&it.path(d)), emsg_curta(&e))); } "err".into() } } } None => "-".into() };
        dev.push(format!("{} {} {}", curto(&it.path(d)), hid, sta));
        if ALVO.contains(&hid.as_str()) { alvos.push((d, hid, sta)); }
    }
    aml.extend(evals);
    for (d, hid, sta) in alvos {
        aml.push(format!("{} {} sta={}", hid, curto(&it.path(d)), sta));
        let mut f = it.children(d); f.sort();
        aml.push(format!("  filhos: {}", f.iter().map(|x| x.trim_end_matches('_').to_string()).collect::<Vec<_>>().join(" ")));
        it.budget = 300_000;
        match it.crs(d) {
            Ok(b) => for l in resources(&b).iter().take(6) { aml.push(format!("  _CRS {}", l)); },
            Err(E::Msg(m)) => aml.push(format!("  _CRS: {}", m.chars().take(60).collect::<String>())),
            Err(_) => {}
        }
    }
    let (hits, miss) = (it.host.mem_hits, it.host.mem_miss.clone());
    if memfn.is_some() { aml.push(format!("memoria ACPI real: {} leituras ok; fora das regioes (paginas): {}", hits, miss.iter().take(6).map(|a| format!("{:x}", a)).collect::<Vec<_>>().join(" "))); }
    let log = core::mem::take(&mut it.host.log);
    aml.push(format!("acessos a regioes (sandbox, {} no total; esp end larg r/w valor):", log.len()));
    let mut seen: Vec<(u8, u64, u32, bool)> = Vec::new();
    for (sp, a, w, wr, v) in log {
        if seen.contains(&(sp, a, w, wr)) { continue; }
        seen.push((sp, a, w, wr));
        if seen.len() > 24 { break; }
        aml.push(format!(" {} {:x} {} {} {:x}", sp, a, w, if wr { "W" } else { "R" }, v));
    }
    for (p, v) in it.host.notifies.iter().take(6) { aml.push(format!(" notify {} {:#x}", curto(p), v)); }
    Report { dev, aml }
}

pub fn eisa(v: u32) -> String {
    let b = v.to_le_bytes();
    let m = ((b[0] as u16) << 8) | b[1] as u16;
    let l = |x: u16| ((x & 31) as u8 + 0x40) as char;
    format!("{}{}{}{:02X}{:02X}", l(m >> 10), l(m >> 5), l(m), b[2], b[3])
}

/// Descreve um buffer de recursos (`_CRS`) em linhas curtas.
pub fn resources(b: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < b.len() {
        let tag = b[p];
        if tag & 0x80 == 0 {
            let (ty, len) = ((tag >> 3) & 0xf, (tag & 7) as usize);
            let d = b.get(p + 1..p + 1 + len).unwrap_or(&[]);
            match ty {
                0xF => break,
                0x4 if d.len() >= 2 => out.push(format!("IRQ mask {:#x}", u16::from_le_bytes([d[0], d[1]]))),
                0x8 if d.len() >= 7 => out.push(format!("IO {:#x}-{:#x}", u16::from_le_bytes([d[1], d[2]]), u16::from_le_bytes([d[3], d[4]]))),
                _ => out.push(format!("pequeno {:#x}", ty)),
            }
            p += 1 + len;
        } else {
            if p + 3 > b.len() { break; }
            let len = u16::from_le_bytes([b[p + 1], b[p + 2]]) as usize;
            let item = b.get(p..p + 3 + len).unwrap_or(&b[p..]);
            let d = &item[3.min(item.len())..];
            let u32at = |o: usize| d.get(o..o + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
            match tag {
                0x86 if d.len() >= 9 => out.push(format!("Mem32Fixed base {:#x} len {:#x}", u32at(1), u32at(5))),
                0x85 if d.len() >= 17 => out.push(format!("Mem32 {:#x}-{:#x} len {:#x}", u32at(1), u32at(5), u32at(13))),
                0x89 if d.len() >= 6 => { let n = d[1] as usize; let irqs: Vec<String> = (0..n).map(|i| format!("{}", u32at(2 + 4 * i))).collect(); out.push(format!("ExtIRQ flags {:#x} irq {}", d[0], irqs.join(","))); }
                0x87 if d.len() >= 23 => out.push(format!("DWordAddr tipo {} {:#x}-{:#x} len {:#x}", d[0], u32at(7), u32at(11), u32at(19))),
                0x8C => out.push(describe_gpio(item)),
                0x8E if d.len() >= 15 && d[2] == 1 => out.push(format!("I2C end {:#x} em {}", u16::from_le_bytes([d[12], d[13]]), core::str::from_utf8(item.get(item.len().saturating_sub(16)..).unwrap_or(&[])).unwrap_or("").trim_matches(|c: char| !c.is_ascii_graphic()))),
                _ => out.push(format!("grande {:#x} len {}", tag, len)),
            }
            p += 3 + len;
        }
        if out.len() > 64 { break; }
    }
    out
}
/// Um pino de interrupcao (GpioInt) de um buffer de recursos: numero global, borda (true) ou nivel, polaridade (0 alta, 1 baixa, 2 ambas).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpioInt { pub pin: u16, pub edge: bool, pub pol: u8 }

/// Extrai todos os GpioInt de um buffer de recursos (`_AEI`/`_CRS`).
pub fn gpio_ints(b: &[u8]) -> Vec<GpioInt> { gpio_all(b, false) }

/// Como `gpio_ints`, e com `io` tambem os GpioIo (botoes do SoC usam GpioIo em varios aparelhos; ai `pol` = 1, ativo em nivel baixo).
pub fn gpio_all(b: &[u8], io: bool) -> Vec<GpioInt> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < b.len() {
        let t = b[p];
        let total = if t & 0x80 == 0 { (t & 7) as usize + 1 } else { match b.get(p + 1..p + 3) { Some(l) => u16::from_le_bytes([l[0], l[1]]) as usize + 3, None => break } };
        if t == 0x79 || total == 0 || p + total > b.len() { break; }
        if t == 0x8C && total >= 23 && (b[p + 4] == 0 || (io && b[p + 4] == 1)) {
            let is_io = b[p + 4] == 1;
            let it = &b[p..p + total];
            let g = |o: usize| u16::from_le_bytes([it[o], it[o + 1]]) as usize;
            let (po, no, fl) = (g(14), g(17), g(7));
            if no > po && no <= it.len() { for c in it[po..no].chunks(2).filter(|c| c.len() == 2) { out.push(GpioInt { pin: u16::from_le_bytes([c[0], c[1]]), edge: fl & 1 != 0, pol: if is_io { 1 } else { ((fl >> 1) & 3) as u8 } }); } }
        }
        p += total;
    }
    out
}

fn describe_gpio(it: &[u8]) -> String {
    let g = |o: usize| it.get(o..o + 2).map_or(0usize, |x| u16::from_le_bytes([x[0], x[1]]) as usize);
    if it.len() < 23 { return "GPIO curto".into(); }
    let ty = if it[4] == 0 { "GpioInt" } else { "GpioIo" };
    let (po, no) = (g(14), g(17));
    let pins: Vec<String> = if no > po && no <= it.len() { it[po..no].chunks(2).filter(|c| c.len() == 2).map(|c| format!("{}", u16::from_le_bytes([c[0], c[1]]))).collect() } else { Vec::new() };
    let name = it.get(no..).map(|s| s.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect::<String>()).unwrap_or_default();
    format!("{} pinos [{}] flags {:#x} int {:#x} pull {} em {}", ty, pins.join(","), g(5), g(7), it[9], name)
}

#[cfg(test)]
mod tests;
