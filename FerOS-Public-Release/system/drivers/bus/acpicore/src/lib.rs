//! ACPI so leitura, sem interprete de AML: procura nas tabelas (DSDT/SSDT) os identificadores de dispositivos que interessam
//! (botoes de energia/volume e o controlador de GPIO do PCH) e decodifica, por heuristica de bytes, os descritores de recurso
//! (GPIO, Memory32Fixed) que aparecem logo depois do `_HID`. NAO e um parser AML: se o `_CRS` for montado por um metodo, nada aparece
//! e o relatorio mostra os bytes crus para eu analisar. O objetivo e saber QUAIS pinos e QUAL controlador antes de escrever o driver.
#![cfg_attr(not(test), no_std)]
extern crate alloc;
use alloc::{format, string::String, vec::Vec};

pub struct Tbl<'a> { pub sig: [u8; 4], pub data: &'a [u8] }

pub fn sig_str(s: &[u8; 4]) -> String { s.iter().map(|&c| if c.is_ascii_graphic() { c as char } else { '?' }).collect() }

/// Dispositivos que procuramos. PNP* e codificado como EISAID no AML; os outros sao strings.
pub const IDS: [&str; 9] = ["PNP0C0C", "PNP0C0E", "INT33D3", "MSHW0040", "MSHW0028", "INT344B", "INT3452", "INT34BB", "INT3453"];

/// Bytes que aparecem no AML para o identificador `id`: string ASCII terminada em 0, ou EISAID de 4 bytes para "PNPxxxx"/"ACPxxxx".
pub fn id_pattern(id: &str) -> Vec<u8> {
    let b = id.as_bytes();
    if b.len() == 7 && (id.starts_with("PNP") || id.starts_with("ACP")) {
        let m = (((b[0] - 0x40) as u16) << 10) | (((b[1] - 0x40) as u16) << 5) | (b[2] - 0x40) as u16;
        let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
        return alloc::vec![(m >> 8) as u8, m as u8, hex(b[3]) << 4 | hex(b[4]), hex(b[5]) << 4 | hex(b[6])];
    }
    let mut v = b.to_vec();
    v.push(0);
    v
}

fn find_all(hay: &[u8], pat: &[u8], max: usize) -> Vec<usize> {
    let mut out = Vec::new();
    if pat.is_empty() || hay.len() < pat.len() { return out; }
    let mut i = 0;
    while i + pat.len() <= hay.len() && out.len() < max {
        if &hay[i..i + pat.len()] == pat { out.push(i); i += pat.len(); } else { i += 1; }
    }
    out
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Res {
    /// GPIO: `int` = GpioInt (senao GpioIo), flags de interrupcao/IO, pull (0 padrao, 1 acima, 2 abaixo, 3 nenhum), pinos, nome do controlador.
    Gpio { int: bool, flags: u16, pull: u8, pins: Vec<u16>, src: String },
    Mem32 { base: u32, len: u32 },
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?)) }
fn u32_at(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }

/// Tenta decodificar um descritor GPIO (0x8C) comecando em `b[0]`. So aceita se todos os campos forem coerentes.
fn gpio_at(b: &[u8]) -> Option<(Res, usize)> {
    if *b.first()? != 0x8C { return None; }
    let len = u16_at(b, 1)? as usize;
    if !(23..=255).contains(&len) || 3 + len > b.len() { return None; }
    let d = &b[3..3 + len]; // d[0] = revisao (byte 3 do descritor)
    if d[0] != 1 || d[1] > 1 { return None; }
    let (flags, pull) = (u16_at(d, 4)?, d[6]);
    let (pin_off, name_off) = (u16_at(d, 11)? as usize, u16_at(d, 14)? as usize);
    // offsets sao relativos ao inicio do descritor (byte 0 = 0x8C): no slice `d` (que comeca no byte 3) subtrai 3
    let (po, no) = (pin_off.checked_sub(3)?, name_off.checked_sub(3)?);
    if po < 20 || no < po || no >= d.len() || (no - po) % 2 != 0 || (no - po) == 0 || (no - po) > 64 { return None; }
    if pull > 3 { return None; }
    let pins: Vec<u16> = (po..no).step_by(2).filter_map(|i| u16_at(d, i)).collect();
    let end = d[no..].iter().position(|&c| c == 0)?;
    let nm = &d[no..no + end];
    if nm.is_empty() || !nm.iter().all(|&c| c.is_ascii_graphic()) { return None; }
    Some((Res::Gpio { int: d[1] == 0, flags, pull, pins, src: nm.iter().map(|&c| c as char).collect() }, 3 + len))
}

