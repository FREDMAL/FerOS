use crate::*;
use alloc::{format, string::String, vec, vec::Vec};

pub struct MemBlock { pub d: Vec<u8>, pub bs: u32, pub writes: usize }
impl MemBlock { pub fn new(sectors: u64) -> Self { MemBlock { d: vec![0; sectors as usize * 512], bs: 512, writes: 0 } } }
impl Block for MemBlock {
    fn block_size(&self) -> u32 { self.bs }
    fn blocks(&self) -> u64 { self.d.len() as u64 / self.bs as u64 }
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
        let (a, n) = (lba as usize * self.bs as usize, count as usize * self.bs as usize);
        if a + n > self.d.len() { return Err("fora do disco".into()); }
        out.extend_from_slice(&self.d[a..a + n]); Ok(())
    }
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String> {
        let a = lba as usize * self.bs as usize;
        if a + data.len() > self.d.len() { return Err("fora do disco".into()); }
        self.d[a..a + data.len()].copy_from_slice(data); self.writes += 1; Ok(())
    }
}

/// Formata FAT16 (kind 16) ou FAT32 (kind 32) em `start..start+len` setores.
pub fn mkfs(b: &mut MemBlock, start: u64, len: u64, kind: u8, spc: u8, label: &str) {
    let rsv: u64 = if kind == 32 { 32 } else { 4 };
    let root_ent: u64 = if kind == 32 { 0 } else { 512 };
    let root_secs = root_ent * 32 / 512;
    let nib: u64 = match kind { 32 => 8, 16 => 4, _ => 3 };
    let mut spf = 1u64;
    loop {
        let data = len - rsv - 2 * spf - root_secs;
        let cl = data / spc as u64;
        if spf * 512 * 2 / nib >= cl + 2 { break; }
        spf += 1;
    }
    let mut s = vec![0u8; 512];
    s[0] = 0xEB; s[1] = 0x58; s[2] = 0x90; s[3..11].copy_from_slice(b"MSWIN4.1");
    s[11..13].copy_from_slice(&512u16.to_le_bytes()); s[13] = spc; s[14..16].copy_from_slice(&(rsv as u16).to_le_bytes()); s[16] = 2;
    s[17..19].copy_from_slice(&(root_ent as u16).to_le_bytes());
    if len < 65536 && kind == 16 { s[19..21].copy_from_slice(&(len as u16).to_le_bytes()); } else { s[32..36].copy_from_slice(&(len as u32).to_le_bytes()); }
    s[21] = 0xF8; s[24..26].copy_from_slice(&63u16.to_le_bytes()); s[26..28].copy_from_slice(&255u16.to_le_bytes());
    s[28..32].copy_from_slice(&(start as u32).to_le_bytes());
    let mut lb = [b' '; 11]; for (i, c) in label.bytes().take(11).enumerate() { lb[i] = c; }
    if kind == 32 {
        s[36..40].copy_from_slice(&(spf as u32).to_le_bytes()); s[44..48].copy_from_slice(&2u32.to_le_bytes());
        s[48..50].copy_from_slice(&1u16.to_le_bytes()); s[50..52].copy_from_slice(&6u16.to_le_bytes());
        s[66] = 0x29; s[71..82].copy_from_slice(&lb); s[82..90].copy_from_slice(b"FAT32   ");
    } else {
        s[22..24].copy_from_slice(&(spf as u16).to_le_bytes()); s[38] = 0x29; s[43..54].copy_from_slice(&lb); s[54..62].copy_from_slice(if kind == 12 { b"FAT12   " } else { b"FAT16   " });
    }
    s[510] = 0x55; s[511] = 0xAA;
    let w = |b: &mut MemBlock, lba: u64, d: &[u8]| { let a = (start + lba) as usize * 512; b.d[a..a + d.len()].copy_from_slice(d); };
    w(b, 0, &s);
    let first = if kind == 32 { let mut v = vec![0u8; 512]; v[0..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes()); v[4..8].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes()); v[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes()); v }
    else if kind == 12 { let mut v = vec![0u8; 512]; v[0] = 0xF8; v[1] = 0xFF; v[2] = 0xFF; v }
    else { let mut v = vec![0u8; 512]; v[0..2].copy_from_slice(&0xFFF8u16.to_le_bytes()); v[2..4].copy_from_slice(&0xFFFFu16.to_le_bytes()); v };
    for n in 0..2 { w(b, rsv + n * spf, &first); }
    if kind == 32 {
        let mut fi = vec![0u8; 512];
        fi[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes()); fi[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes()); fi[488..496].fill(0xFF); fi[510] = 0x55; fi[511] = 0xAA;
        w(b, 1, &fi);
    }
}

fn fs_of(b: &mut MemBlock) -> Box<dyn Fs> { let (v, _) = part::scan(b); v.into_iter().next().expect("volume").fs }

fn fat32() -> (MemBlock, Box<dyn Fs>) { let mut b = MemBlock::new(131072); mkfs(&mut b, 0, 131072, 32, 1, "TESTE"); let f = fs_of(&mut b); (b, f) }

