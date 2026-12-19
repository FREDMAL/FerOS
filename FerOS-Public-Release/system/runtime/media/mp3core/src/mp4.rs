//! Leitor de **MP4/M4A** (ISO/IEC 14496-12/14) só para a faixa de áudio AAC: `moov/trak/mdia/minf/stbl` (`stsd` →
//! `mp4a` → `esds` com o AudioSpecificConfig; tabelas `stsz`, `stsc`, `stco`/`co64`), lista de edição (`elst`, que diz
//! o atraso do codificador e o fim exato), tags do iTunes (`udta/meta/ilst`: título, artista, álbum, faixa) e MP4
//! **fragmentado** (`moof/traf/tfhd/trun`, o formato do áudio do YouTube e de streaming).
use crate::aac::Frame;
use crate::{Meta, Source};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// A faixa de áudio achada.
#[derive(Clone, Debug, Default)]
pub struct Track { pub asc: Vec<u8>, pub frames: Vec<Frame>, pub timescale: u32, /// Amostras do atraso do codificador (a pular no começo).
    pub priming: u64, /// Duração útil em amostras (0 = desconhecida).
    pub duration: u64, pub meta: Meta }

fn rd(s: &mut dyn Source, off: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match s.read_at(off + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(n) => got += n }
    }
    got
}
fn be32(b: &[u8], o: usize) -> Option<u32> { b.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]])) }
fn be64(b: &[u8], o: usize) -> Option<u64> { b.get(o..o + 8).map(|x| u64::from_be_bytes(x.try_into().unwrap())) }
fn be16(b: &[u8], o: usize) -> Option<u16> { b.get(o..o + 2).map(|x| u16::from_be_bytes([x[0], x[1]])) }

/// Caixas filhas de `b` (que começa no conteúdo): (tipo, conteúdo).
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut v = Vec::new();
    let mut o = 0usize;
    while o + 8 <= b.len() {
        let size = be32(b, o).unwrap_or(0) as u64;
        let kind: [u8; 4] = b[o + 4..o + 8].try_into().unwrap();
        let (hl, size) = match size {
            1 => (16usize, be64(b, o + 8).unwrap_or(0)),
            0 => (8, (b.len() - o) as u64),
            n => (8, n),
        };
        if size < hl as u64 || o as u64 + size > b.len() as u64 { break; }
        v.push((kind, &b[o + hl..o + size as usize]));
        o += size as usize;
    }
    v
}
fn child<'a>(b: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> { boxes(b).into_iter().find(|(k, _)| k == kind).map(|(_, c)| c) }

/// Descritor MPEG-4 (tag + tamanho em 7 bits por byte).
fn desc(b: &[u8], o: &mut usize) -> Option<(u8, usize)> {
    let tag = *b.get(*o)?;
    *o += 1;
    let mut len = 0usize;
    for _ in 0..4 {
        let x = *b.get(*o)?;
        *o += 1;
        len = (len << 7) | (x & 0x7F) as usize;
        if x & 0x80 == 0 { break; }
    }
    Some((tag, len))
}
/// `esds` → DecoderSpecificInfo (o AudioSpecificConfig), se o tipo de objeto for áudio MPEG-4 (0x40).
fn esds_asc(b: &[u8]) -> Option<Vec<u8>> {
    let mut o = 4; // versão + flags
    let (tag, _) = desc(b, &mut o)?;
    if tag != 3 { return None; }
    o += 2;
    let flags = *b.get(o)?;
    o += 1;
    if flags & 0x80 != 0 { o += 2; }
    if flags & 0x40 != 0 { let n = *b.get(o)? as usize; o += 1 + n; }
    if flags & 0x20 != 0 { o += 2; }
    let (tag, _) = desc(b, &mut o)?;
    if tag != 4 || *b.get(o)? != 0x40 { return None; }
    o += 13;
    let (tag, len) = desc(b, &mut o)?;
    if tag != 5 { return None; }
    b.get(o..o + len).map(|x| x.to_vec())
}

