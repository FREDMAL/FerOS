//! Descoberta de volumes: pendrive "sem tabela" (setor 0 ja e um sistema de arquivos), MBR e GPT.
use crate::{exfat, fat, ntfs, le32, le64, Block, Fs, Volume};
use alloc::{boxed::Box, string::String, vec::Vec};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub start: u64,
    pub len: u64,
    /// Tipo do MBR (0xEE = GPT protetivo) ou 0 para GPT.
    pub mbr_type: u8,
    pub gpt_type: Option<[u8; 16]>,
}

pub fn read_sector(b: &mut dyn Block, lba: u64) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    if lba >= b.blocks() { return None; }
    b.read(lba, 1, &mut v).ok()?;
    if v.len() == b.block_size() as usize { Some(v) } else { None }
}

/// MBR/GPT. Devolve as particoes com conteudo (nao as de tipo "vazio").
pub fn partitions(b: &mut dyn Block) -> Vec<Part> { let mut l = Vec::new(); partitions_diag(b, &mut l) }

/// Igual a `partitions`, mas explica no `log` o que viu (e por que descartou o que descartou).
pub fn partitions_diag(b: &mut dyn Block, log: &mut Vec<String>) -> Vec<Part> {
    use alloc::format;
    let mut out = Vec::new();
    let Some(s0) = read_sector(b, 0) else { log.push("setor 0 ilegivel".into()); return out };
    if s0.len() < 512 || s0[510] != 0x55 || s0[511] != 0xAA { log.push("setor 0 sem assinatura 55AA".into()); return out; }
    let mut gpt = false;
    for i in 0..4 {
        let o = 446 + 16 * i;
        let ty = s0[o + 4];
        if ty == 0 { continue; }
        if ty == 0xEE { gpt = true; continue; }
        // extendidas (05/0F/85) nao sao percorridas neste estagio
        if matches!(ty, 0x05 | 0x0F | 0x85) { log.push(format!("MBR {}: particao estendida (tipo {:02x}) ignorada", i + 1, ty)); continue; }
        let (start, len) = (le32(&s0, o + 8) as u64, le32(&s0, o + 12) as u64);
        if len > 0 { out.push(Part { start, len, mbr_type: ty, gpt_type: None }); }
    }
    if gpt { out.extend(gpt_partitions(b, log)); }
    out
}

fn gpt_partitions(b: &mut dyn Block, log: &mut Vec<String>) -> Vec<Part> {
    use alloc::format;
    let mut out = Vec::new();
    let total_blocks = b.blocks();
    // cabecalho primario (LBA 1); se estiver ruim, o de reserva (ultimo setor)
    let mut hdr = None;
    for (name, lba) in [("primario", 1u64), ("de reserva", total_blocks.saturating_sub(1))] {
        match read_sector(b, lba) {
            Some(h) if h.len() >= 92 && &h[0..8] == b"EFI PART" => { hdr = Some((name, h)); break; }
            Some(h) => log.push(format!("GPT {}: sem assinatura EFI PART no setor {} (bytes {:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x})", name, lba, h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7])),
            None => log.push(format!("GPT {}: setor {} ilegivel", name, lba)),
        }
    }
    let Some((name, h)) = hdr else { return out };
    let (lba, count, size) = (le64(&h, 72), le32(&h, 80) as u64, le32(&h, 84) as u64);
    log.push(format!("GPT {}: entradas em {} (x{} de {} bytes)", name, lba, count, size));
    if size < 128 || size > 4096 || count == 0 || count > 1024 { log.push("GPT: tamanho/quantidade de entradas invalidos".into()); return out; }
    let bs = b.block_size() as u64;
    let total = (count * size).div_ceil(bs);
    let mut raw = Vec::new();
    let mut done = 0u64;
    while done < total {
        let n = (total - done).min(64) as u32;
        if let Err(e) = b.read(lba + done, n, &mut raw) { log.push(format!("GPT: leitura das entradas falhou no setor {}: {}", lba + done, e)); return out; }
        done += n as u64;
    }
    let mut used = 0;
    for i in 0..count as usize {
        let e = &raw[i * size as usize..(i + 1) * size as usize];
        if e[0..16].iter().all(|&x| x == 0) { continue; }
        used += 1;
        let (first, mut last) = (le64(e, 32), le64(e, 40));
        if last < first { log.push(format!("GPT entrada {}: fim {} antes do inicio {} (ignorada)", i + 1, last, first)); continue; }
        if last >= total_blocks {
            if first >= total_blocks { log.push(format!("GPT entrada {}: fora do dispositivo ({}..{} de {} setores)", i + 1, first, last, total_blocks)); continue; }
            log.push(format!("GPT entrada {}: fim {} passa do dispositivo ({} setores): ajustado", i + 1, last, total_blocks));
            last = total_blocks - 1;
        }
        let mut ty = [0u8; 16];
        ty.copy_from_slice(&e[0..16]);
        out.push(Part { start: first, len: last - first + 1, mbr_type: 0, gpt_type: Some(ty) });
    }
    log.push(format!("GPT: {} entrada(s) em uso, {} aproveitada(s)", used, out.len()));
    out
}

