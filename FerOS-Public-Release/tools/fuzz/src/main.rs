//! Fuzzer de mutacao simples (sem dependencias): roda cada parser com entradas mutadas,
//! em modo debug (overflow e limites checados), pega panics e travadas (>8 s por entrada).
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static STAMP: AtomicU64 = AtomicU64::new(0);
static CUR: Mutex<Option<(String, Vec<u8>)>> = Mutex::new(None);

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn below(&mut self, n: usize) -> usize { if n == 0 { 0 } else { (self.next() % n as u64) as usize } }
}

const INTERESTING: &[u64] = &[0, 1, 0x7F, 0x80, 0xFF, 0x100, 0x7FFF, 0x8000, 0xFFFF, 0x10000, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFFF_FFFF_FFFF];

/// Mutacoes em offsets escolhidos por `pick` (preferindo `hot` bytes iniciais).
fn mutate(r: &mut Rng, len: usize, hot: usize, out: &mut HashMap<usize, u8>) {
    let n = 1 + r.below(12);
    for _ in 0..n {
        let base = if r.below(4) != 0 { r.below(hot.min(len)) } else { r.below(len) };
        match r.below(5) {
            0 => { out.insert(base, r.next() as u8); }
            1 => { let v = out.get(&base).copied().unwrap_or(0); out.insert(base, v ^ (1 << r.below(8))); }
            2 => { let v = INTERESTING[r.below(INTERESTING.len())]; let w = [1, 2, 4, 8][r.below(4)];
                   for i in 0..w { if base + i < len { out.insert(base + i, (v >> (8 * i)) as u8); } } }
            3 => { let v = r.next() as u8; for i in 0..r.below(64) { if base + i < len { out.insert(base + i, v); } } }
            _ => { let src = r.below(len); for i in 0..r.below(32) { if base + i < len && src + i < len { let v = out.get(&(src + i)).copied(); if let Some(v) = v { out.insert(base + i, v); } } } }
        }
    }
}

fn apply(seed: &[u8], m: &HashMap<usize, u8>, r: &mut Rng) -> Vec<u8> {
    let mut v = seed.to_vec();
    for (&o, &b) in m { if o < v.len() { v[o] = b; } }
    match r.below(10) { 0 => { let c = r.below(v.len() + 1); v.truncate(c); } 1 => { let n = r.below(64); for _ in 0..n { v.push(r.next() as u8); } } _ => {} }
    v
}

// ------------------------------------------------------------------ disco sobreposto (sem copiar a imagem)
struct OverlayBlock<'a> { base: &'a [u8], ov: &'a HashMap<usize, u8>, reads: usize }
impl fatcore::Block for OverlayBlock<'_> {
    fn block_size(&self) -> u32 { 512 }
    fn blocks(&self) -> u64 { self.base.len() as u64 / 512 }
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
        self.reads += count as usize;
        if self.reads > 200_000 { return Err("leituras demais".into()); }
        let a = lba.checked_mul(512).ok_or("lba")? as usize; let n = count as usize * 512;
        if a.checked_add(n).map_or(true, |e| e > self.base.len()) { return Err("fora".into()); }
        let start = out.len();
        out.extend_from_slice(&self.base[a..a + n]);
        for (&o, &b) in self.ov.iter() { if o >= a && o < a + n { out[start + o - a] = b; } }
        Ok(())
    }
    fn write(&mut self, _lba: u64, _d: &[u8]) -> Result<(), String> { Err("so leitura".into()) }
}

fn walk(fs: &mut dyn fatcore::Fs, b: &mut dyn fatcore::Block, path: &str, depth: usize, budget: &mut usize) {
    if depth > 4 || *budget == 0 { return; }
    *budget -= 1;
    let Ok(list) = fs.list(b, path) else { return };
    for e in list.iter().take(24) {
        let p = if path == "/" { format!("/{}", e.name) } else { format!("{}/{}", path, e.name) };
        let _ = fs.stat(b, &p);
        if e.dir { walk(fs, b, &p, depth + 1, budget); }
        else { let mut buf = vec![0u8; 3000]; let _ = fs.read(b, &p, 0, &mut buf); let _ = fs.read(b, &p, e.size.saturating_sub(10), &mut buf); let _ = fs.read(b, &p, u64::MAX - 5, &mut buf); }
    }
}

fn run_fs(base: &[u8], ov: &HashMap<usize, u8>) {
    let mut b = OverlayBlock { base, ov, reads: 0 };
    let parts = fatcore::part::partitions(&mut b);
    let mut cands: Vec<(u64, u64)> = parts.iter().map(|p| (p.start, p.len)).collect();
    cands.push((0, base.len() as u64 / 512));
    for (s, l) in cands.into_iter().take(4) {
        if let Some(mut fs) = fatcore::part::probe(&mut b, s, l) {
            let _ = fs.label(); let _ = fs.note();
            if std::env::var("NXV").is_ok() { eprintln!("  montou {} em {} ({}): {:?}", fs.kind(), s, fs.label(), fs.list(&mut b, "/").map(|l| l.into_iter().map(|e| e.name).collect::<Vec<_>>())); }
            let mut budget = 40;
            walk(&mut *fs, &mut b, "/", 0, &mut budget);
        }
    }
}