fn mem32_at(b: &[u8]) -> Option<(Res, usize)> {
    if *b.first()? != 0x86 || u16_at(b, 1)? != 9 || b.get(3)? > &1 { return None; }
    let (base, len) = (u32_at(b, 4)?, u32_at(b, 8)?);
    if len == 0 || len > 0x1000_0000 { return None; }
    Some((Res::Mem32 { base, len }, 12))
}

/// Varre `win` byte a byte em busca de descritores validos (no maximo `max`).
pub fn scan_resources(win: &[u8], max: usize) -> Vec<Res> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < win.len() && out.len() < max {
        let hit = match win[i] { 0x8C => gpio_at(&win[i..]), 0x86 => mem32_at(&win[i..]), _ => None };
        match hit { Some((r, n)) => { out.push(r); i += n; } None => i += 1 }
    }
    out
}

/// Janela de bytes depois de um `_HID`: ate o proximo `_HID` (outro dispositivo) ou 3000 bytes.
fn window(data: &[u8], at: usize) -> &[u8] {
    let rest = &data[at..];
    let stop = find_all(&rest[1..], b"_HID", 1).first().map(|&p| p + 1).unwrap_or(rest.len());
    &rest[..stop.min(3000)]
}

fn describe(r: &Res) -> String {
    match r {
        Res::Gpio { int, flags, pull, pins, src } => {
            let p: Vec<String> = pins.iter().map(|x| format!("{:#x}", x)).collect();
            format!("{} pino {} fl={:#x} pull={} em {}", if *int { "GpioInt" } else { "GpioIo" }, p.join(","), flags, pull, src)
        }
        Res::Mem32 { base, len } => format!("Mem32 {:#x}+{:#x}", base, len),
    }
}

/// Linhas do FADT: perfil, SCI, blocos PM1 e as flags que dizem se o botao de energia e fixo ou por metodo.
pub fn fadt_lines(d: &[u8]) -> Vec<String> {
    let mut v = Vec::new();
    if d.len() < 116 { v.push(format!("FADT curta ({} bytes)", d.len())); return v; }
    let flags = u32_at(d, 112).unwrap_or(0);
    v.push(format!("FADT rev {} perfil {} SCI {} PM1a_EVT {:#x} PM1a_CNT {:#x} GPE0 {:#x}", d[8], d[45], u16_at(d, 46).unwrap_or(0),
        u32_at(d, 56).unwrap_or(0), u32_at(d, 64).unwrap_or(0), u32_at(d, 80).unwrap_or(0)));
    v.push(format!("flags {:#x}: botao de energia {} · sleep-button {} · HW reduzido {}", flags,
        if flags & 0x10 != 0 { "por metodo (sem bit fixo)" } else { "FIXO" },
        if flags & 0x20 != 0 { "por metodo" } else { "fixo" }, if flags & (1 << 20) != 0 { "sim" } else { "nao" }));
    v
}