/// Verificador de consistencia (estilo fsck): cadeias sem ciclos/cruzamentos, FATs iguais, tamanhos coerentes.
pub fn fsck(b: &mut MemBlock, start: u64) -> Result<(), String> {
    let mut m = Fat32View::new(b, start)?;
    m.check()
}
struct Fat32View<'a> { b: &'a mut MemBlock, start: u64, rsv: u64, spf: u64, spc: u64, data: u64, clusters: u64, root: u32 }
impl<'a> Fat32View<'a> {
    fn new(b: &'a mut MemBlock, start: u64) -> Result<Self, String> {
        let s = b.d[start as usize * 512..start as usize * 512 + 512].to_vec();
        let (rsv, spc, spf) = (le16(&s, 14) as u64, s[13] as u64, if le16(&s, 22) != 0 { le16(&s, 22) as u64 } else { le32(&s, 36) as u64 });
        if le16(&s, 17) != 0 { return Err("fsck: so FAT32".into()); }
        let total = le32(&s, 32) as u64;
        let data = rsv + 2 * spf;
        Ok(Fat32View { b, start, rsv, spf, spc, data, clusters: (total - data) / spc, root: le32(&s, 44) })
    }
    fn fat(&self, n: u64, c: u32) -> u32 { let o = ((self.start + self.rsv + n * self.spf) * 512) as usize + c as usize * 4; le32(&self.b.d, o) & 0x0FFF_FFFF }
    fn chain(&self, first: u32, seen: &mut Vec<bool>) -> Result<Vec<u32>, String> {
        let mut v = vec![]; let mut c = first;
        while c != 0 {
            if c < 2 || c as u64 >= self.clusters + 2 { return Err(format!("fsck: cluster fora da faixa {}", c)); }
            if seen[c as usize] { return Err(format!("fsck: cluster {} em duas cadeias ou ciclo", c)); }
            seen[c as usize] = true; v.push(c);
            let n = self.fat(0, c);
            if n >= 0x0FFF_FFF8 { break; }
            if n == 0 { return Err(format!("fsck: cadeia termina em cluster livre ({})", c)); }
            c = n;
        }
        Ok(v)
    }
    fn dir_data(&self, ch: &[u32]) -> Vec<u8> {
        let mut o = vec![];
        for &c in ch { let a = ((self.start + self.data + (c as u64 - 2) * self.spc) * 512) as usize; o.extend_from_slice(&self.b.d[a..a + self.spc as usize * 512]); }
        o
    }
    fn check(&mut self) -> Result<(), String> {
        for c in 2..self.clusters as u32 + 2 { if self.fat(0, c) != self.fat(1, c) { return Err(format!("fsck: FATs diferentes no cluster {}", c)); } }
        let mut seen = vec![false; self.clusters as usize + 2];
        let mut stack = vec![(self.root, String::from("/"))];
        let mut first = true;
        while let Some((dc, path)) = stack.pop() {
            let ch = self.chain(dc, &mut seen)?;
            let d = self.dir_data(&ch);
            let mut ended = false;
            let mut lfn_n = 0usize; let mut lfn_chk = 0u8;
            for (i, e) in d.chunks_exact(32).enumerate() {
                if ended { if e[0] != 0 { return Err(format!("fsck: entrada apos o fim em {}", path)); } continue; }
                if e[0] == 0 { ended = true; continue; }
                if e[0] == 0xE5 { lfn_n = 0; continue; }
                if e[11] == 0x0F { if e[0] & 0x40 != 0 { lfn_n = (e[0] & 0x3F) as usize; lfn_chk = e[13]; } else if lfn_n > 0 { lfn_n -= 1; if e[13] != lfn_chk { return Err("fsck: checksum LFN inconsistente".into()); } } continue; }
                if e[11] & 8 != 0 { continue; }
                let mut sh = [0u8; 11]; sh.copy_from_slice(&e[0..11]);
                if lfn_n > 0 { let mut s = 0u8; for &c in &sh { s = (s >> 1).wrapping_add((s & 1) << 7).wrapping_add(c); } if s != lfn_chk { return Err(format!("fsck: checksum LFN errado em {}", path)); } }
                lfn_n = 0;
                let fc = ((le16(e, 20) as u32) << 16) | le16(e, 26) as u32;
                let size = le32(e, 28) as u64;
                let name: String = e[0..8].iter().chain(e[8..11].iter()).map(|&c| c as char).collect();
                if e[11] & 0x10 != 0 {
                    if &e[0..2] == b". " || &e[0..2] == b".." { let _ = i; continue; }
                    stack.push((fc, format!("{}{}/", path, name.trim())));
                } else {
                    let ch = self.chain(fc, &mut seen)?;
                    let need = size.div_ceil(self.spc * 512) as usize;
                    if ch.len() != need { return Err(format!("fsck: {} {} clusters para {} bytes (esperado {})", path, ch.len(), size, need)); }
                }
            }
            let _ = &mut first;
        }
        // clusters marcados como usados na FAT que nenhuma entrada alcanca = vazamento
        for c in 2..self.clusters as u32 + 2 { if self.fat(0, c) != 0 && !seen[c as usize] { return Err(format!("fsck: cluster {} vazado", c)); } }
        Ok(())
    }
}