/// Tenta reconhecer um sistema de arquivos que comeca em `start` (com `len` setores).
pub fn probe(b: &mut dyn Block, start: u64, len: u64) -> Option<Box<dyn Fs>> {
    let s = read_sector(b, start)?;
    if s.len() >= 512 && &s[3..11] == b"EXFAT   " { return exfat::Exfat::mount(b, start, len).ok().map(|f| Box::new(f) as Box<dyn Fs>); }
    if s.len() >= 512 && &s[3..11] == b"NTFS    " { return ntfs::Ntfs::mount(b, start, len).ok().map(|f| Box::new(f) as Box<dyn Fs>); }
    if crate::iso::looks_like_iso(b, start) { if let Ok(f) = crate::iso::Iso::mount(b, start, len) { return Some(Box::new(f)); } }
    fat::Fat::mount(b, start, len).ok().map(|f| Box::new(f) as Box<dyn Fs>)
}

/// Descreve o que ha no inicio de `start`: assinatura conhecida (NTFS, ext, ISO9660, FAT...) e o motivo da recusa.
pub fn identify(b: &mut dyn Block, start: u64) -> alloc::string::String {
    use alloc::{format, string::String, vec::Vec};
    let mut what: Vec<&str> = Vec::new();
    let s = read_sector(b, start).unwrap_or_default();
    if s.len() >= 512 {
        if &s[3..11] == b"NTFS    " { what.push("NTFS"); }
        if &s[3..11] == b"EXFAT   " { what.push("exFAT"); }
        if &s[54..57] == b"FAT" || &s[82..85] == b"FAT" { what.push("rotulo FAT no boot"); }
        if &s[3..11] == b"-FVE-FS-" { what.push("BitLocker"); }
    }
    let mut ext = Vec::new();
    if b.read(start + 2, 1, &mut ext).is_ok() && ext.len() >= 512 && ext[56] == 0x53 && ext[57] == 0xEF { what.push("ext2/3/4"); }
    let mut iso = Vec::new();
    if b.block_size() == 512 && b.read(start + 64, 1, &mut iso).is_ok() && iso.len() >= 6 && &iso[1..6] == b"CD001" { what.push("ISO9660"); }
    if s.len() >= 4 && &s[0..4] == b"XFSB" { what.push("XFS"); }
    let err = match fat::Fat::mount(b, start, u64::MAX / 2) { Err(crate::FsError::Corrupt(m)) => String::from(m), Err(e) => format!("{:?}", e), Ok(_) => String::from("montaria") };
    let err = if s.len() >= 11 && &s[3..11] == b"NTFS    " { match ntfs::Ntfs::mount(b, start, u64::MAX / 2) { Err(crate::FsError::Corrupt(m)) => format!("NTFS recusou: {}", m), Err(e) => format!("NTFS recusou: {:?}", e), Ok(_) => String::from("NTFS montaria") } } else { err };
    let head: String = s.iter().take(16).map(|x| format!("{:02x}", x)).collect::<Vec<_>>().join("");
    format!("assinatura: {}; FAT recusou: {}; primeiros bytes {}", if what.is_empty() { "desconhecida".into() } else { what.join("+") }, err, head)
}

/// Tudo que da para montar no dispositivo, com uma linha de diagnostico por particao.
pub fn scan(b: &mut dyn Block) -> (Vec<Volume>, Vec<String>) {
    let mut log = Vec::new();
    let mut vols = Vec::new();
    let total = b.blocks();
    if let Some(fs) = probe(b, 0, total) {
        log.push(alloc::format!("sem tabela de particoes: {} \"{}\" em todo o dispositivo", fs.kind(), fs.label()));
        let hybrid = fs.kind() == "ISO9660";
        vols.push(Volume { start: 0, len: total, fs });
        // pendrive de instalacao (ISO hibrida): alem do ISO pode haver particao EFI (FAT) valida
        if !hybrid { return (vols, log); }
    }
    let parts = partitions_diag(b, &mut log);
    if parts.is_empty() { log.push("nenhuma particao reconhecida".into()); }
    for (i, p) in parts.iter().enumerate() {
        match probe(b, p.start, p.len) {
            Some(fs) => { log.push(alloc::format!("particao {}: inicio {} tamanho {} -> {} \"{}\"{}", i + 1, p.start, p.len, fs.kind(), fs.label(), if fs.writable() { "" } else { " (somente leitura)" }));
                if !fs.note().is_empty() { log.push(alloc::format!("particao {}: aviso: {}", i + 1, fs.note())); }; vols.push(Volume { start: p.start, len: p.len, fs }); }
            None => log.push(alloc::format!("particao {}: inicio {} tamanho {} tipo {:02x}: sistema de arquivos nao suportado (so FAT12/16/32, exFAT, NTFS e ISO9660); {}", i + 1, p.start, p.len, p.mbr_type, identify(b, p.start))),
        }
    }
    (vols, log)
}