/// Id do dispositivo cujo `_HID` aparece em `data[at..]` (string "XXXX000" apos 0x0D, ou EISAID apos 0x0C), se der para ler.
fn hid_id_at(data: &[u8], at: usize) -> Option<String> {
    let b = data.get(at + 4..at + 4 + 13)?;
    if b[0] == 0x0D {
        let end = b[1..].iter().position(|&c| c == 0)?;
        let s = &b[1..1 + end];
        return (!s.is_empty() && s.iter().all(|c| c.is_ascii_graphic())).then(|| s.iter().map(|&c| c as char).collect());
    }
    if b[0] == 0x0C {
        let m = ((b[1] as u16) << 8) | b[2] as u16;
        let l = |v: u16| ((v & 31) as u8 + 0x40) as char;
        return Some(format!("{}{}{}{:02X}{:02X}", l(m >> 10), l(m >> 5), l(m), b[3], b[4]));
    }
    None
}

/// TODOS os descritores GPIO/Mem32 que parecem validos na tabela, com o offset e o `_HID` mais proximo ANTES deles (para ligar pino -> dispositivo).
pub fn gpio_list(t: &Tbl, max_bytes: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut total = 0;
    let hids = find_all(t.data, b"_HID", 4000);
    let mut i = 0;
    while i < t.data.len() {
        let hit = match t.data[i] { 0x8C => gpio_at(&t.data[i..]), _ => None };
        if let Some((r, n)) = hit {
            let owner = hids.iter().rev().find(|&&h| h < i).and_then(|&h| hid_id_at(t.data, h)).unwrap_or_else(|| "?".into());
            let l = format!("{:#x} [{}] {}", i, owner, describe(&r));
            total += l.len() + 1;
            if total > max_bytes { out.push("(cortado)".into()); break; }
            out.push(l);
            i += n;
        } else { i += 1; }
    }
    if out.is_empty() { out.push(format!("{}: nenhum descritor GPIO valido", sig_str(&t.sig))); }
    out
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect() }

/// Bytes crus (hex) ao redor do primeiro `_HID` de cada dispositivo de interesse, e ao redor do primeiro `_CRS` depois dele.
pub fn hex_dumps(tables: &[Tbl], max_bytes: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for (id, n) in [("INT33D3", 192usize), ("PNP0C0C", 96), ("INT344B", 192)] {
        let pat = id_pattern(id);
        let Some((t, at)) = tables.iter().filter(|t| &t.sig == b"DSDT").find_map(|t| find_all(t.data, &pat, 1).first().map(|&a| (t, a))) else { lines.push(format!("{}: nao achado", id)); continue };
        let start = at.saturating_sub(12);
        let w = &t.data[start..(start + n).min(t.data.len())];
        lines.push(format!("{} a partir de DSDT+{:#x}:", id, start));
        for (k, c) in w.chunks(32).enumerate() { lines.push(format!(" {:x} {}", start + k * 32, hex(c))); }
        if let Some(c) = find_all(window(t.data, at), b"_CRS", 1).first() {
            let cs = at + c;
            let w = &t.data[cs..(cs + 96).min(t.data.len())];
            lines.push(format!("{} _CRS em DSDT+{:#x}:", id, cs));
            for (k, ch) in w.chunks(32).enumerate() { lines.push(format!(" {:x} {}", cs + k * 32, hex(ch))); }
        } else { lines.push(format!("{}: sem _CRS na janela", id)); }
    }
    let mut total = 0;
    let mut out = Vec::new();
    for l in lines { total += l.len() + 1; if total > max_bytes { out.push("(cortado)".into()); break; } out.push(l); }
    out
}

/// Onde cada id aparece, em TODAS as tabelas: "ID: SIG+off SIG+off ..." (ate `per` ocorrencias por id).
pub fn busca(tables: &[Tbl], ids: &[&str], per: usize, max_bytes: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut total = 0;
    for id in ids {
        let pat = id_pattern(id);
        let mut hits: Vec<String> = Vec::new();
        let mut n = 0;
        for t in tables {
            for a in find_all(t.data, &pat, 64) { n += 1; if hits.len() < per { hits.push(format!("{}+{:x}", sig_str(&t.sig), a)); } }
        }
        let l = if n == 0 { format!("{}: nenhum", id) } else { format!("{} ({}): {}", id, n, hits.join(" ")) };
        total += l.len() + 1; if total > max_bytes { out.push("(cortado)".into()); break; }
        out.push(l);
    }
    out
}