fn pat(n: usize, seed: u8) -> Vec<u8> { (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect() }
fn put(f: &mut dyn Fs, b: &mut MemBlock, p: &str, d: &[u8]) { f.create(b, p).unwrap(); let mut o = 0; while o < d.len() { let n = (d.len() - o).min(5000); o += f.write(b, p, o as u64, &d[o..o + n]).unwrap(); } }
fn get(f: &mut dyn Fs, b: &mut MemBlock, p: &str) -> Vec<u8> {
    let (_, sz) = f.stat(b, p).unwrap(); let mut v = vec![0u8; sz as usize]; let mut o = 0;
    while o < v.len() { let n = f.read(b, p, o as u64, &mut v[o..]).unwrap(); if n == 0 { break; } o += n; } v
}

#[test]
fn fat32_roundtrip_and_fsck() {
    let (mut b, mut f) = fat32();
    assert_eq!(f.kind(), "FAT32"); assert_eq!(f.label(), "TESTE");
    f.mkdir(&mut b, "/Musicas").unwrap();
    f.mkdir(&mut b, "/Musicas/Rock Classico").unwrap();
    let d1 = pat(100_000, 1); let d2 = pat(10, 2); let d3 = pat(4096, 3);
    put(&mut *f, &mut b, "/Musicas/Rock Classico/Uma musica muito longa - parte 1.mp3", &d1);
    put(&mut *f, &mut b, "/a.txt", &d2);
    put(&mut *f, &mut b, "/Musicas/x.bin", &d3);
    f.sync(&mut b).unwrap();
    assert_eq!(get(&mut *f, &mut b, "/Musicas/Rock Classico/Uma musica muito longa - parte 1.mp3"), d1);
    assert_eq!(get(&mut *f, &mut b, "/A.TXT"), d2);
    let mut names: Vec<String> = f.list(&mut b, "/Musicas").unwrap().into_iter().map(|e| e.name).collect(); names.sort();
    assert_eq!(names, ["Rock Classico", "x.bin"]);
    fsck(&mut b, 0).unwrap();
    // remonta do zero e le de novo
    let mut f2 = fs_of(&mut b);
    assert_eq!(get(&mut *f2, &mut b, "/Musicas/x.bin"), d3);
    f2.unlink(&mut b, "/Musicas/x.bin").unwrap();
    assert!(f2.stat(&mut b, "/Musicas/x.bin").is_err());
    assert_eq!(f2.rmdir(&mut b, "/Musicas"), Err(FsError::NotEmpty));
    f2.unlink(&mut b, "/Musicas/Rock Classico/Uma musica muito longa - parte 1.mp3").unwrap();
    f2.rmdir(&mut b, "/Musicas/Rock Classico").unwrap();
    f2.rmdir(&mut b, "/Musicas").unwrap();
    f2.sync(&mut b).unwrap();
    fsck(&mut b, 0).unwrap();
}

#[test]
fn overwrite_truncates_and_frees() {
    let (mut b, mut f) = fat32();
    put(&mut *f, &mut b, "/g.bin", &pat(50_000, 5));
    put(&mut *f, &mut b, "/g.bin", &pat(100, 6));
    f.sync(&mut b).unwrap();
    assert_eq!(get(&mut *f, &mut b, "/g.bin"), pat(100, 6));
    fsck(&mut b, 0).unwrap();
}

#[test]
fn many_files_grow_directory_and_names() {
    let (mut b, mut f) = fat32();
    for i in 0..300 { put(&mut *f, &mut b, &format!("/arquivo numero {} com nome longo.txt", i), &pat(i % 7 * 100, i as u8)); }
    f.sync(&mut b).unwrap();
    assert_eq!(f.list(&mut b, "/").unwrap().len(), 300);
    for i in [0, 17, 299] { assert_eq!(get(&mut *f, &mut b, &format!("/ARQUIVO NUMERO {} COM NOME LONGO.TXT", i)), pat(i % 7 * 100, i as u8)); }
    fsck(&mut b, 0).unwrap();
}

#[test]
fn short_names_unique_and_unicode() {
    let (mut b, mut f) = fat32();
    for n in ["fotografia1.jpg", "fotografia2.jpg", "fotografia3.jpg", "Música ção.mp3", "A.B.C.txt", "README", "readme2.TXT", "MiXed.Txt"] { put(&mut *f, &mut b, &format!("/{}", n), b"x"); }
    f.sync(&mut b).unwrap();
    let mut f2 = fs_of(&mut b);
    let mut names: Vec<String> = f2.list(&mut b, "/").unwrap().into_iter().map(|e| e.name).collect(); names.sort();
    assert_eq!(names, ["A.B.C.txt", "MiXed.Txt", "Música ção.mp3", "README", "fotografia1.jpg", "fotografia2.jpg", "fotografia3.jpg", "readme2.TXT"]);
    assert_eq!(put_exists(&mut *f2, &mut b), Err(FsError::Exists).map(|_: ()| ()).err().map(|e: FsError| Err::<(), _>(e)).unwrap());
    fsck(&mut b, 0).unwrap();
}
fn put_exists(f: &mut dyn Fs, b: &mut MemBlock) -> Result<(), FsError> { f.mkdir(b, "/FOTOGRAFIA1.JPG") }

#[test]
fn no_space_is_atomic() {
    let mut b = MemBlock::new(2000 + 70000); mkfs(&mut b, 0, 72000, 32, 1, "PEQ");
    // FAT32 precisa de >= 65525 clusters: 72000 setores x 1 setor/cluster serve
    let mut f = fs_of(&mut b);
    let big = pat(40_000_000, 9);
    f.create(&mut b, "/big").unwrap();
    let r = f.write(&mut b, "/big", 0, &big);
    assert_eq!(r, Err(FsError::NoSpace));
    f.unlink(&mut b, "/big").unwrap();
    f.sync(&mut b).unwrap();
    fsck(&mut b, 0).unwrap();
}

#[test]
fn fat16_works() {
    let mut b = MemBlock::new(40000); mkfs(&mut b, 0, 40000, 16, 4, "SEIS");
    let mut f = fs_of(&mut b);
    assert_eq!(f.kind(), "FAT16");
    f.mkdir(&mut b, "/docs").unwrap();
    put(&mut *f, &mut b, "/docs/Relatório final.txt", &pat(30_000, 1));
    f.sync(&mut b).unwrap();
    let mut f2 = fs_of(&mut b);
    assert_eq!(get(&mut *f2, &mut b, "/docs/Relatório final.txt"), pat(30_000, 1));
}

#[test]
fn sparse_write_zero_fills() {
    let (mut b, mut f) = fat32();
    f.create(&mut b, "/s").unwrap();
    f.write(&mut b, "/s", 3000, b"fim").unwrap();
    f.sync(&mut b).unwrap();
    let v = get(&mut *f, &mut b, "/s");
    assert_eq!(v.len(), 3003); assert!(v[..3000].iter().all(|&x| x == 0)); assert_eq!(&v[3000..], b"fim");
    fsck(&mut b, 0).unwrap();
}

#[test]
fn bad_names_and_paths() {
    let (mut b, mut f) = fat32();
    for n in ["/a:b", "/a*b", "/a?b", "/a\"b", "/a<b"] { assert_eq!(f.create(&mut b, n), Err(FsError::BadName), "{}", n); }
    assert_eq!(f.create(&mut b, "/nao/existe.txt"), Err(FsError::NotFound));
    assert_eq!(f.stat(&mut b, "/nada").map(|_| ()), Err(FsError::NotFound));
    f.create(&mut b, "/f").unwrap();
    assert_eq!(f.list(&mut b, "/f").map(|_| ()), Err(FsError::NotDir));
    assert_eq!(f.mkdir(&mut b, "/f"), Err(FsError::Exists));
}

#[test]
fn dirty_flag_cleared_on_sync() {
    let (mut b, mut f) = fat32();
    put(&mut *f, &mut b, "/x", b"1");
    let spf_off = |b: &MemBlock| { let rsv = 32usize; le32(&b.d, rsv * 512 + 4) };
    assert_eq!(spf_off(&b) & 0x0800_0000, 0, "volume deve estar marcado como sujo durante escrita");
    f.sync(&mut b).unwrap();
    assert_ne!(spf_off(&b) & 0x0800_0000, 0);
}

// ───────── particoes ─────────
fn put_mbr(b: &mut MemBlock, idx: usize, ty: u8, start: u32, len: u32) {
    let o = 446 + idx * 16; b.d[o + 4] = ty; b.d[o + 8..o + 12].copy_from_slice(&start.to_le_bytes()); b.d[o + 12..o + 16].copy_from_slice(&len.to_le_bytes());
    b.d[510] = 0x55; b.d[511] = 0xAA;
}
#[test]
fn mbr_partition_mounts() {
    let mut b = MemBlock::new(140000);
    put_mbr(&mut b, 0, 0x0C, 2048, 131072);
    mkfs(&mut b, 2048, 131072, 32, 1, "PART1");
    let (v, log) = part::scan(&mut b);
    assert_eq!(v.len(), 1, "{:?}", log); assert_eq!(v[0].start, 2048);
}
fn crc32(d: &[u8]) -> u32 { let mut c = !0u32; for &x in d { c ^= x as u32; for _ in 0..8 { c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }; } } !c }
#[test]
fn gpt_partition_mounts_like_the_real_pendrives() {
    let mut b = MemBlock::new(140000);
    put_mbr(&mut b, 0, 0xEE, 1, 139999);
    let mut e = vec![0u8; 128 * 128];
    e[0..16].copy_from_slice(&[0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7]);
    e[32..40].copy_from_slice(&2048u64.to_le_bytes()); e[40..48].copy_from_slice(&(2048u64 + 131071).to_le_bytes());
    let mut h = vec![0u8; 92];
    h[0..8].copy_from_slice(b"EFI PART"); h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes()); h[12..16].copy_from_slice(&92u32.to_le_bytes());
    h[24..32].copy_from_slice(&1u64.to_le_bytes()); h[72..80].copy_from_slice(&2u64.to_le_bytes());
    h[80..84].copy_from_slice(&128u32.to_le_bytes()); h[84..88].copy_from_slice(&128u32.to_le_bytes()); h[88..92].copy_from_slice(&crc32(&e).to_le_bytes());
    let c = crc32(&h); h[16..20].copy_from_slice(&c.to_le_bytes());
    b.d[512..512 + 92].copy_from_slice(&h); b.d[1024..1024 + e.len()].copy_from_slice(&e);
    mkfs(&mut b, 2048, 131072, 32, 1, "GPTVOL");
    let (v, log) = part::scan(&mut b);
    assert_eq!(v.len(), 1, "{:?}", log); assert_eq!(v[0].fs.label(), "GPTVOL");
}
#[test]
fn superfloppy_and_garbage() {
    let mut b = MemBlock::new(131072); mkfs(&mut b, 0, 131072, 32, 1, "SF");
    assert_eq!(part::scan(&mut b).0.len(), 1);
    let mut z = MemBlock::new(1000); assert_eq!(part::scan(&mut z).0.len(), 0);
    let mut r = MemBlock::new(2000); for (i, x) in r.d.iter_mut().enumerate() { *x = (i * 7 + 3) as u8; } assert_eq!(part::scan(&mut r).0.len(), 0);
}

