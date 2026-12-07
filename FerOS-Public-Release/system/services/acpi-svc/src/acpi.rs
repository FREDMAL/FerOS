//! Diagnostico ACPI SO LEITURA (botoes de energia/volume e controlador de GPIO). Roda uma vez no boot e grava
//! `/downloads/acpi-diagnostico.txt`, `acpi-gpio.txt`, `acpi-hex.txt`, `acpi-busca.txt` e `acpi-outras.txt` (no maximo ~1900 bytes: o ramfs limita cada arquivo a 2 KiB). Nao escreve em nada de hardware.
use alloc::{format, string::String, vec::Vec};
use fer_rt::sys;

const MAX_TABLE: usize = 2 << 20;

pub fn probe() {
    let mut raw: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut note = String::new();
    for i in 0..64u32 {
        let r = sys::acpi_list(i);
        if r < 0 {
            if i == 0 { note = format!("sem tabelas ACPI para ler (errno {})", -r); }
            break;
        }
        let (sig, len) = ((r as u64 & 0xFFFF_FFFF) as u32, (r as u64 >> 32) as usize);
        let mut data = Vec::new();
        if len <= MAX_TABLE {
            let mut off = 0usize;
            let mut buf = [0u8; 4096];
            while off < len {
                let n = sys::acpi_read(i, off as u32, &mut buf);
                if n <= 0 { break; }
                data.extend_from_slice(&buf[..n as usize]);
                off += n as usize;
            }
        }
        raw.push((sig.to_le_bytes(), data));
    }
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("Fer {} — diagnostico ACPI (so leitura)", env!("CARGO_PKG_VERSION")));
    if !note.is_empty() { lines.push(note); }
    let tables: Vec<acpicore::Tbl> = raw.iter().map(|(s, d)| acpicore::Tbl { sig: *s, data: d }).collect();
    if !tables.is_empty() { lines.extend(acpicore::report(&tables, 1800)); }
    let mut text = String::new();
    for l in &lines { fer_rt::println!("[acpi] {}", l); text.push_str(l); text.push('\n'); }
    crate::arq::save_text("/downloads/acpi-diagnostico.txt", &text);
    // 2o e 3o arquivos (o ramfs limita cada um a 2 KiB): todos os descritores GPIO do DSDT e bytes crus ao redor dos dispositivos de botao
    // etapa 1c: onde os dispositivos de botao aparecem em TODAS as tabelas, a definicao do endereco base do P2SB e as outras ocorrencias
    if !tables.is_empty() {
        let mut b = String::from("busca em todas as tabelas: id (total): tabela+offset\n");
        for l in acpicore::busca(&tables, &["INT33D3", "PNP0C0C", "PNP0C0E", "INT33D5", "INT33D6", "MSHW0040", "INT344B", "INT3472", "PNP0C09"], 6, 900) { b.push_str(&l); b.push('\n'); }
        b.push_str("definicoes (hex a partir de 3 bytes antes):\n");
        for l in acpicore::defs_hex(&tables, &["SBRG", "SBRB", "SPBA", "P2SB", "ECOK"], 40, 1, 900) { b.push_str(&l); b.push('\n'); }
        crate::arq::save_text("/downloads/acpi-busca.txt", &b);
        let mut o = String::from("outras ocorrencias (hex)\n");
        for id in ["INT33D3", "PNP0C0E"] { for l in acpicore::hex_hits(&tables, id, 1, 3, 96, 900) { o.push_str(&l); o.push('\n'); } }
        crate::arq::save_text("/downloads/acpi-outras.txt", &o);
    }
    // etapa 2: interpretador de AML em SANDBOX (nenhum acesso a hardware): lista de dispositivos e detalhes dos botoes/GPIO/EC
    if let Some(d) = tables.iter().find(|t| &t.sig == b"DSDT") {
        let mut order: Vec<&[u8]> = alloc::vec![d.data];
        for t in tables.iter().filter(|t| &t.sig == b"SSDT" || &t.sig == b"PSDT") { order.push(t.data); }
        let rep = amlcore::diagnose(&order, Some(mem_read));
        for l in rep.aml.iter().chain(rep.dev.iter()) { fer_rt::println!("[aml] {}", l); }
        for (i, text) in chunk_lines(&rep.aml, 1900).iter().take(2).enumerate() { crate::arq::save_text(&format!("/downloads/aml-{}.txt", i + 1), text); }
        for (i, text) in chunk_lines(&rep.dev, 1900).iter().take(4).enumerate() { crate::arq::save_text(&format!("/downloads/aml-dev{}.txt", i + 1), text); }
    }
    if let Some(d) = tables.iter().find(|t| &t.sig == b"DSDT") {
        let mut g = String::from("descritores GPIO do DSDT: offset [dispositivo antes] tipo pino(s) em controlador\n");
        for l in acpicore::gpio_list(d, 1800) { g.push_str(&l); g.push('\n'); }
        crate::arq::save_text("/downloads/acpi-gpio.txt", &g);
        let mut h = String::from("bytes crus do DSDT (hex)\n");
        for l in acpicore::hex_dumps(&tables, 1850) { h.push_str(&l); h.push('\n'); }
        crate::arq::save_text("/downloads/acpi-hex.txt", &h);
    }
    // C3.81: inventario GPIO read-only em TODAS as tabelas AML. GpioInt e apenas candidato;
    // sem correlacao comprovada com o ELAN e sem habilitar SCI/GPE/GPIO/IRQ ou escrever em MMIO.
    let mut gpio_audit = String::from("Fer C3.81 — auditoria GPIO/ACPI do touchscreen\nMODO: SOMENTE LEITURA; nenhuma IRQ/SCI/GPE/GPIO habilitada; nenhum registrador escrito.\nAlvo: ELAN I2C-HID VID 04F3 PID 261A.\n");
    let mut gpio_total = 0usize;
    let mut gpio_int = 0usize;
    for t in tables.iter().filter(|t| &t.sig == b"DSDT" || &t.sig == b"SSDT" || &t.sig == b"PSDT") {
        let entries = acpicore::gpio_list(t, 1200);
        let mut found = false;
        for entry in entries {
            if entry.contains("nenhum descritor GPIO valido") { continue; }
            found = true;
            gpio_total += 1;
            if entry.contains("GpioInt") { gpio_int += 1; }
            let line = format!("{}: {}\n", acpicore::sig_str(&t.sig), entry);
            if gpio_audit.len() + line.len() < 1750 { gpio_audit.push_str(&line); }
        }
        if !found { let line = format!("{}: nenhum descritor GPIO valido encontrado pela varredura estrutural\n", acpicore::sig_str(&t.sig)); if gpio_audit.len() + line.len() < 1750 { gpio_audit.push_str(&line); } }
    }
    gpio_audit.push_str(&format!("RESUMO_C381: descritores={} candidatos_GpioInt={}\n", gpio_total, gpio_int));
    gpio_audit.push_str("DECISAO: manter polling C3.80; requer confirmar controlador, pino, polaridade, trigger, roteamento ACPI e correlacao com dispositivo ELAN antes de qualquer ativacao.\n");
    crate::arq::save_text("/downloads/acpi-gpio-c381.txt", &gpio_audit);
}

/// Junta linhas em blocos de ate `max` bytes (o ramfs limita cada arquivo a 2 KiB).
fn chunk_lines(lines: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for l in lines {
        if !cur.is_empty() && cur.len() + l.len() + 1 > max { out.push(core::mem::take(&mut cur)); }
        cur.push_str(l); cur.push('\n');
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

/// Leitura REAL (so leitura) de memoria dentro das regioes ACPI que o kernel mapeou (GNVS etc.). `None` fora delas.
fn mem_read(addr: u64, bits: u32) -> Option<u64> {
    let n = (bits / 8).clamp(1, 8) as usize;
    let mut b = [0u8; 8];
    if sys::acpi_mem(addr, &mut b[..n]) < 0 { return None; }
    Some(u64::from_le_bytes(b))
}