/// Para cada nome de 4 letras, as ocorrencias que parecem DEFINICAO (precedidas por Name 0x08 ou OperationRegion 5B 80) em qualquer tabela, com `n` bytes de hex a partir de 3 bytes antes.
pub fn defs_hex(tables: &[Tbl], names: &[&str], n: usize, per: usize, max_bytes: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut total = 0;
    'o: for nm in names {
        let mut found = 0;
        for t in tables {
            for a in find_all(t.data, nm.as_bytes(), 256) {
                let def = (a >= 1 && t.data[a - 1] == 0x08) || (a >= 2 && t.data[a - 2] == 0x5b && t.data[a - 1] == 0x80);
                if !def || found >= per { continue; }
                found += 1;
                let st = a.saturating_sub(3);
                let w = &t.data[st..(st + n).min(t.data.len())];
                let l = format!("{} {}+{:x}: {}", nm, sig_str(&t.sig), a, hex(w));
                total += l.len() + 1; if total > max_bytes { out.push("(cortado)".into()); break 'o; }
                out.push(l);
            }
        }
        if found == 0 { out.push(format!("{}: sem definicao", nm)); }
    }
    out
}

/// Hex ao redor de cada ocorrencia de `id` (ate `per`), em qualquer tabela, pulando `skip` primeiras.
pub fn hex_hits(tables: &[Tbl], id: &str, skip: usize, per: usize, n: usize, max_bytes: usize) -> Vec<String> {
    let pat = id_pattern(id);
    let mut out = Vec::new();
    let mut total = 0;
    let mut k = 0;
    for t in tables {
        for a in find_all(t.data, &pat, 64) {
            k += 1;
            if k <= skip || out.len() >= per { continue; }
            let st = a.saturating_sub(10);
            let l = format!("{} {}+{:x}: {}", id, sig_str(&t.sig), st, hex(&t.data[st..(st + n).min(t.data.len())]));
            total += l.len() + 1; if total > max_bytes { return out; }
            out.push(l);
        }
    }
    if out.is_empty() { out.push(format!("{}: sem outras ocorrencias", id)); }
    out
}