// ───────── exFAT (imagem montada a mao) ─────────
#[test]
fn exfat_reads_files_and_dirs() {
    let mut b = MemBlock::new(4096);
    let mut s = vec![0u8; 512];
    s[0] = 0xEB; s[1] = 0x76; s[2] = 0x90; s[3..11].copy_from_slice(b"EXFAT   ");
    s[72..80].copy_from_slice(&4096u64.to_le_bytes()); s[80..84].copy_from_slice(&24u32.to_le_bytes()); s[84..88].copy_from_slice(&8u32.to_le_bytes());
    s[88..92].copy_from_slice(&64u32.to_le_bytes()); s[92..96].copy_from_slice(&1000u32.to_le_bytes()); s[96..100].copy_from_slice(&4u32.to_le_bytes());
    s[108] = 9; s[109] = 0; s[510] = 0x55; s[511] = 0xAA; // 1 setor por cluster
    b.d[0..512].copy_from_slice(&s);
    let lba = |c: u32| 64 + (c as usize - 2);
    let fat_set = |b: &mut MemBlock, c: u32, v: u32| { let o = 24 * 512 + c as usize * 4; b.d[o..o + 4].copy_from_slice(&v.to_le_bytes()); };
    // raiz no cluster 4 (1 setor): rotulo + arquivo "Olá.txt" (contiguo, cluster 5, 700 bytes em 2 clusters 5-6) + pasta "sub" (cluster 7)
    fat_set(&mut b, 4, 0xFFFF_FFFF);
    let name_entries = |name: &str| -> Vec<[u8; 32]> {
        let u = utf16_units(name); let mut out = vec![];
        for ch in u.chunks(15) { let mut e = [0u8; 32]; e[0] = 0xC1; for (i, w) in ch.iter().enumerate() { e[2 + i * 2..4 + i * 2].copy_from_slice(&w.to_le_bytes()); } out.push(e); } out
    };
    let mk = |name: &str, attr: u16, first: u32, size: u64, flags: u8| -> Vec<[u8; 32]> {
        let ne = name_entries(name);
        let mut p = [0u8; 32]; p[0] = 0x85; p[1] = 1 + ne.len() as u8; p[4..6].copy_from_slice(&attr.to_le_bytes());
        let mut st = [0u8; 32]; st[0] = 0xC0; st[1] = flags; st[3] = utf16_units(name).len() as u8; st[8..16].copy_from_slice(&size.to_le_bytes()); st[20..24].copy_from_slice(&first.to_le_bytes()); st[24..32].copy_from_slice(&size.to_le_bytes());
        let mut v = vec![p, st]; v.extend(ne); v
    };
    let mut root: Vec<[u8; 32]> = vec![];
    let mut vl = [0u8; 32]; vl[0] = 0x83; vl[1] = 4; for (i, w) in "XDRV".encode_utf16().enumerate() { vl[2 + i * 2..4 + i * 2].copy_from_slice(&w.to_le_bytes()); }
    root.push(vl);
    root.extend(mk("Olá.txt", 0x20, 5, 700, 3));
    root.extend(mk("sub", 0x10, 7, 512, 3));
    let rb = lba(4) * 512; for (i, e) in root.iter().enumerate() { b.d[rb + i * 32..rb + i * 32 + 32].copy_from_slice(e); }
    let data = pat(700, 4); b.d[lba(5) * 512..lba(5) * 512 + 700].copy_from_slice(&data);
    fat_set(&mut b, 7, 0xFFFF_FFFF);
    let inner = mk("dentro.bin", 0x20, 8, 5, 3); let sb = lba(7) * 512; for (i, e) in inner.iter().enumerate() { b.d[sb + i * 32..sb + i * 32 + 32].copy_from_slice(e); }
    b.d[lba(8) * 512..lba(8) * 512 + 5].copy_from_slice(b"12345");
    let (v, log) = part::scan(&mut b);
    assert_eq!(v.len(), 1, "{:?}", log);
    let mut f = v.into_iter().next().unwrap().fs;
    assert_eq!(f.kind(), "exFAT"); assert_eq!(f.label(), "XDRV"); assert!(!f.writable());
    let mut names: Vec<String> = f.list(&mut b, "/").unwrap().into_iter().map(|e| e.name).collect(); names.sort();
    assert_eq!(names, ["Olá.txt", "sub"]);
    assert_eq!(get(&mut *f, &mut b, "/olá.TXT"), data);
    assert_eq!(get(&mut *f, &mut b, "/sub/dentro.bin"), b"12345");
    assert_eq!(f.create(&mut b, "/n"), Err(FsError::ReadOnly));
}