fn ilst(b: &[u8], m: &mut Meta) {
    for (k, item) in boxes(b) {
        let Some(data) = child(item, b"data") else { continue };
        if data.len() < 8 { continue; }
        let val = &data[8..];
        let text = || String::from_utf8_lossy(val).into_owned();
        match &k {
            b"\xa9nam" => m.title = text(),
            b"\xa9ART" | b"aART" if m.artist.is_empty() || &k == b"\xa9ART" => m.artist = text(),
            b"\xa9alb" => m.album = text(),
            b"trkn" if val.len() >= 4 => m.track = be16(val, 2).unwrap_or(0) as u32,
            _ => {}
        }
    }
}

/// Lê a caixa de topo em `off`: (tipo, início do conteúdo, fim).
fn top_box(s: &mut dyn Source, off: u64, len: u64) -> Option<([u8; 4], u64, u64)> {
    let mut h = [0u8; 16];
    if rd(s, off, &mut h) < 8 { return None; }
    let size = be32(&h, 0)? as u64;
    let kind: [u8; 4] = h[4..8].try_into().ok()?;
    let (hl, size) = match size { 1 => (16, be64(&h, 8)?), 0 => (8, len - off), n => (8, n) };
    if size < hl { return None; }
    // caixa que passa do fim (arquivo cortado): vale até o fim
    Some((kind, off + hl, (off + size).min(len)))
}

/// Varre as caixas de topo: o `moov` inteiro e onde estão os `moof` (MP4 fragmentado).
fn scan(s: &mut dyn Source) -> Option<(Vec<u8>, Vec<(u64, u64, u64)>)> {
    let len = s.len();
    let mut off = 0u64;
    let (mut moov, mut ftyp, mut moofs) = (None, false, Vec::new());
    while off + 8 <= len {
        let (kind, start, end) = top_box(s, off, len)?;
        match &kind {
            b"ftyp" => ftyp = true,
            b"moov" => {
                if end - start > 64 << 20 { return None; }
                let mut b = vec![0u8; (end - start) as usize];
                rd(s, start, &mut b);
                moov = Some(b);
            }
            b"moof" => moofs.push((off, start, end)),
            _ => {}
        }
        if !ftyp && off == 0 && &kind != b"ftyp" { return None; }
        if end <= off { break; }
        off = end;
    }
    Some((moov?, moofs))
}

/// Tabelas clássicas de amostras de um `stbl`: (offset, tamanho) de cada amostra, em ordem de decodificação.
fn sample_table(stbl: &[u8]) -> Option<Vec<Frame>> {
    let mut frames = Vec::new();
    let (Some(stsz), Some(stsc)) = (child(stbl, b"stsz"), child(stbl, b"stsc")) else { return Some(frames) };
    let fixed = be32(stsz, 4)?;
    let count = be32(stsz, 8)? as usize;
    let size_of = |i: usize| if fixed != 0 { Some(fixed) } else { be32(stsz, 12 + i * 4) };
    let chunks: Vec<u64> = if let Some(c) = child(stbl, b"stco") {
        (0..be32(c, 4)? as usize).filter_map(|i| be32(c, 8 + i * 4).map(|x| x as u64)).collect()
    } else if let Some(c) = child(stbl, b"co64") {
        (0..be32(c, 4)? as usize).filter_map(|i| be64(c, 8 + i * 8)).collect()
    } else { Vec::new() };
    let runs: Vec<(u32, u32)> = (0..be32(stsc, 4)? as usize).filter_map(|i| Some((be32(stsc, 8 + i * 12)?, be32(stsc, 12 + i * 12)?))).collect();
    let mut si = 0usize;
    for (ci, &coff) in chunks.iter().enumerate() {
        let n = runs.iter().rev().find(|r| r.0 as usize <= ci + 1).map_or(0, |r| r.1) as usize;
        let mut o = coff;
        for _ in 0..n {
            if si >= count { break; }
            let sz = size_of(si)?;
            frames.push(Frame { off: o, len: sz });
            o += sz as u64;
            si += 1;
        }
    }
    Some(frames)
}