/// Relatorio completo (linhas de texto). `max_bytes` limita o tamanho total (os arquivos de /downloads tem 2 KiB).
pub fn report(tables: &[Tbl], max_bytes: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let ssdt = tables.iter().filter(|t| &t.sig == b"SSDT").count();
    let others: Vec<String> = tables.iter().filter(|t| &t.sig != b"SSDT").map(|t| sig_str(&t.sig)).collect();
    lines.push(format!("{} tabelas: {} + {} SSDT; DSDT {} bytes", tables.len(), others.join(" "), ssdt,
        tables.iter().find(|t| &t.sig == b"DSDT").map_or(0, |t| t.data.len())));
    if let Some(f) = tables.iter().find(|t| &t.sig == b"FACP") { lines.extend(fadt_lines(f.data)); }
    for id in IDS {
        let pat = id_pattern(id);
        let mut shown = 0;
        'tables: for t in tables.iter().filter(|t| &t.sig == b"DSDT" || &t.sig == b"SSDT") {
            for at in find_all(t.data, &pat, 4) {
                let res = scan_resources(window(t.data, at), 4);
                let tail = if res.is_empty() { String::from("(sem recursos decodificados)") } else { res.iter().map(describe).collect::<Vec<_>>().join(" ; ") };
                lines.push(format!("{} {}+{:#x}: {}", id, sig_str(&t.sig), at, tail));
                shown += 1;
                if shown >= 2 { break 'tables; }
            }
        }
        if shown == 0 { lines.push(format!("{}: nao achado", id)); }
    }
    let mut total = 0;
    let mut out = Vec::new();
    for l in lines { total += l.len() + 1; if total > max_bytes { out.push("(relatorio cortado)".into()); break; } out.push(l); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn gpio_int(pin: u16, src: &str) -> Vec<u8> {
        // layout do descritor GPIO (ACPI 6.4): 0x8C, len, rev=1, tipo, flags gerais(2), flags int(2), pull, drive(2), debounce(2),
        // offset da tabela de pinos(2), indice da fonte, offset do nome(2), offset do vendor(2), tamanho do vendor(2), pinos, nome
        let pin_off = 23u16;
        let name_off = pin_off + 2;
        let vendor_off = name_off + src.len() as u16 + 1;
        let len = vendor_off + 0 - 3 + 0; // total - 3
        let mut d = vec![0x8C, 0, 0, 1, 0, 0, 0, 0x11, 0x00, 3, 0, 0, 0, 0, pin_off as u8, 0, 0, name_off as u8, 0, vendor_off as u8, 0, 0, 0];
        // d.len() == 23 (descritor ate o byte 22)
        assert_eq!(d.len(), 23);
        d[14] = pin_off as u8; d[15] = 0;
        d.extend_from_slice(&pin.to_le_bytes());
        d.extend_from_slice(src.as_bytes());
        d.push(0);
        let total = d.len();
        let l = (total - 3) as u16;
        let _ = len;
        d[1..3].copy_from_slice(&l.to_le_bytes());
        d
    }

    #[test]
    fn eisaid_patterns() {
        assert_eq!(id_pattern("PNP0C0C"), [0x41, 0xD0, 0x0C, 0x0C]);
        assert_eq!(id_pattern("INT33D3"), b"INT33D3\0");
    }

    #[test]
    fn decodes_gpio_and_mem32_after_the_hid() {
        let mut dsdt = vec![0u8; 40];
        dsdt.extend_from_slice(b"_HID\x0DINT33D3\0_CRS\x11\x30\x0A\x2C");
        dsdt.extend_from_slice(&gpio_int(0x2a, "\\_SB.PCI0.GPI0"));
        dsdt.extend_from_slice(&[0x86, 9, 0, 1, 0x00, 0x00, 0x60, 0xFD, 0x00, 0x00, 0x01, 0x00]);
        dsdt.extend_from_slice(&[0x79, 0]);
        let t = [Tbl { sig: *b"DSDT", data: &dsdt }];
        let lines = report(&t, 4000);
        let l = lines.iter().find(|l| l.starts_with("INT33D3")).unwrap();
        assert!(l.contains("GpioInt pino 0x2a"), "{l}");
        assert!(l.contains("\\_SB.PCI0.GPI0"), "{l}");
        assert!(l.contains("Mem32 0xfd600000+0x10000"), "{l}");
        assert!(lines.iter().any(|l| l == "MSHW0040: nao achado"));
    }

    #[test]
    fn garbage_bytes_that_look_like_descriptors_are_rejected() {
        // 0x8C seguido de coisas incoerentes nao pode virar recurso
        let junk = [0x8Cu8, 0x05, 0x00, 0x01, 0x00, 0x8C, 0xFF, 0xFF, 0x86, 0x01, 0x00];
        assert!(scan_resources(&junk, 4).is_empty());
        assert!(scan_resources(&[], 4).is_empty());
    }

    #[test]
    fn the_window_stops_at_the_next_device() {
        let mut d = vec![0u8; 8];
        d.extend_from_slice(b"_HID\x0DINT33D3\0");
        d.extend_from_slice(b"_HID\x0DOTHER000\0");
        d.extend_from_slice(&gpio_int(7, "\\_SB.X"));
        let t = [Tbl { sig: *b"DSDT", data: &d }];
        let lines = report(&t, 4000);
        assert!(lines.iter().find(|l| l.starts_with("INT33D3")).unwrap().contains("sem recursos"));
    }

    #[test]
    fn fadt_flags_tell_fixed_from_method_power_button() {
        let mut f = vec![0u8; 244];
        f[8] = 5; f[45] = 8; f[46] = 9;
        f[56..60].copy_from_slice(&0x1800u32.to_le_bytes());
        f[112..116].copy_from_slice(&0x10u32.to_le_bytes());
        let l = fadt_lines(&f);
        assert!(l[0].contains("SCI 9") && l[0].contains("0x1800"));
        assert!(l[1].contains("por metodo"));
        f[112] = 0;
        assert!(fadt_lines(&f)[1].contains("FIXO"));
        assert_eq!(fadt_lines(&f[..50]).len(), 1);
    }

    #[test]
    fn gpio_list_names_the_owner_and_hex_dump_shows_raw_bytes() {
        let mut d = vec![0u8; 20];
        d.extend_from_slice(b"_HID\x0DINT33D3\0_CRS\x11\x30");
        d.extend_from_slice(&gpio_int(0x2a, "\\_SB.GPO0"));
        d.extend_from_slice(b"\x08_HID\x0C\x41\xD0\x0C\x0C");
        d.extend_from_slice(&gpio_int(0x07, "\\_SB.GPO0"));
        let t = Tbl { sig: *b"DSDT", data: &d };
        let l = gpio_list(&t, 4000);
        assert!(l[0].contains("[INT33D3]") && l[0].contains("0x2a"), "{l:?}");
        assert!(l[1].contains("[PNP0C0C]") && l[1].contains("0x7"), "{l:?}");
        let h = hex_dumps(&[Tbl { sig: *b"DSDT", data: &d }], 4000);
        assert!(h.iter().any(|x| x.starts_with("INT33D3 a partir de DSDT+")));
        assert!(h.iter().any(|x| x.contains("5f4849440d494e5433334433")), "hex de _HID INT33D3");
        assert!(h.iter().any(|x| x.starts_with("INT33D3 _CRS em")));
        assert!(h.iter().any(|x| x == "INT344B: nao achado"));
    }
    #[test]
    fn busca_defs_and_hits_work_across_tables() {
        let mut a = vec![0u8; 8];
        a.extend_from_slice(b"_HID\x0DINT33D3\0");
        let mut b = vec![1u8; 4];
        b.push(0x08); b.extend_from_slice(b"SBRG\x0c\x00\x00\x00\xfd");
        b.extend_from_slice(b"_HID\x0DINT33D3\0");
        let ts = [Tbl { sig: *b"DSDT", data: &a }, Tbl { sig: *b"SSDT", data: &b }];
        let r = busca(&ts, &["INT33D3", "ZZZZ999"], 4, 500);
        assert!(r[0].starts_with("INT33D3 (2): DSDT+") && r[0].contains("SSDT+"), "{r:?}");
        assert_eq!(r[1], "ZZZZ999: nenhum");
        let d = defs_hex(&ts, &["SBRG", "NOPE"], 16, 2, 500);
        assert!(d[0].starts_with("SBRG SSDT+5: ") && d[0].contains("0c000000fd"), "{d:?}");
        assert_eq!(d[1], "NOPE: sem definicao");
        let h = hex_hits(&ts, "INT33D3", 1, 3, 20, 500);
        assert_eq!(h.len(), 1);
        assert!(h[0].starts_with("INT33D3 SSDT+"));
    }
    #[test]
    fn report_is_capped() {
        let big = vec![0u8; 100];
        let t = [Tbl { sig: *b"DSDT", data: &big }];
        let lines = report(&t, 60);
        assert!(lines.last().unwrap().contains("cortado"));
        assert!(lines.iter().map(|l| l.len() + 1).sum::<usize>() < 120);
    }
}