// ───────── oraculo externo (pyfatfs), ativado por variavel de ambiente ─────────
#[cfg(feature = "std-oracle")]
#[test]
fn oracle_write_image() {
    let Ok(path) = std::env::var("FATCORE_OUT") else { return };
    let (mut b, mut f) = fat32();
    f.mkdir(&mut b, "/Musicas").unwrap();
    f.mkdir(&mut b, "/Musicas/Rock Classico").unwrap();
    put(&mut *f, &mut b, "/Musicas/Rock Classico/Uma musica muito longa - parte 1.mp3", &pat(100_000, 1));
    put(&mut *f, &mut b, "/a.txt", &pat(10, 2));
    put(&mut *f, &mut b, "/Música ção.txt", &pat(5000, 3));
    for i in 0..40 { put(&mut *f, &mut b, &format!("/f{}.dat", i), &pat(i * 997, i as u8)); }
    f.unlink(&mut b, "/f3.dat").unwrap();
    f.sync(&mut b).unwrap();
    std::fs::write(path, &b.d).unwrap();
}
#[cfg(feature = "std-oracle")]
#[test]
fn oracle_read_image() {
    let Ok(path) = std::env::var("FATCORE_IN") else { return };
    let d = std::fs::read(path).unwrap();
    let mut b = MemBlock { bs: 512, writes: 0, d };
    let (v, log) = part::scan(&mut b);
    assert_eq!(v.len(), 1, "{:?}", log);
    let mut f = v.into_iter().next().unwrap().fs;
    let mut names: Vec<String> = f.list(&mut b, "/").unwrap().into_iter().map(|e| e.name).collect(); names.sort();
    std::println!("RAIZ {:?}", names);
    assert_eq!(get(&mut *f, &mut b, "/Pasta Longa/Arquivo com nome grande.bin"), pat(70_000, 7));
    assert_eq!(get(&mut *f, &mut b, "/pequeno.txt"), b"ola");
    assert_eq!(get(&mut *f, &mut b, "/Acentuação.txt"), pat(333, 9));
}
#[cfg(feature = "std-oracle")]
#[test]
fn oracle_blank_images() {
    let Ok(dir) = std::env::var("FATCORE_BLANK") else { return };
    let mut b = MemBlock::new(131072); mkfs(&mut b, 0, 131072, 32, 1, "PYVOL"); std::fs::write(format!("{}/b32.img", dir), &b.d).unwrap();
    let mut b = MemBlock::new(40000); mkfs(&mut b, 0, 40000, 16, 4, "PYVOL"); std::fs::write(format!("{}/b16.img", dir), &b.d).unwrap();
    let mut b = MemBlock::new(2880); mkfs(&mut b, 0, 2880, 12, 1, "PYVOL"); std::fs::write(format!("{}/b12.img", dir), &b.d).unwrap();
    // FAT12 gravado por nos, para a pyfatfs ler
    let mut b = MemBlock::new(2880); mkfs(&mut b, 0, 2880, 12, 1, "OURS");
    let mut f = fs_of(&mut b); f.mkdir(&mut b, "/EFI").unwrap();
    for (i, n) in [1usize, 511, 513, 3000, 100_000, 700_000].iter().enumerate() { put(&mut *f, &mut b, &format!("/EFI/arquivo longo {}.bin", i), &pat(*n, i as u8)); }
    f.sync(&mut b).unwrap(); std::fs::write(format!("{}/o12.img", dir), &b.d).unwrap();
}