pub fn open(s: &mut dyn Source) -> Option<Track> { open_tipo(s, false) }
/// C27.6: a faixa AC-3/E-AC-3 (`ac-3`/`ec-3`) de um filme (`asc` vem vazio: o próprio pacote diz tudo).
pub fn open_dolby(s: &mut dyn Source) -> Option<Track> { open_tipo(s, true) }
fn open_tipo(s: &mut dyn Source, dolby: bool) -> Option<Track> {
    let len = s.len();
    let (moov, moofs) = scan(s)?;
    let mvhd_scale = child(&moov, b"mvhd").and_then(|m| if m.first() == Some(&1) { be32(m, 20) } else { be32(m, 12) }).unwrap_or(0);
    let mut meta = Meta::default();
    if let Some(il) = child(&moov, b"udta").and_then(|u| child(u, b"meta")).and_then(|m| m.get(4..)).and_then(|m| child(m, b"ilst")) { ilst(il, &mut meta); }
    for (k, trak) in boxes(&moov) {
        if &k != b"trak" { continue; }
        let Some(mdia) = child(trak, b"mdia") else { continue };
        if child(mdia, b"hdlr").and_then(|h| h.get(8..12)) != Some(b"soun") { continue; }
        let Some(stbl) = child(mdia, b"minf").and_then(|m| child(m, b"stbl")) else { continue };
        let Some(stsd) = child(stbl, b"stsd") else { continue };
        let Some(entry) = stsd.get(8..).map(boxes).and_then(|v| v.into_iter().find(|(k, _)| if dolby { k == b"ac-3" || k == b"ec-3" } else { k == b"mp4a" })) else { continue };
        // AudioSampleEntry: 28 bytes antes das caixas filhas (versão 0); v1/v2 têm mais
        let ver = be16(entry.1, 8).unwrap_or(0);
        let skip = match ver { 1 => 28 + 16, 2 => 28 + 36, _ => 28 };
        let asc = if dolby { Vec::new() } else {
            let Some(asc) = entry.1.get(skip..).and_then(|c| child(c, b"esds")).and_then(esds_asc) else { continue };
            asc
        };
        let mdhd = child(mdia, b"mdhd")?;
        let (timescale, mdur) = if mdhd.first() == Some(&1) { (be32(mdhd, 20)?, be64(mdhd, 24)?) } else { (be32(mdhd, 12)?, be32(mdhd, 16)? as u64) };
        // quadros: tabelas clássicas
        let mut frames = sample_table(stbl)?;
        // MP4 fragmentado
        let track_id = child(trak, b"tkhd").and_then(|t| if t.first() == Some(&1) { be32(t, 20) } else { be32(t, 12) }).unwrap_or(1);
        let trex_size = child(&moov, b"mvex").and_then(|m| boxes(m).into_iter().filter(|(k, _)| k == b"trex").map(|(_, c)| c).find(|c| be32(c, 4) == Some(track_id))).and_then(|t| be32(t, 16)).unwrap_or(0);
        let mut frag_samples = 0u64;
        for &(moof_off, start, end) in &moofs {
            if end - start > 16 << 20 { continue; }
            let mut b = vec![0u8; (end - start) as usize];
            rd(s, start, &mut b);
            for (k, traf) in boxes(&b) {
                if &k != b"traf" { continue; }
                let Some(tfhd) = child(traf, b"tfhd") else { continue };
                if be32(tfhd, 4) != Some(track_id) { continue; }
                let fl = be32(tfhd, 0).unwrap_or(0) & 0xFF_FFFF;
                let mut o = 8;
                let mut base = moof_off;
                if fl & 1 != 0 { base = be64(tfhd, o).unwrap_or(moof_off); o += 8; }
                if fl & 2 != 0 { o += 4; }
                if fl & 8 != 0 { o += 4; }
                let def_size = if fl & 0x10 != 0 { be32(tfhd, o).unwrap_or(trex_size) } else { trex_size };
                for (k2, trun) in boxes(traf) {
                    if &k2 != b"trun" { continue; }
                    let tf = be32(trun, 0).unwrap_or(0) & 0xFF_FFFF;
                    let n = be32(trun, 4).unwrap_or(0) as usize;
                    let mut p = 8;
                    let mut data = base;
                    if tf & 1 != 0 { data = (base as i64 + be32(trun, p).unwrap_or(0) as i32 as i64) as u64; p += 4; }
                    if tf & 4 != 0 { p += 4; }
                    for _ in 0..n.min(1 << 20) {
                        if tf & 0x100 != 0 { p += 4; }
                        let sz = if tf & 0x200 != 0 { let v = be32(trun, p).unwrap_or(0); p += 4; v } else { def_size };
                        if tf & 0x400 != 0 { p += 4; }
                        if tf & 0x800 != 0 { p += 4; }
                        frames.push(Frame { off: data, len: sz });
                        data += sz as u64;
                        frag_samples += 1024;
                    }
                }
            }
        }
        frames.retain(|f| f.len > 0 && f.off + f.len as u64 <= len);
        if frames.is_empty() { return None; }
        // lista de edição: atraso do codificador (media_time) e duração útil
        let (mut priming, mut duration) = (0u64, 0u64);
        if let Some(elst) = child(trak, b"edts").and_then(|e| child(e, b"elst")) {
            let v1 = elst.first() == Some(&1);
            let n = be32(elst, 4).unwrap_or(0);
            let mut o = 8;
            for _ in 0..n.min(4) {
                let (dur, mt) = if v1 { (be64(elst, o).unwrap_or(0), be64(elst, o + 8).unwrap_or(0) as i64) } else { (be32(elst, o).unwrap_or(0) as u64, be32(elst, o + 4).unwrap_or(0) as i32 as i64) };
                o += if v1 { 20 } else { 12 };
                if mt < 0 { continue; } // edição vazia
                priming = mt as u64;
                if dur > 0 && mvhd_scale > 0 { duration = dur * timescale as u64 / mvhd_scale as u64; }
                break;
            }
        }
        if duration == 0 { duration = if mdur > 0 { mdur.saturating_sub(priming) } else { frag_samples.saturating_sub(priming) }; }
        meta.sample_rate = timescale;
        return Some(Track { asc, frames, timescale, priming, duration, meta });
    }
    None
}