struct M<'a>(&'a [u8]);
impl mp3core::Source for M<'_> {
    fn len(&self) -> u64 { self.0.len() as u64 }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> { let o = (off.min(self.0.len() as u64)) as usize; let n = buf.len().min(self.0.len() - o); buf[..n].copy_from_slice(&self.0[o..o + n]); Ok(n) }
}

fn run_bytes(target: &str, d: &[u8]) {
    match target {
        "jpg" => { let _ = jpegcore::info(d); let _ = jpegcore::decode(d, 320, 240, 40_000_000); let _ = jpegcore::thumbnail(d, 64, 40_000_000); let _ = jpegcore::decode_scaled(d, 8, 40_000_000); }
        "png" => { let _ = netcore::image::dimensions(d); let _ = netcore::image::decode(d, 300, 200); let _ = netcore::image::decode_png_fit(d, 64, 64, 50_000_000); }
        "mp3" => { let mut s = M(d); if let Some((_m, mut a)) = mp3core::open_audio(&mut s) { let mut o = Vec::new(); let mut g = 0; while a.read(&mut s, &mut o, 2000) > 0 && g < 300 { g += 1; o.clear(); } } let _ = mp3core::diag::explain(&mut M(d)); }
        "html" => { let _ = netcore::html::parse(d); let _ = netcore::html::plain(d); let _ = netcore::parse_head(d);
                    if let Ok(s) = std::str::from_utf8(d) { if let Ok(u) = netcore::Url::parse(&s[..s.len().min(255)]) { let _ = netcore::resolve(&u, s); let _ = netcore::download_name(&u, Some(s), s); } let _ = netcore::html::parse_color(s); } }
        "aml" => { let _ = amlcore::diagnose(&[d], None); }
        _ => unreachable!(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let target = args[1].clone();
    let iters: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(20000);
    let seed_dir = format!("{}/seeds/{}", env!("CARGO_MANIFEST_DIR"), target);
    let mut seeds: Vec<(String, Vec<u8>)> = std::fs::read_dir(&seed_dir).unwrap().map(|e| { let p = e.unwrap().path(); (p.file_name().unwrap().to_string_lossy().into(), std::fs::read(&p).unwrap()) }).collect();
    seeds.sort();
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file().rsplit("userland/").next().unwrap_or(l.file()), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        *LASTPANIC.lock().unwrap() = format!("{loc}: {msg}");
    }));
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(500));
        let s = STAMP.load(Ordering::Relaxed);
        if s != 0 && Instant::now().duration_since(START.get().copied().unwrap()).as_secs() > s + 8 {
            if let Some((name, data)) = CUR.lock().unwrap().clone() { std::fs::write("/tmp/fuzz-hang.bin", &data).unwrap(); eprintln!("TRAVADA (>8 s) semente {name}: /tmp/fuzz-hang.bin"); }
            std::process::exit(3);
        }
    });
    START.set(Instant::now()).unwrap();
    let mut r = Rng(0x9E37_79B9_7F4A_7C15 ^ iters);
    let (mut crashes, mut seen) = (0usize, std::collections::HashSet::new());
    for i in 0..iters {
        let (name, seed) = &seeds[(i as usize) % seeds.len()];
        let mut ov = HashMap::new();
        let hot = if target == "fs" { 600 * 1024 } else { seed.len() };
        if i >= seeds.len() as u64 { mutate(&mut r, seed.len(), hot, &mut ov); }
        let data_for_report;
        let res = if target == "fs" {
            *CUR.lock().unwrap() = Some((name.clone(), ov.iter().flat_map(|(o, b)| { let mut v = (*o as u64).to_le_bytes().to_vec(); v.push(*b); v }).collect()));
            data_for_report = None;
            STAMP.store(Instant::now().duration_since(*START.get().unwrap()).as_secs().max(1), Ordering::Relaxed);
            catch_unwind(AssertUnwindSafe(|| run_fs(seed, &ov)))
        } else {
            let d = apply(seed, &ov, &mut r);
            *CUR.lock().unwrap() = Some((name.clone(), d.clone()));
            STAMP.store(Instant::now().duration_since(*START.get().unwrap()).as_secs().max(1), Ordering::Relaxed);
            let res = catch_unwind(AssertUnwindSafe(|| run_bytes(&target, &d)));
            data_for_report = Some(d);
            res
        };
        STAMP.store(0, Ordering::Relaxed);
        if let Err(e) = res {
            let _ = e;
            let msg = LASTPANIC.lock().unwrap().clone();
            let bt = msg.chars().take(200).collect::<String>();
            if seen.insert(bt.clone()) {
                crashes += 1;
                let f = format!("/tmp/fuzz-{}-{}.bin", target, crashes);
                match &data_for_report { Some(d) => std::fs::write(&f, d).unwrap(), None => std::fs::write(&f, CUR.lock().unwrap().as_ref().unwrap().1.clone()).unwrap() }
                println!("PANIC #{crashes} (iter {i}, semente {name}): {bt}  -> {f}");
            }
        }
    }
    println!("{target}: {iters} entradas, {crashes} panics distintos");
}
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

static LASTPANIC: Mutex<String> = Mutex::new(String::new());