#[test]
fn gpt_falls_back_to_backup_header_and_explains_failures() {
    let mut b = MemBlock::new(140000);
    put_mbr(&mut b, 0, 0xEE, 1, 139999);
    let mut e = vec![0u8; 128 * 128];
    e[0..16].copy_from_slice(&[0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7]);
    e[32..40].copy_from_slice(&2048u64.to_le_bytes()); e[40..48].copy_from_slice(&(2048u64 + 131071).to_le_bytes());
    let mut h = vec![0u8; 92];
    h[0..8].copy_from_slice(b"EFI PART"); h[72..80].copy_from_slice(&2u64.to_le_bytes()); h[80..84].copy_from_slice(&128u32.to_le_bytes()); h[84..88].copy_from_slice(&128u32.to_le_bytes());
    // so o cabecalho de reserva (ultimo setor) existe; o primario esta em branco
    let last = 139999usize * 512; b.d[last..last + 92].copy_from_slice(&h); b.d[1024..1024 + e.len()].copy_from_slice(&e);
    mkfs(&mut b, 2048, 131072, 32, 1, "BKP");
    let (v, log) = part::scan(&mut b);
    assert_eq!(v.len(), 1, "{:?}", log);
    assert!(log.iter().any(|l| l.contains("primario") && l.contains("sem assinatura")), "{:?}", log);
    // sem nenhum cabecalho: diz por que
    let mut c = MemBlock::new(2000); put_mbr(&mut c, 0, 0xEE, 1, 1999);
    let (v, log) = part::scan(&mut c);
    assert!(v.is_empty() && log.iter().any(|l| l.contains("GPT de reserva")), "{:?}", log);
}

#[test]
fn fat12_roundtrip_and_cluster_boundaries() {
    let mut b = MemBlock::new(2880); // disquete de 1,44 MB
    mkfs(&mut b, 0, 2880, 12, 1, "FLOPPY");
    let mut f = fs_of(&mut b);
    assert_eq!(f.kind(), "FAT12"); assert_eq!(f.label(), "FLOPPY");
    f.mkdir(&mut b, "/EFI").unwrap();
    // arquivos de varios tamanhos: entradas pares e impares da FAT de 12 bits, inclusive as que cruzam setores
    for (i, n) in [1usize, 511, 512, 513, 3000, 100_000, 700_000].iter().enumerate() { put(&mut *f, &mut b, &format!("/EFI/arq{}.bin", i), &pat(*n, i as u8)); }
    f.sync(&mut b).unwrap();
    let mut f2 = fs_of(&mut b);
    for (i, n) in [1usize, 511, 512, 513, 3000, 100_000, 700_000].iter().enumerate() { assert_eq!(get(&mut *f2, &mut b, &format!("/EFI/arq{}.bin", i)), pat(*n, i as u8), "arquivo {}", i); }
    f2.unlink(&mut b, "/EFI/arq6.bin").unwrap(); f2.unlink(&mut b, "/EFI/arq2.bin").unwrap();
    put(&mut *f2, &mut b, "/novo.bin", &pat(300_000, 9));
    assert_eq!(get(&mut *f2, &mut b, "/novo.bin"), pat(300_000, 9));
    assert_eq!(f2.create(&mut b, "/enorme").and_then(|_| f2.write(&mut b, "/enorme", 0, &pat(2_000_000, 1))), Err(FsError::NoSpace));
}
#[cfg(feature = "std-oracle")]
#[test]
fn oracle_iso_images() {
    let Ok(dir) = std::env::var("FATCORE_ISO") else { return };
    for (n, label, rr) in [("joliet", "LIVEJOL", "faixa um com nome longo.mp3"), ("rr", "LIVERR", "faixa um com nome longo.mp3"), ("plain", "PLAIN", "FAIXA1.MP3")] {
        let d = std::fs::read(format!("{}/t_{}.iso", dir, n)).unwrap();
        let mut b = MemBlock { bs: 512, writes: 0, d };
        let (v, log) = part::scan(&mut b);
        assert_eq!(v.len(), 1, "{} {:?}", n, log);
        let mut f = v.into_iter().next().unwrap().fs;
        assert_eq!(f.kind(), "ISO9660"); assert_eq!(f.label(), label, "{}", n);
        let mut names: Vec<String> = f.list(&mut b, "/").unwrap().into_iter().map(|e| e.name).collect(); names.sort();
        std::println!("{} raiz {:?}", n, names);
        let p = if n == "plain" { String::from("/MUSICAS/FAIXA1.MP3") } else { format!("/Musicas/{}", rr) };
        assert_eq!(get(&mut *f, &mut b, &p), pat(70000, 5), "{}", n);
        let l = if n == "plain" { "/LEIA.TXT" } else { "/LEIA-ME.txt" };
        assert_eq!(get(&mut *f, &mut b, l), b"ola mundo", "{}", n);
        assert_eq!(f.write(&mut b, l, 0, b"x"), Err(FsError::ReadOnly));
    }
}