// ───────────────────────── faixa de vídeo H.264 ─────────────────────────
/// Uma amostra de vídeo: onde está, tempo de exibição (na escala da faixa) e se é quadro-chave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VSample { pub off: u64, pub len: u32, pub pts: i64, pub key: bool }

#[derive(Clone, Debug, Default)]
pub struct VideoTrack {
    /// `false` = H.264 (`avc1`/`avc3`); `true` = AV1 (`av01`, com `av1` = os OBUs de configuração do `av1C`).
    pub is_av1: bool,
    pub av1: Vec<u8>,
    /// C3.126: HEVC (`hvc1`/`hev1`): o `hvcC` inteiro (perfil, profundidade, VPS/SPS/PPS). 
    pub hevc: Vec<u8>,
    /// Conjuntos de parâmetros (SPS e PPS) do `avcC`, e o tamanho do prefixo de cada NAL nas amostras.
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    pub nal_len: usize,
    pub width: u32,
    pub height: u32,
    pub timescale: u32,
    /// Amostras em ordem de decodificação.
    pub samples: Vec<VSample>,
    /// Tempo de exibição do primeiro quadro (lista de edição) e duração, na escala da faixa.
    pub start: i64,
    pub duration: i64,
    pub has_audio: bool,
}

pub fn avcc(b: &[u8]) -> Option<(Vec<Vec<u8>>, Vec<Vec<u8>>, usize)> {
    if b.len() < 7 || b[0] != 1 { return None; }
    let nal_len = (b[4] & 3) as usize + 1;
    let mut o = 5;
    let nsps = (b[o] & 31) as usize;
    o += 1;
    let mut sps = Vec::new();
    for _ in 0..nsps { let l = be16(b, o)? as usize; o += 2; sps.push(b.get(o..o + l)?.to_vec()); o += l; }
    let npps = *b.get(o)? as usize;
    o += 1;
    let mut pps = Vec::new();
    for _ in 0..npps { let l = be16(b, o)? as usize; o += 2; pps.push(b.get(o..o + l)?.to_vec()); o += l; }
    Some((sps, pps, nal_len))
}