#[test]
fn hybrid_installer_stick_mounts_iso_and_efi_partition() {
    let mut b = MemBlock::new(20000);
    // ISO9660 no inicio do disco: descritor primario no setor logico 16 (setor 64 de 512 bytes), raiz vazia no bloco 20
    let o = 64 * 512;
    b.d[o] = 1; b.d[o + 1..o + 6].copy_from_slice(b"CD001"); b.d[o + 6] = 1;
    for (i, c) in b"LIVE_CD".iter().enumerate() { b.d[o + 40 + i] = *c; }
    b.d[o + 80..o + 84].copy_from_slice(&2000u32.to_le_bytes());
    let r = o + 156; b.d[r] = 34; b.d[r + 2..r + 6].copy_from_slice(&20u32.to_le_bytes()); b.d[r + 10..r + 14].copy_from_slice(&2048u32.to_le_bytes()); b.d[r + 25] = 2; b.d[r + 32] = 1;
    let d = 20 * 2048; b.d[d] = 34; b.d[d + 25] = 2; b.d[d + 32] = 1; b.d[d + 34] = 34; b.d[d + 34 + 25] = 2; b.d[d + 34 + 32] = 1; b.d[d + 34 + 33] = 1;
    // particao EFI FAT12 logo depois (MBR no setor 0)
    put_mbr(&mut b, 0, 0x01, 8192, 2880);
    mkfs(&mut b, 8192, 2880, 12, 1, "EFI");
    let (v, log) = part::scan(&mut b);
    let kinds: Vec<&str> = v.iter().map(|x| x.fs.kind()).collect();
    assert_eq!(kinds, ["ISO9660", "FAT12"], "{:?}", log);
    assert_eq!(v[0].fs.label(), "LIVE_CD");
}

// ───────── NTFS ─────────
#[test]
fn lznt1_decodes_literals_and_back_references() {
    // "abc" + copia(deslocamento 3, tamanho 6) = "abcabcabc"
    let src = [0x05u8, 0xB0, 0x08, b'a', b'b', b'c', 0x03, 0x20];
    assert_eq!(ntfs::lznt1(&src, 4096), b"abcabcabc");
    // bloco nao comprimido (bit 15 limpo): copia direta
    let raw = [0x02u8, 0x30, b'x', b'y', b'z'];
    assert_eq!(ntfs::lznt1(&raw, 4096), b"xyz");
    // referencia para antes do inicio do bloco: para sem estourar
    let bad = [0x03u8, 0xB0, 0x01, 0xFF, 0xFF];
    let _ = ntfs::lznt1(&bad, 4096);
}

#[test]
fn ntfs_refuses_non_ntfs_and_garbage_without_panicking() {
    let mut b = MemBlock::new(4096);
    assert!(ntfs::Ntfs::mount(&mut b, 0, 4096).is_err());
    b.d[3..11].copy_from_slice(b"NTFS    ");
    b.d[510] = 0x55; b.d[511] = 0xAA;
    for (o, v) in [(11usize, 0x00u8), (13, 0), (13, 8), (64, 0), (64, 0xF6), (48, 0xFF), (40, 0xFF)] {
        let mut c = MemBlock { bs: 512, writes: 0, d: b.d.clone() };
        c.d[o] = v;
        let _ = ntfs::Ntfs::mount(&mut c, 0, 4096);
    }
    assert!(ntfs::Ntfs::mount(&mut b, 0, 4096).is_err());
    assert!(part::identify(&mut b, 0).contains("NTFS recusou"));
}