/// C27.6: o registro `avcC` a partir dos conjuntos de parâmetros (o contrário de [`avcc`]).
pub fn monta_avcc(sps: &[Vec<u8>], pps: &[Vec<u8>], nal_len: usize) -> Vec<u8> {
    let p = |i: usize| sps.first().and_then(|s| s.get(i)).copied().unwrap_or(0);
    let mut v = vec![1, p(1), p(2), p(3), 0xFC | (nal_len.clamp(1, 4) - 1) as u8, 0xE0 | sps.len().min(31) as u8];
    let poe = |l: &[Vec<u8>], v: &mut Vec<u8>| for n in l { v.extend_from_slice(&(n.len() as u16).to_be_bytes()); v.extend_from_slice(n); };
    poe(&sps[..sps.len().min(31)], &mut v);
    v.push(pps.len().min(255) as u8);
    poe(&pps[..pps.len().min(255)], &mut v);
    v
}

/// Primeira faixa de vídeo H.264 (`avc1`/`avc3`) do arquivo.
pub fn open_video(s: &mut dyn Source) -> Option<VideoTrack> {
    let len = s.len();
    let (moov, moofs) = scan(s)?;
    let mvhd_scale = child(&moov, b"mvhd").and_then(|m| if m.first() == Some(&1) { be32(m, 20) } else { be32(m, 12) }).unwrap_or(0);
    let has_audio = boxes(&moov).into_iter().filter(|(k, _)| k == b"trak").any(|(_, t)| child(t, b"mdia").and_then(|m| child(m, b"hdlr")).and_then(|h| h.get(8..12)) == Some(b"soun"));
    for (k, trak) in boxes(&moov) {
        if &k != b"trak" { continue; }
        let Some(mdia) = child(trak, b"mdia") else { continue };
        if child(mdia, b"hdlr").and_then(|h| h.get(8..12)) != Some(b"vide") { continue; }
        let Some(stbl) = child(mdia, b"minf").and_then(|m| child(m, b"stbl")) else { continue };
        let Some(stsd) = child(stbl, b"stsd") else { continue };
        let Some(entry) = stsd.get(8..).map(boxes).and_then(|v| v.into_iter().find(|(k, _)| k == b"avc1" || k == b"avc3" || k == b"av01" || k == b"hvc1" || k == b"hev1")) else { continue };
        // VisualSampleEntry: largura/altura em 24..28; caixas filhas a partir de 78
        let (width, height) = (be16(entry.1, 24)? as u32, be16(entry.1, 26)? as u32);
        let is_av1 = &entry.0 == b"av01";
        let is_hevc = &entry.0 == b"hvc1" || &entry.0 == b"hev1";
        let mut hevc = Vec::new();
        let (sps, pps, nal_len, av1) = if is_hevc {
            let Some(c) = entry.1.get(78..).and_then(|c| child(c, b"hvcC")) else { continue };
            if c.len() < 23 { continue; }
            hevc = c.to_vec();
            (Vec::new(), Vec::new(), (c[21] & 3) as usize + 1, Vec::new())
        } else if is_av1 {
            // av1C: 4 bytes (marcador, versão, perfil/nível, profundidade...) + configOBUs (o cabeçalho de sequência)
            let Some(c) = entry.1.get(78..).and_then(|c| child(c, b"av1C")) else { continue };
            if c.len() < 4 || c[0] & 0x80 == 0 { continue; }
            (Vec::new(), Vec::new(), 4, c[4..].to_vec())
        } else {
            let Some((sps, pps, nal_len)) = entry.1.get(78..).and_then(|c| child(c, b"avcC")).and_then(avcc) else { continue };
            (sps, pps, nal_len, Vec::new())
        };
        let mdhd = child(mdia, b"mdhd")?;
        let (timescale, mdur) = if mdhd.first() == Some(&1) { (be32(mdhd, 20)?, be64(mdhd, 24)? as i64) } else { (be32(mdhd, 12)?, be32(mdhd, 16)? as i64) };
        let mut samples = Vec::new();
        // clássico: tamanhos/offsets + stts (durações) + ctts (deslocamento de exibição) + stss (quadros-chave)
        let table = sample_table(stbl)?;
        if !table.is_empty() {
            let mut durs = Vec::with_capacity(table.len());
            if let Some(stts) = child(stbl, b"stts") {
                for i in 0..be32(stts, 4)? as usize { let (n, d) = (be32(stts, 8 + i * 8)?, be32(stts, 12 + i * 8)?); for _ in 0..n { if durs.len() < table.len() { durs.push(d as i64); } } }
            }
            let mut ctts_v = Vec::new();
            if let Some(ctts) = child(stbl, b"ctts") {
                for i in 0..be32(ctts, 4)? as usize { let (n, o) = (be32(ctts, 8 + i * 8)?, be32(ctts, 12 + i * 8)? as i32 as i64); for _ in 0..n { if ctts_v.len() < table.len() { ctts_v.push(o); } } }
            }
            let keys: Option<Vec<u32>> = child(stbl, b"stss").map(|st| (0..be32(st, 4).unwrap_or(0) as usize).filter_map(|i| be32(st, 8 + i * 4)).collect());
            let mut dts = 0i64;
            for (i, f) in table.iter().enumerate() {
                let key = keys.as_ref().is_none_or(|k| k.binary_search(&(i as u32 + 1)).is_ok());
                samples.push(VSample { off: f.off, len: f.len, pts: dts + ctts_v.get(i).copied().unwrap_or(0), key });
                dts += durs.get(i).copied().unwrap_or(0);
            }
        }
        // fragmentado
        let track_id = child(trak, b"tkhd").and_then(|t| if t.first() == Some(&1) { be32(t, 20) } else { be32(t, 12) }).unwrap_or(1);
        let trex = child(&moov, b"mvex").and_then(|m| boxes(m).into_iter().filter(|(k, _)| k == b"trex").map(|(_, c)| c).find(|c| be32(c, 4) == Some(track_id)));
        let (trex_dur, trex_size, trex_flags) = trex.map_or((0, 0, 0), |t| (be32(t, 12).unwrap_or(0), be32(t, 16).unwrap_or(0), be32(t, 20).unwrap_or(0)));
        let mut fdts = samples.last().map_or(0, |_| 0i64);
        for &(moof_off, start, end) in &moofs {
            if end - start > 16 << 20 { continue; }
            let mut b = vec![0u8; (end - start) as usize];
            rd(s, start, &mut b);
            for (k, traf) in boxes(&b) {
                if &k != b"traf" { continue; }
                let Some(tfhd) = child(traf, b"tfhd") else { continue };
                if be32(tfhd, 4) != Some(track_id) { continue; }
                let fl = be32(tfhd, 0).unwrap_or(0) & 0xFF_FFFF;
                let mut o = 8;
                let mut base = moof_off;
                if fl & 1 != 0 { base = be64(tfhd, o).unwrap_or(moof_off); o += 8; }
                if fl & 2 != 0 { o += 4; }
                let def_dur = if fl & 8 != 0 { let v = be32(tfhd, o).unwrap_or(trex_dur); o += 4; v } else { trex_dur };
                let def_size = if fl & 0x10 != 0 { let v = be32(tfhd, o).unwrap_or(trex_size); o += 4; v } else { trex_size };
                let def_flags = if fl & 0x20 != 0 { be32(tfhd, o).unwrap_or(trex_flags) } else { trex_flags };
                if let Some(tfdt) = child(traf, b"tfdt") { fdts = if tfdt.first() == Some(&1) { be64(tfdt, 4).unwrap_or(0) as i64 } else { be32(tfdt, 4).unwrap_or(0) as i64 }; }
                for (k2, trun) in boxes(traf) {
                    if &k2 != b"trun" { continue; }
                    let tf = be32(trun, 0).unwrap_or(0) & 0xFF_FFFF;
                    let ver = trun.first().copied().unwrap_or(0);
                    let n = be32(trun, 4).unwrap_or(0) as usize;
                    let mut p = 8;
                    let mut data = base;
                    if tf & 1 != 0 { data = (base as i64 + be32(trun, p).unwrap_or(0) as i32 as i64) as u64; p += 4; }
                    let first_flags = if tf & 4 != 0 { let v = be32(trun, p); p += 4; v } else { None };
                    for i in 0..n.min(1 << 20) {
                        let dur = if tf & 0x100 != 0 { let v = be32(trun, p).unwrap_or(0); p += 4; v } else { def_dur };
                        let sz = if tf & 0x200 != 0 { let v = be32(trun, p).unwrap_or(0); p += 4; v } else { def_size };
                        let flags = if tf & 0x400 != 0 { let v = be32(trun, p).unwrap_or(0); p += 4; v } else if i == 0 { first_flags.unwrap_or(def_flags) } else { def_flags };
                        let cto = if tf & 0x800 != 0 { let v = be32(trun, p).unwrap_or(0); p += 4; if ver == 0 { v as i64 } else { v as i32 as i64 } } else { 0 };
                        // sample_is_non_sync_sample = bit 16
                        samples.push(VSample { off: data, len: sz, pts: fdts + cto, key: flags & 0x1_0000 == 0 });
                        data += sz as u64;
                        fdts += dur as i64;
                    }
                }
            }
        }
        samples.retain(|f| f.len > 0 && f.off + f.len as u64 <= len);
        if samples.is_empty() { return None; }
        let (mut start, mut duration) = (samples.iter().map(|x| x.pts).min().unwrap_or(0), 0i64);
        if let Some(elst) = child(trak, b"edts").and_then(|e| child(e, b"elst")) {
            let v1 = elst.first() == Some(&1);
            let n = be32(elst, 4).unwrap_or(0);
            let mut o = 8;
            for _ in 0..n.min(4) {
                let (dur, mt) = if v1 { (be64(elst, o).unwrap_or(0), be64(elst, o + 8).unwrap_or(0) as i64) } else { (be32(elst, o).unwrap_or(0) as u64, be32(elst, o + 4).unwrap_or(0) as i32 as i64) };
                o += if v1 { 20 } else { 12 };
                if mt < 0 { continue; }
                start = mt;
                if dur > 0 && mvhd_scale > 0 { duration = (dur * timescale as u64 / mvhd_scale as u64) as i64; }
                break;
            }
        }
        if duration == 0 { duration = if mdur > 0 { mdur - start } else { samples.iter().map(|x| x.pts).max().unwrap_or(0) - start }; }
        return Some(VideoTrack { is_av1, av1, hevc, sps, pps, nal_len, width, height, timescale, samples, start, duration: duration.max(1), has_audio });
    }
    None
}