#[cfg(feature = "std-oracle")]
fn read_chunked(f: &mut dyn Fs, b: &mut MemBlock, p: &str, chunk: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = vec![0u8; chunk];
    loop { let n = f.read(b, p, out.len() as u64, &mut buf).unwrap(); if n == 0 { break; } out.extend_from_slice(&buf[..n]); }
    out
}
/// Imagem NTFS de verdade (mkntfs + ntfs-3g, veja tools/make_ntfs_fixture.py): tudo que o manifesto lista tem que bater.
#[cfg(feature = "std-oracle")]
#[test]
fn oracle_ntfs_image_matches_manifest() {
    let Ok(dir) = std::env::var("FATCORE_NTFS") else { return };
    let d = std::fs::read(format!("{}/a.img", dir)).unwrap();
    let man = std::fs::read_to_string(format!("{}/manifest.tsv", dir)).unwrap();
    let mut b = MemBlock { bs: 512, writes: 0, d };
    let total = b.blocks();
    let mut n = Ntfs::mount(&mut b, 0, total).unwrap();
    assert_eq!(Fs::label(&n), "Fotos NTFS");
    assert_eq!(Fs::kind(&n), "NTFS");
    assert!(!Fs::writable(&n));
    let mut seen_dirs = 0; let mut seen_files = 0;
    for line in man.lines() {
        let c: Vec<&str> = line.split('\t').collect();
        let (path, kind, size, crc) = (format!("/{}", c[0]), c[1], c[2].parse::<u64>().unwrap(), c[3].parse::<u32>().unwrap());
        let hidden = path == "/oculto.txt";
        if hidden { continue; }
        if kind == "d" {
            assert_eq!(Fs::stat(&mut n, &mut b, &path).unwrap(), (true, 0), "{path}");
            seen_dirs += 1;
        } else {
            assert_eq!(Fs::stat(&mut n, &mut b, &path).unwrap(), (false, size), "{path}");
            let whole = read_chunked(&mut n, &mut b, &path, 65536);
            assert_eq!(whole.len() as u64, size, "{path}");
            assert_eq!(crc32(&whole), crc, "{path}");
            if size > 0 { assert_eq!(crc32(&read_chunked(&mut n, &mut b, &path, 4097)), crc, "{path} em pedacos de 4097"); }
            seen_files += 1;
        }
    }
    std::println!("NTFS: {} pastas, {} arquivos conferidos", seen_dirs, seen_files);
    assert!(seen_files > 1500 && seen_dirs >= 8);
    // pasta com 1500 arquivos (indice em varios blocos), nome sem diferenciar maiusculas
    let es = Fs::list(&mut n, &mut b, "/muitos").unwrap();
    assert_eq!(es.len(), 1500);
    assert!(Fs::stat(&mut n, &mut b, "/MUITOS/ARQUIVO_COM_NOME_BEM_COMPRIDO_PARA_ENCHER_INDICE_01499.TXT").is_ok());
    assert_eq!(Fs::stat(&mut n, &mut b, "/muitos/nao_existe.txt"), Err(FsError::NotFound));
    // fotos com maiuscula/minuscula e acentos
    assert!(Fs::stat(&mut n, &mut b, "/MÚSICA/AÇÃO É 日本語.TXT").is_ok());
    // a raiz nao mostra arquivos de sistema nem ocultos
    let root: Vec<String> = Fs::list(&mut n, &mut b, "/").unwrap().into_iter().map(|e| e.name).collect();
    assert!(root.iter().all(|x| !x.starts_with('$') && x != "oculto.txt"), "{:?}", root);
    assert!(root.contains(&String::from("Fotos")) && root.contains(&String::from("grande.bin")));
    // erros
    assert_eq!(Fs::list(&mut n, &mut b, "/pequeno.txt"), Err(FsError::NotDir));
    let mut buf = [0u8; 4];
    assert_eq!(Fs::read(&mut n, &mut b, "/Fotos", 0, &mut buf), Err(FsError::IsDir));
    assert_eq!(Fs::create(&mut n, &mut b, "/x"), Err(FsError::ReadOnly));
    // o esparso devolve zeros no meio
    let mut z = [9u8; 16];
    assert_eq!(Fs::read(&mut n, &mut b, "/esparso.bin", 2_000_000, &mut z).unwrap(), 16);
    assert_eq!(z, [0u8; 16]);
    // leitura alem do fim
    assert_eq!(Fs::read(&mut n, &mut b, "/pequeno.txt", 100, &mut z).unwrap(), 0);
    // e o scan completo (sem tabela de particoes) monta o volume
    let (v, log) = part::scan(&mut b);
    assert_eq!(v.len(), 1, "{:?}", log);
    assert_eq!(v[0].fs.kind(), "NTFS");
}
/// Disco cheio e esburacado: o arquivo tem milhares de extensoes espalhadas em registros de extensao ($ATTRIBUTE_LIST).
#[cfg(feature = "std-oracle")]
#[test]
fn oracle_ntfs_attribute_list_fragmented_file() {
    let Ok(dir) = std::env::var("FATCORE_NTFS") else { return };
    let d = std::fs::read(format!("{}/b.img", dir)).unwrap();
    let man = std::fs::read_to_string(format!("{}/manifest_b.tsv", dir)).unwrap();
    let mut b = MemBlock { bs: 512, writes: 0, d };
    let total = b.blocks();
    let mut n = Ntfs::mount(&mut b, 0, total).unwrap();
    assert_eq!(Fs::label(&n), "FRAG");
    let mut checked = 0;
    for line in man.lines() {
        let c: Vec<&str> = line.split('\t').collect();
        let (path, size, crc) = (format!("/{}", c[0]), c[2].parse::<u64>().unwrap(), c[3].parse::<u32>().unwrap());
        let whole = read_chunked(&mut n, &mut b, &path, 65536);
        assert_eq!(whole.len() as u64, size, "{path}");
        assert_eq!(crc32(&whole), crc, "{path}");
        checked += 1;
    }
    assert!(checked > 100, "{checked}");
    assert!(man.contains("fragmentado.bin"));
}


// ───── o player de música lê MP3 do pendrive por aqui: mesmos bytes, mesma decodificação que na RAM ─────
struct FsSrc<'a> { f: &'a mut dyn Fs, b: &'a mut MemBlock, p: String, len: u64 }
impl mp3core::Source for FsSrc<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> { self.f.read(self.b, &self.p, off, buf).map_err(|_| ()) }
}

#[test]
fn mp3_and_wav_files_on_a_fat32_stick_open_and_decode_exactly_like_in_memory() {
    use mp3core::Source;
    let (mut b, mut f) = fat32();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../runtime/media/mp3core/tests/data");
    f.mkdir(&mut b, "/Músicas").unwrap();
    f.mkdir(&mut b, "/Músicas/Rock e Roll").unwrap();
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().into_string().unwrap();
        if !name.ends_with(".mp3") { continue; }
        let data = std::fs::read(e.path()).unwrap();
        let p = format!("/Músicas/Rock e Roll/{}", name.replace("t_", "Faixa longa "));
        put(&mut *f, &mut b, &p, &data);
        let (dir_, size) = f.stat(&mut b, &p).unwrap();
        assert!(!dir_ && size == data.len() as u64);
        // pela FAT
        let mut src = FsSrc { f: &mut *f, b: &mut b, p: p.clone(), len: size };
        let (m1, mut s1) = mp3core::open_audio(&mut src).unwrap_or_else(|| panic!("{p} não abriu pela FAT"));
        let mut pcm1 = Vec::new();
        while s1.read(&mut src, &mut pcm1, 2048) > 0 {}
        let pk1 = s1.peaks(&mut src, 40);
        // na RAM
        let mut mem = mp3core::Mem(&data);
        let (m2, mut s2) = mp3core::open_audio(&mut mem).unwrap();
        let mut pcm2 = Vec::new();
        while s2.read(&mut mem, &mut pcm2, 2048) > 0 {}
        assert_eq!(format!("{:?}", m1), format!("{:?}", m2), "{name}: tags");
        assert!(pcm1 == pcm2 && !pcm1.is_empty(), "{name}: áudio diferente ({} x {})", pcm1.len(), pcm2.len());
        assert_eq!(pk1, s2.peaks(&mut mem, 40), "{name}: picos");
        // busca no meio: também igual
        s1.seek(0.5); s2.seek(0.5);
        let (mut a, mut c) = (Vec::new(), Vec::new());
        s1.read(&mut src, &mut a, 4096); s2.read(&mut mem, &mut c, 4096);
        assert!(a == c, "{name}: depois da busca");
        let _ = src.len();
        n += 1;
    }
    assert!(n >= 7, "arquivos de teste: {n}");
}
