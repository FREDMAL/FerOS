//! Leitura (somente leitura, defensiva) da estrutura de informacao Multiboot2.
//! Puro `core`: testado no host com buffers sinteticos. Nenhum ponteiro e seguido aqui;
//! quem chama entrega um `&[u8]` ja delimitado por `total_size`.

/// Limite de sanidade para o tamanho total declarado pelo bootloader.
pub const MAX_INFO_SIZE: usize = 256 * 1024;
/// Limites de sanidade do framebuffer aceito (4K x 4K, 32 bpp).
pub const MAX_FB_DIM: u32 = 4096;

const TAG_END: u32 = 0;
const TAG_CMDLINE: u32 = 1;
const TAG_MODULE: u32 = 3;
const TAG_MMAP: u32 = 6;
const TAG_FRAMEBUFFER: u32 = 8;
const TAG_ACPI_OLD: u32 = 14;
const TAG_ACPI_NEW: u32 = 15;
const TAG_EFI_MMAP: u32 = 17;
const TAG_EFI_BS: u32 = 18;
/// Ponteiros da tabela de sistema EFI (32 e 64 bits): só existem quando o boot foi por UEFI.
const TAG_EFI32: u32 = 11;
const TAG_EFI64: u32 = 12;

/// Framebuffer linear RGB direto de 32 bpp entregue pelo GRUB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FbInfo {
    pub addr: u64,
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
    pub bpp: u8,
    pub red_pos: u8,
    pub green_pos: u8,
    pub blue_pos: u8,
}

impl FbInfo {
    /// Bytes ocupados pelo buffer (`pitch * height`), arredondado para paginas.
    pub fn size_bytes(&self) -> u64 { self.pitch as u64 * self.height as u64 }
    pub fn pages(&self) -> u64 { self.size_bytes().div_ceil(4096) }
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }
fn u64_at(b: &[u8], o: usize) -> Option<u64> { Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?)) }

/// Percorre as tags e chama `f(tipo, corpo)` (corpo = bytes apos o cabecalho de 8 bytes).
/// Para na tag final ou ao encontrar qualquer inconsistencia (nunca le fora do buffer).
fn for_each_tag<'a>(info: &'a [u8], mut f: impl FnMut(u32, &'a [u8])) {
    let Some(total) = u32_at(info, 0) else { return };
    let total = total as usize;
    if !(16..=MAX_INFO_SIZE).contains(&total) || total > info.len() { return; }
    let mut off = 8usize;
    while off + 8 <= total {
        let (Some(kind), Some(size)) = (u32_at(info, off), u32_at(info, off + 4)) else { return };
        let size = size as usize;
        if kind == TAG_END { return; }
        if size < 8 || off + size > total { return; }
        f(kind, &info[off + 8..off + size]);
        off += size.div_ceil(8) * 8; // tags alinhadas em 8 bytes
    }
}

/// Procura a tag de framebuffer e a valida: 32 bpp, RGB direto, dimensoes razoaveis,
/// `pitch >= width * 4` e endereco alinhado em pagina.
pub fn framebuffer(info: &[u8]) -> Option<FbInfo> {
    let mut out = None;
    for_each_tag(info, |kind, body| {
        if kind != TAG_FRAMEBUFFER || out.is_some() { return; }
        let parse = || -> Option<FbInfo> {
            let addr = u64_at(body, 0)?;
            let (pitch, width, height) = (u32_at(body, 8)?, u32_at(body, 12)?, u32_at(body, 16)?);
            // corpo: addr(8) pitch(4) width(4) height(4) bpp(1) type(1) reserved(2) cores...
            let (bpp, fb_type) = (*body.get(20)?, *body.get(21)?);
            if bpp != 32 || fb_type != 1 { return None; }
            let (red_pos, green_pos, blue_pos) = (*body.get(24)?, *body.get(26)?, *body.get(28)?);
            if width == 0 || height == 0 || width > MAX_FB_DIM || height > MAX_FB_DIM { return None; }
            if (pitch as u64) < width as u64 * 4 || addr % 4096 != 0 || addr == 0 { return None; }
            if addr.checked_add(pitch as u64 * height as u64).is_none() { return None; }
            Some(FbInfo { addr, pitch, width, height, bpp, red_pos, green_pos, blue_pos })
        };
        out = parse();
    });
    out
}

/// `true` se a linha de comando do kernel contem `word` como palavra inteira.
pub fn cmdline_has(info: &[u8], word: &str) -> bool {
    let mut found = false;
    for_each_tag(info, |kind, body| {
        if kind != TAG_CMDLINE { return; }
        let end = body.iter().position(|&c| c == 0).unwrap_or(body.len());
        if let Ok(s) = core::str::from_utf8(&body[..end]) {
            if s.split_ascii_whitespace().any(|w| w == word) { found = true; }
        }
    });
    found
}

/// Um modulo carregado pelo GRUB (`module2`): faixa fisica `[start, end)` e o texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Module<'a> {
    pub start: u32,
    pub end: u32,
    pub name: &'a str,
}

/// Procura o modulo cujo nome (cadeia apos o caminho) e exatamente `name`. Valida
/// `start < end` e tamanho maximo `max_len`; NAO dereferencia o endereco.
pub fn module<'a>(info: &'a [u8], name: &str, max_len: u32) -> Option<Module<'a>> {
    let mut out = None;
    for_each_tag(info, |kind, body| {
        if kind != TAG_MODULE || out.is_some() { return; }
        let (Some(start), Some(end)) = (u32_at(body, 0), u32_at(body, 4)) else { return };
        let text = body.get(8..).unwrap_or(&[]);
        let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
        let Ok(text) = core::str::from_utf8(text) else { return };
        // O GRUB entrega "<caminho> <argumentos>" (a linha do `module2`): o nome e a ULTIMA palavra.
        if text.split_ascii_whitespace().last() == Some(name) && start < end && end - start <= max_len { out = Some(Module { start, end, name: text }); }
    });
    out
}

/// C17: todos os modulos, na ordem do GRUB (o Instalador copia a midia a partir deles).
pub fn for_each_module<'a>(info: &'a [u8], mut f: impl FnMut(Module<'a>)) {
    for_each_tag(info, |kind, body| {
        if kind != TAG_MODULE { return; }
        let (Some(start), Some(end)) = (u32_at(body, 0), u32_at(body, 4)) else { return };
        let text = body.get(8..).unwrap_or(&[]);
        let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
        let Ok(text) = core::str::from_utf8(text) else { return };
        if start < end { f(Module { start, end, name: text }); }
    });
}

/// C22.8: nome do carregador (tag 2: "GRUB 2.x", "FerOS UEFI (C22.8)").
pub fn loader_name(info: &[u8]) -> Option<&str> {
    let mut out = None;
    for_each_tag(info, |kind, body| {
        if kind != 2 || out.is_some() { return; }
        let end = body.iter().position(|&c| c == 0).unwrap_or(body.len());
        out = core::str::from_utf8(&body[..end]).ok();
    });
    out
}

/// C17: a linha de comando inteira do kernel (vazia se o GRUB nao mandou).
pub fn cmdline<'a>(info: &'a [u8]) -> &'a str {
    let mut out: &'a str = "";
    for_each_tag(info, |kind, body| {
        if kind != TAG_CMDLINE || !out.is_empty() { return; }
        let end = body.iter().position(|&c| c == 0).unwrap_or(body.len());
        if let Ok(s) = core::str::from_utf8(&body[..end]) { out = s; }
    });
    out
}

/// Regioes de RAM LIVRE (tipo 1) do mapa de memoria do bootloader, como `(inicio, fim)`. Devolve quantas couberam em `out`.
pub fn ram_regions(info: &[u8], out: &mut [(u64, u64)]) -> usize {
    let mut n = 0;
    for_each_tag(info, |kind, body| {
        if kind != TAG_MMAP { return; }
        let (Some(esize), Some(_ver)) = (u32_at(body, 0), u32_at(body, 4)) else { return };
        let esize = esize as usize;
        if esize < 24 { return; }
        let mut off = 8usize;
        while off + esize <= body.len() && n < out.len() {
            if let (Some(base), Some(len), Some(ty)) = (u64_at(body, off), u64_at(body, off + 8), u32_at(body, off + 16)) {
                if ty == 1 { if let Some(end) = base.checked_add(len) { if len > 0 { out[n] = (base, end); n += 1; } } }
            }
            off += esize;
        }
    });
    n
}

/// RSDP da ACPI, a partir da COPIA que o GRUB coloca nas tags 14 (RSDP v1, 20 bytes) e 15 (RSDP v2, 36 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rsdp { pub revision: u8, pub rsdt: u32, pub xsdt: u64 }

fn sum_ok(b: &[u8]) -> bool { b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) == 0 }

/// Valida (assinatura "RSD PTR " e somas de verificacao) e le a RSDP. Prefere a tag nova (XSDT) e cai na antiga.
pub fn acpi_rsdp(info: &[u8]) -> Option<Rsdp> {
    let mut best: Option<Rsdp> = None;
    for_each_tag(info, |kind, body| {
        if kind != TAG_ACPI_OLD && kind != TAG_ACPI_NEW { return; }
        if body.len() < 20 || &body[..8] != b"RSD PTR " || !sum_ok(&body[..20]) { return; }
        let revision = body[15];
        let Some(rsdt) = u32_at(body, 16) else { return };
        let mut r = Rsdp { revision, rsdt, xsdt: 0 };
        if revision >= 2 {
            let (Some(len), Some(x)) = (u32_at(body, 20), u64_at(body, 24)) else { return };
            let len = len as usize;
            if len < 36 || len > body.len() || !sum_ok(&body[..len]) { return; }
            r.xsdt = x;
        }
        if best.is_none() || r.xsdt != 0 { best = Some(r); }
    });
    best
}

/// C3.84: auditoria somente leitura da tag EFI mmap, incluindo atributos EFI.
/// Nao reclassifica entradas do mapa basico, nem autoriza DMA ou alocacao.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EfiMmapAudit {
    pub tags: u32, pub boot_services_tags: u32, pub descriptor_size: u32,
    pub descriptor_version: u32, pub descriptors: u32, pub trailing_bytes: u32,
    pub malformed_tags: u32, pub intersecting: u32,
    pub first_intersection_type: u32, pub first_intersection_start: u64,
    pub first_intersection_end: u64, pub first_intersection_attributes: u64,
}

/// Compara descritores EFI com uma faixa fisica alvo, sem tocar a faixa.
/// Os offsets seguem EFI_MEMORY_DESCRIPTOR: Type@0, PhysicalStart@8,
/// NumberOfPages@24. DescriptorSize e definido pela tag, nunca presumido.
/// C3.95: extrai todas as faixas EFI que precisam permanecer reservadas.
/// Inclui EfiRuntimeServicesCode/Data (5/6) e qualquer descritor com EFI_MEMORY_RUNTIME.
/// Exige exatamente uma tag EFI mmap; retorna None quando ausente, duplicada,
/// truncada, malformada ou maior que a capacidade (fail-closed para pool automatico).
pub fn efi_runtime_regions(info: &[u8], out: &mut [(u64, u64)]) -> Option<usize> {
    const EFI_MEMORY_RUNTIME: u64 = 1u64 << 63;
    let mut tags = 0usize;
    let mut count = 0usize;
    let mut invalid = false;
    let mut efi_boot = false;
    for_each_tag(info, |kind, body| {
        if matches!(kind, TAG_EFI32 | TAG_EFI64 | TAG_EFI_BS) { efi_boot = true; }
        if kind != TAG_EFI_MMAP { return; }
        tags += 1;
        if tags != 1 || body.len() < 8 { invalid = true; return; }
        let (Some(stride), Some(version)) = (u32_at(body, 0), u32_at(body, 4)) else { invalid = true; return; };
        let stride = stride as usize;
        if stride < 40 || stride > 4096 || version != 1 || (body.len() - 8) % stride != 0 {
            invalid = true; return;
        }
        for desc in body[8..].chunks_exact(stride) {
            let (Some(ty), Some(start), Some(pages), Some(attrs)) =
                (u32_at(desc, 0), u64_at(desc, 8), u64_at(desc, 24), u64_at(desc, 32)) else { invalid = true; return; };
            if ty != 5 && ty != 6 && attrs & EFI_MEMORY_RUNTIME == 0 { continue; }
            let Some(bytes) = pages.checked_mul(4096) else { invalid = true; return; };
            let Some(end) = start.checked_add(bytes) else { invalid = true; return; };
            if bytes == 0 || count >= out.len() { invalid = true; return; }
            out[count] = (start, end);
            count += 1;
        }
    });
    // Boot por BIOS (nenhuma marca de EFI): não há EFI Runtime nenhum para proteger, o pool automático pode seguir.
    // Boot por UEFI sem um único mapa EFI bem formado continua bloqueado (C3.95).
    if !invalid && tags == 0 && !efi_boot { return Some(0); }
    if invalid || tags != 1 { None } else { Some(count) }
}

pub fn efi_mmap_audit(info: &[u8], target_start: u64, target_len: u64) -> EfiMmapAudit {
    let mut a = EfiMmapAudit::default();
    let target_end = target_start.checked_add(target_len);
    for_each_tag(info, |kind, body| {
        if kind == TAG_EFI_BS { a.boot_services_tags = a.boot_services_tags.saturating_add(1); return; }
        if kind != TAG_EFI_MMAP { return; }
        a.tags = a.tags.saturating_add(1);
        let (Some(ds), Some(ver)) = (u32_at(body, 0), u32_at(body, 4)) else {
            a.malformed_tags += 1; return;
        };
        if a.tags == 1 { a.descriptor_size = ds; a.descriptor_version = ver; }
        let stride = ds as usize;
        if stride < 40 || stride > 4096 { a.malformed_tags += 1; return; }
        let payload = &body[8..];
        a.trailing_bytes = a.trailing_bytes.saturating_add((payload.len() % stride) as u32);
        for desc in payload.chunks_exact(stride) {
            a.descriptors = a.descriptors.saturating_add(1);
            let (Some(ty), Some(start), Some(pages), Some(attributes)) =
                (u32_at(desc, 0), u64_at(desc, 8), u64_at(desc, 24), u64_at(desc, 32)) else { a.malformed_tags += 1; continue; };
            let Some(end) = pages.checked_mul(4096).and_then(|bytes| start.checked_add(bytes)) else {
                a.malformed_tags += 1; continue;
            };
            if let Some(te) = target_end {
                if start < te && target_start < end {
                    a.intersecting = a.intersecting.saturating_add(1);
                    if a.intersecting == 1 {
                        a.first_intersection_type = ty;
                        a.first_intersection_start = start;
                        a.first_intersection_end = end;
                        a.first_intersection_attributes = attributes;
                    }
                }
            }
        }
    });
    a
}

/// Metadados da(s) tag(s) Multiboot2 mmap, sem interpretar tipos desconhecidos.
/// `unknown_bytes` e apenas a soma declarada das entradas fora de 1..=5; nao implica
/// que a regiao possa ser lida, mapeada ou alocada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MmapAudit {
    pub tags: usize,
    pub entry_size: u32,
    pub version: u32,
    pub entries: usize,
    pub trailing_bytes: usize,
    pub unknown_entries: usize,
    pub unknown_bytes: u64,
}

/// Audita a estrutura da tag mmap recebida do bootloader. Nao consulta o mapa UEFI
/// bruto, nao segue enderecos fisicos e nao altera o mapa.
pub fn mmap_audit(info: &[u8]) -> Option<MmapAudit> {
    let mut audit = MmapAudit::default();
    for_each_tag(info, |kind, body| {
        if kind != TAG_MMAP || body.len() < 8 { return; }
        audit.tags += 1;
        let (Some(esize), Some(version)) = (u32_at(body, 0), u32_at(body, 4)) else { return; };
        if audit.tags == 1 { audit.entry_size = esize; audit.version = version; }
        let esize = esize as usize;
        if esize < 24 { audit.trailing_bytes = audit.trailing_bytes.saturating_add(body.len().saturating_sub(8)); return; }
        let payload = body.len() - 8;
        let complete = payload / esize;
        audit.trailing_bytes = audit.trailing_bytes.saturating_add(payload % esize);
        audit.entries = audit.entries.saturating_add(complete);
        for off in (8..8 + complete * esize).step_by(esize) {
            let (Some(len), Some(ty)) = (u64_at(body, off + 8), u32_at(body, off + 16)) else { continue; };
            if !(1..=5).contains(&ty) {
                audit.unknown_entries = audit.unknown_entries.saturating_add(1);
                audit.unknown_bytes = audit.unknown_bytes.saturating_add(len);
            }
        }
    });
    (audit.tags > 0).then_some(audit)
}

/// Todas as entradas do mapa de memoria `(inicio, tamanho, tipo)` (so para diagnostico no log do boot).
/// Registro forense de uma entrada com tipo fora do conjunto Multiboot2 conhecido.
/// Preserva somente campos definidos no cabeçalho padrão de 24 bytes; não infere origem UEFI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MmapUnknownEntry { pub index: u32, pub base: u64, pub len: u64, pub kind: u32, pub reserved: u32, pub entry_size: u32 }

/// Copia, sem mapear endereços físicos, os campos brutos das entradas desconhecidas.
pub fn mmap_unknown_entries(info: &[u8], out: &mut [MmapUnknownEntry]) -> usize {
    let mut total_index = 0usize;
    let mut written = 0usize;
    for_each_tag(info, |kind, body| {
        if kind != TAG_MMAP || body.len() < 8 { return; }
        let (Some(esize), Some(_version)) = (u32_at(body, 0), u32_at(body, 4)) else { return; };
        let esize = esize as usize;
        if esize < 24 { return; }
        let complete = body.len().saturating_sub(8) / esize;
        for n in 0..complete {
            let off = 8 + n * esize;
            let (Some(base), Some(len), Some(ty), Some(reserved)) =
                (u64_at(body, off), u64_at(body, off + 8), u32_at(body, off + 16), u32_at(body, off + 20)) else { continue; };
            if !(1..=5).contains(&ty) {
                if written < out.len() {
                    out[written] = MmapUnknownEntry { index: total_index.min(u32::MAX as usize) as u32,
                        base, len, kind: ty, reserved, entry_size: esize.min(u32::MAX as usize) as u32 };
                    written += 1;
                }
            }
            total_index = total_index.saturating_add(1);
        }
    });
    written
}

pub fn mmap_entries(info: &[u8], out: &mut [(u64, u64, u32)]) -> usize {
    let mut n = 0;
    for_each_tag(info, |kind, body| {
        if kind != TAG_MMAP { return; }
        let (Some(esize), Some(_ver)) = (u32_at(body, 0), u32_at(body, 4)) else { return };
        let esize = esize as usize;
        if esize < 24 { return; }
        let mut off = 8usize;
        while off + esize <= body.len() && n < out.len() {
            if let (Some(b), Some(l), Some(t)) = (u64_at(body, off), u64_at(body, off + 8), u32_at(body, off + 16)) { out[n] = (b, l, t); n += 1; }
            off += esize;
        }
    });
    n
}

/// Regioes onde pode haver tabelas ACPI (tipo 3 = reclamavel, 4 = NVS e 2 = reservada: BIOS legado/QEMU deixa as tabelas em memoria
/// reservada), como `(inicio, fim)`. Regioes maiores que 16 MiB (MMCONFIG, VRAM...) nao entram: tabelas ACPI sao pequenas.
pub fn acpi_regions(info: &[u8], out: &mut [(u64, u64)]) -> usize {
    let mut n = 0;
    for_each_tag(info, |kind, body| {
        if kind != TAG_MMAP { return; }
        let (Some(esize), Some(_ver)) = (u32_at(body, 0), u32_at(body, 4)) else { return };
        let esize = esize as usize;
        if esize < 24 { return; }
        let mut off = 8usize;
        while off + esize <= body.len() && n < out.len() {
            if let (Some(base), Some(len), Some(ty)) = (u64_at(body, off), u64_at(body, off + 8), u32_at(body, off + 16)) {
                if (2..=4).contains(&ty) && len > 0 && len <= (16 << 20) { if let Some(end) = base.checked_add(len) { out[n] = (base, end); n += 1; } }
            }
            off += esize;
        }
    });
    n
}

/// Faixas fisicas `[inicio, fim)` de TODOS os modulos (nao as dereferencia). Devolve quantas couberam em `out`.
pub fn module_ranges(info: &[u8], out: &mut [(u64, u64)]) -> usize {
    let mut n = 0;
    for_each_tag(info, |kind, body| {
        if kind != TAG_MODULE || n >= out.len() { return; }
        if let (Some(s), Some(e)) = (u32_at(body, 0), u32_at(body, 4)) { if s < e { out[n] = (s as u64, e as u64); n += 1; } }
    });
    n
}

/// Escolhe a maior faixa de RAM livre de `[1 MiB, limit)` que nao encosta em nenhuma faixa `reserved` (imagem do kernel, modulos,
/// a propria estrutura Multiboot). Devolve `(base alinhada a 4 KiB, quadros)`, com no maximo `max_frames`, ou `None` se
/// sobrar menos de `min_frames`.
pub fn plan_pool(ram: &[(u64, u64)], reserved: &[(u64, u64)], limit: u64, min_frames: usize, max_frames: usize) -> Option<(u64, usize)> {
    const LOW: u64 = 1 << 20;
    const MAX_RESERVED: usize = 128;
    // Nao truncar silenciosamente reservas: perder uma entrada pode colocar o pool
    // sobre memoria EFI Runtime, modulo, kernel ou outra regiao protegida.
    if reserved.len() > MAX_RESERVED || reserved.iter().any(|&(a, b)| a >= b) { return None; }
    let mut best: Option<(u64, u64)> = None; // (base, bytes)
    let mut consider = |a: u64, b: u64| {
        let Some(aligned) = a.checked_add(4095).map(|v| v & !4095) else { return; };
        let end = b & !4095;
        if end > aligned && best.is_none_or(|(_, l)| end - aligned > l) { best = Some((aligned, end - aligned)); }
    };
    for &(rs, re) in ram {
        let (mut cur, end) = (rs.max(LOW), re.min(limit));
        if end <= cur { continue; }
        // Percorre todas as reservas em ordem; sobreposicoes/duplicatas sao unidas
        // pelo avanço monotônico de cur, sem abrir lacunas dentro de uma reserva.
        let mut res: [(u64, u64); MAX_RESERVED] = [(0, 0); MAX_RESERVED];
        let mut k = 0;
        for &(a, b) in reserved {
            if b > cur && a < end { res[k] = (a, b); k += 1; }
        }
        res[..k].sort_unstable();
        for &(a, b) in &res[..k] {
            if a > cur { consider(cur, a); }
            cur = cur.max(b);
        }
        if end > cur { consider(cur, end); }
    }
    let (base, bytes) = best?;
    let frames = ((bytes / 4096) as usize).min(max_frames);
    if frames >= min_frames { Some((base, frames)) } else { None }
}

#[cfg(test)]
mod pool_tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    const MIB: u64 = 1 << 20;

    #[test]
    fn picks_the_largest_gap_between_kernel_modules_and_the_info_block() {
        let ram = [(0, 0x9F000), (MIB, 255 * MIB)];
        // kernel ate 40 MiB, modulos de 40 a 44 MiB, estrutura multiboot em 44 MiB
        let reserved = [(0, 40 * MIB), (40 * MIB, 44 * MIB), (44 * MIB, 44 * MIB + 8192)];
        let (base, n) = plan_pool(&ram, &reserved, 1 << 30, 100, 1 << 20).unwrap();
        assert_eq!(base, 44 * MIB + 8192);
        assert_eq!(n as u64 * 4096, 255 * MIB - (44 * MIB + 8192));
    }

    #[test]
    fn pool_planner_excludes_efi_runtime_services_even_inside_type1_ram() {
        let ram = [(MIB, 64 * MIB)];
        let runtime = [(32 * MIB, 36 * MIB)];
        let (base, frames) = plan_pool(&ram, &runtime, 1 << 30, 1, 1 << 20).unwrap();
        assert_eq!(base, MIB);
        assert_eq!(base + frames as u64 * 4096, 32 * MIB);
        assert!(base + frames as u64 * 4096 <= runtime[0].0);
    }

    #[test]
    fn skips_a_small_gap_before_a_module_and_caps_at_the_limit_and_max() {
        let ram = [(MIB, 2 << 30)];
        let reserved = [(0, 4 * MIB), (10 * MIB, 14 * MIB)]; // buraco de 6 MiB e depois o resto
        let (base, n) = plan_pool(&ram, &reserved, 1 << 30, 100, 1 << 30).unwrap();
        assert_eq!(base, 14 * MIB);
        assert_eq!(base + n as u64 * 4096, 1 << 30, "nao passa de 1 GiB (identidade do kernel)");
        let (_, n) = plan_pool(&ram, &reserved, 1 << 30, 100, 1000).unwrap();
        assert_eq!(n, 1000);
    }

    #[test]
    fn too_little_ram_returns_none_and_unaligned_edges_shrink_inward() {
        assert_eq!(plan_pool(&[(MIB, 8 * MIB)], &[(0, 4 * MIB)], 1 << 30, 4096, 1 << 20), None);
        let (b, n) = plan_pool(&[(MIB + 100, 9 * MIB + 100)], &[], 1 << 30, 1, 1 << 20).unwrap();
        assert_eq!(b % 4096, 0);
        assert!(b >= MIB + 100 && b + n as u64 * 4096 <= 9 * MIB + 100);
    }


    #[test]
    fn rejects_more_reservations_than_the_fixed_scratch_capacity() {
        let ram = [(MIB, 128 * MIB)];
        let reserved = [(0u64, 1u64); 129];
        assert_eq!(plan_pool(&ram, &reserved, 1 << 30, 1, 1 << 20), None);
    }

    #[test]
    fn rejects_empty_or_inverted_reservation_ranges_fail_closed() {
        let ram = [(MIB, 128 * MIB)];
        assert_eq!(plan_pool(&ram, &[(8 * MIB, 8 * MIB)], 1 << 30, 1, 1 << 20), None);
        assert_eq!(plan_pool(&ram, &[(9 * MIB, 8 * MIB)], 1 << 30, 1, 1 << 20), None);
    }

    #[test]
    fn overlapping_and_unsorted_reservations_never_reenter_the_pool() {
        let ram = [(MIB, 64 * MIB)];
        let reserved = [(24 * MIB, 32 * MIB), (16 * MIB, 28 * MIB), (40 * MIB, 44 * MIB)];
        let (base, frames) = plan_pool(&ram, &reserved, 1 << 30, 1, 1 << 20).unwrap();
        let end = base + frames as u64 * 4096;
        assert!(end <= 16 * MIB || base >= 44 * MIB);
        assert!(!(base < 32 * MIB && 16 * MIB < end));
        assert!(!(base < 44 * MIB && 40 * MIB < end));
    }

    #[test]
    fn parses_the_memory_map_and_module_ranges() {
        fn tag(kind: u32, body: &[u8]) -> std::vec::Vec<u8> {
            let mut v = std::vec::Vec::new();
            v.extend_from_slice(&kind.to_le_bytes());
            v.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
            v.extend_from_slice(body);
            while v.len() % 8 != 0 { v.push(0); }
            v
        }
        let mut mm = std::vec::Vec::new();
        mm.extend_from_slice(&24u32.to_le_bytes());
        mm.extend_from_slice(&0u32.to_le_bytes());
        for (b, l, t) in [(0u64, 0x9F000u64, 1u32), (0x9F000, 0x61000, 2), (MIB, 200 * MIB, 1), (300 * MIB, MIB, 3)] {
            mm.extend_from_slice(&b.to_le_bytes()); mm.extend_from_slice(&l.to_le_bytes());
            mm.extend_from_slice(&t.to_le_bytes()); mm.extend_from_slice(&0u32.to_le_bytes());
        }
        let mut m1 = std::vec::Vec::new();
        m1.extend_from_slice(&(10 * MIB as u32).to_le_bytes()); m1.extend_from_slice(&(12 * MIB as u32).to_le_bytes()); m1.extend_from_slice(b"/boot/x gui\0");
        let mut body = tag(TAG_MMAP, &mm);
        body.extend_from_slice(&tag(TAG_MODULE, &m1));
        body.extend_from_slice(&tag(TAG_END, &[]));
        let mut info = std::vec::Vec::new();
        info.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        info.extend_from_slice(&0u32.to_le_bytes());
        info.extend_from_slice(&body);
        let mut r = [(0u64, 0u64); 8];
        let n = ram_regions(&info, &mut r);
        assert_eq!(&r[..n], &[(0, 0x9F000), (MIB, 201 * MIB)], "so tipo 1");
        let mut m = [(0u64, 0u64); 4];
        assert_eq!(module_ranges(&info, &mut m), 1);
        assert_eq!(m[0], (10 * MIB, 12 * MIB));
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}};
    use super::*;
    use std::vec::Vec;

    fn tag(kind: u32, body: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&kind.to_le_bytes());
        v.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        v.extend_from_slice(body);
        while v.len() % 8 != 0 { v.push(0); }
        v
    }
    fn info(tags: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for t in tags { body.extend_from_slice(t); }
        body.extend_from_slice(&tag(TAG_END, &[]));
        let mut v = Vec::new();
        v.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&body);
        v
    }
    fn fb_body(addr: u64, pitch: u32, w: u32, h: u32, bpp: u8, kind: u8) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&addr.to_le_bytes());
        for x in [pitch, w, h] { b.extend_from_slice(&x.to_le_bytes()); }
        b.extend_from_slice(&[bpp, kind, 0, 0]);
        b.extend_from_slice(&[16, 8, 8, 8, 0, 8]); // R@16 G@8 B@0
        b
    }

    #[test]
    fn efi_runtime_code_intersection_preserves_descriptor_attributes() {
        const TARGET: u64 = 0x8bcde000;
        let mut desc = Vec::new();
        desc.extend_from_slice(&5u32.to_le_bytes()); // EfiRuntimeServicesCode
        desc.extend_from_slice(&0u32.to_le_bytes()); // pad
        desc.extend_from_slice(&TARGET.to_le_bytes());
        desc.extend_from_slice(&0u64.to_le_bytes()); // VirtualStart
        desc.extend_from_slice(&(0x200000u64 / 4096).to_le_bytes());
        desc.extend_from_slice(&(1u64 << 63).to_le_bytes()); // EFI_MEMORY_RUNTIME
        let mut body = Vec::new();
        body.extend_from_slice(&40u32.to_le_bytes());
        body.extend_from_slice(&1u32.to_le_bytes());
        body.extend_from_slice(&desc);
        let a = efi_mmap_audit(&info(&[tag(TAG_EFI_MMAP, &body)]), TARGET, 0x200000);
        assert_eq!(a.tags, 1);
        assert_eq!(a.descriptors, 1);
        assert_eq!(a.intersecting, 1);
        assert_eq!(a.first_intersection_type, 5);
        assert_eq!(a.first_intersection_start, TARGET);
        assert_eq!(a.first_intersection_end, TARGET + 0x200000);
        assert_eq!(a.first_intersection_attributes, 1u64 << 63);
    }

    #[test]
    fn efi_runtime_regions_extract_code_data_and_runtime_attribute() {
        let mut desc = Vec::new();
        // RuntimeServicesCode at target; type 6 data; conventional type with runtime attribute.
        for (ty, start, pages, attrs) in [
            (5u32, 0x8bcde000u64, 0x200000u64 / 4096, 1u64 << 63),
            (6u32, 0x90000000u64, 2, 0u64),
            (7u32, 0x91000000u64, 1, 1u64 << 63),
        ] {
            let mut d = vec![0u8; 48];
            d[0..4].copy_from_slice(&ty.to_le_bytes());
            d[8..16].copy_from_slice(&start.to_le_bytes());
            d[24..32].copy_from_slice(&pages.to_le_bytes());
            d[32..40].copy_from_slice(&attrs.to_le_bytes());
            desc.extend_from_slice(&d);
        }
        let mut body = Vec::new();
        body.extend_from_slice(&48u32.to_le_bytes());
        body.extend_from_slice(&1u32.to_le_bytes());
        body.extend_from_slice(&desc);
        let data = info(&[tag(TAG_EFI_MMAP, &body)]);
        let mut out = [(0u64, 0u64); 8];
        let n = efi_runtime_regions(&data, &mut out).unwrap();
        assert_eq!(n, 3);
        assert_eq!(out[0], (0x8bcde000, 0x8bede000));
        assert_eq!(out[1], (0x90000000, 0x90002000));
        assert_eq!(out[2], (0x91000000, 0x91001000));
    }

    #[test]
    fn efi_runtime_regions_fail_closed_without_single_well_formed_tag() {
        let mut out = [(0u64, 0u64); 4];
        assert_eq!(efi_runtime_regions(&info(&[]), &mut out), Some(0), "boot por BIOS: sem EFI, nada a reservar");
        assert_eq!(efi_runtime_regions(&info(&[tag(TAG_EFI64, &[0u8; 8])]), &mut out), None, "UEFI sem mapa: bloqueia");
        let mut body = Vec::new();
        body.extend_from_slice(&48u32.to_le_bytes());
        body.extend_from_slice(&1u32.to_le_bytes());
        let valid = tag(TAG_EFI_MMAP, &body);
        assert_eq!(efi_runtime_regions(&info(&[valid.clone(), valid]), &mut out), None);
    }

    #[test]
    fn parses_a_valid_framebuffer() {
        let i = info(&[tag(1, b"quiet\0"), tag(TAG_FRAMEBUFFER, &fb_body(0xFD00_0000, 4096, 1024, 768, 32, 1))]);
        let fb = framebuffer(&i).unwrap();
        assert_eq!((fb.addr, fb.pitch, fb.width, fb.height, fb.bpp), (0xFD00_0000, 4096, 1024, 768, 32));
        assert_eq!((fb.red_pos, fb.green_pos, fb.blue_pos), (16, 8, 0));
        assert_eq!(fb.pages(), 768);
    }

    #[test]
    fn rejects_unsupported_or_suspicious_framebuffers() {
        let bad = [
            fb_body(0xFD00_0000, 4096, 1024, 768, 16, 1),     // 16 bpp
            fb_body(0xFD00_0000, 4096, 1024, 768, 32, 2),     // modo texto EGA
            fb_body(0xFD00_0000, 4096, 1024, 768, 32, 0),     // indexado
            fb_body(0xFD00_0000, 4000, 1024, 768, 32, 1),     // pitch menor que a linha
            fb_body(0xFD00_0000, 4096, 0, 768, 32, 1),
            fb_body(0xFD00_0000, 4096, 1024, 0, 32, 1),
            fb_body(0xFD00_0000, 4096, 5000, 768, 32, 1),     // gigante
            fb_body(0xFD00_0123, 4096, 1024, 768, 32, 1),     // nao alinhado
            fb_body(0, 4096, 1024, 768, 32, 1),               // endereco nulo
            fb_body(u64::MAX - 4096, 4096, 1024, 768, 32, 1), // overflow de addr+tamanho
        ];
        for (n, b) in bad.iter().enumerate() {
            assert_eq!(framebuffer(&info(&[tag(TAG_FRAMEBUFFER, b)])), None, "caso {n}");
        }
        assert_eq!(framebuffer(&info(&[tag(TAG_FRAMEBUFFER, &fb_body(0xFD00_0000, 4096, 1024, 768, 32, 1)[..20])])), None, "tag truncada");
    }

    #[test]
    fn hostile_headers_never_read_out_of_bounds() {
        let good = info(&[tag(TAG_FRAMEBUFFER, &fb_body(0xFD00_0000, 4096, 1024, 768, 32, 1))]);
        assert!(framebuffer(&good).is_some());
        assert_eq!(framebuffer(&[]), None);
        assert_eq!(framebuffer(&good[..7]), None);
        for cut in 0..good.len() { let _ = framebuffer(&good[..cut]); let _ = cmdline_has(&good[..cut], "x"); }
        let mut lie = good.clone(); lie[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(framebuffer(&lie), None, "total_size maior que o buffer");
        let mut zero_len = good.clone(); zero_len[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(framebuffer(&zero_len), None, "tag de tamanho 0 nao pode causar laco infinito");
        let mut huge_tag = good.clone(); huge_tag[12..16].copy_from_slice(&0x7fff_fff0u32.to_le_bytes());
        assert_eq!(framebuffer(&huge_tag), None);
    }

    #[test]
    fn cmdline_matches_whole_words_only() {
        let i = info(&[tag(TAG_CMDLINE, b"foo fer.selftest=0 bar\0")]);
        assert!(cmdline_has(&i, "fer.selftest=0"));
        assert!(cmdline_has(&i, "foo"));
        assert!(!cmdline_has(&i, "fer.selftest"));
        assert!(!cmdline_has(&i, "selftest=0"));
        assert!(!cmdline_has(&info(&[]), "foo"));
        assert!(!cmdline_has(&info(&[tag(TAG_CMDLINE, &[0xff, 0xfe, 0])]), "foo"), "UTF-8 invalido e ignorado");
    }

    #[test]
    fn finds_module_by_exact_name_and_validates_range() {
        let m = |start: u32, end: u32, name: &[u8]| { let mut b = Vec::new(); b.extend_from_slice(&start.to_le_bytes()); b.extend_from_slice(&end.to_le_bytes()); b.extend_from_slice(name); b.push(0); tag(TAG_MODULE, &b) };
        let i = info(&[m(0x30_0000, 0x30_1000, b"other"), m(0x40_0000, 0x42_0000, b"gui")]);
        let g = module(&i, "gui", 4 << 20).unwrap();
        assert_eq!((g.start, g.end), (0x40_0000, 0x42_0000));
        assert_eq!(module(&i, "gu", 4 << 20), None, "nome inteiro");
        let line = info(&[m(0x40_0000, 0x42_0000, b"/boot/gui.nximg gui")]);
        assert_eq!(module(&line, "gui", 4 << 20).map(|g| g.start), Some(0x40_0000), "linha do module2: caminho + nome");
        assert_eq!(module(&info(&[m(0x40_0000, 0x42_0000, b"/boot/gui.nximg")]), "gui", 4 << 20), None, "o caminho nao conta como nome");
        assert_eq!(module(&info(&[m(0x40_0000, 0x42_0000, b"/boot/x.bin  ")]), "gui", 4 << 20), None);
        assert_eq!(module(&i, "gui", 0x1_0000), None, "grande demais");
        assert_eq!(module(&info(&[m(0x50_0000, 0x50_0000, b"gui")]), "gui", 4 << 20), None, "vazio");
        assert_eq!(module(&info(&[m(0x60_0000, 0x50_0000, b"gui")]), "gui", 4 << 20), None, "invertido");
        assert_eq!(module(&info(&[]), "gui", 4 << 20), None);
    }

    #[test]
    fn acpi_rsdp_is_validated_and_the_new_tag_wins() {
        fn rsdp(rev: u8, rsdt: u32, xsdt: u64, good: bool) -> Vec<u8> {
            let mut b = vec![0u8; if rev >= 2 { 36 } else { 20 }];
            b[..8].copy_from_slice(b"RSD PTR ");
            b[15] = rev;
            b[16..20].copy_from_slice(&rsdt.to_le_bytes());
            let s: u8 = b[..20].iter().fold(0u8, |a, &x| a.wrapping_add(x));
            b[8] = 0u8.wrapping_sub(s);
            if rev >= 2 {
                b[20..24].copy_from_slice(&36u32.to_le_bytes());
                b[24..32].copy_from_slice(&xsdt.to_le_bytes());
                let s: u8 = b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
                b[32] = 0u8.wrapping_sub(s);
            }
            if !good { b[10] ^= 0x55; }
            b
        }
        assert_eq!(acpi_rsdp(&info(&[tag(TAG_ACPI_OLD, &rsdp(0, 0x7000_1000, 0, true))])), Some(Rsdp { revision: 0, rsdt: 0x7000_1000, xsdt: 0 }));
        assert_eq!(acpi_rsdp(&info(&[tag(TAG_ACPI_OLD, &rsdp(0, 0x1000, 0, true)), tag(TAG_ACPI_NEW, &rsdp(2, 0x1000, 0x7000_2000, true))])),
            Some(Rsdp { revision: 2, rsdt: 0x1000, xsdt: 0x7000_2000 }));
        assert_eq!(acpi_rsdp(&info(&[tag(TAG_ACPI_OLD, &rsdp(0, 0x1000, 0, false))])), None, "soma errada");
        assert_eq!(acpi_rsdp(&info(&[tag(TAG_ACPI_NEW, &rsdp(2, 0x1000, 0x2000, false))])), None);
        assert_eq!(acpi_rsdp(&info(&[tag(TAG_ACPI_NEW, b"short")])), None);
        assert_eq!(acpi_rsdp(&info(&[])), None);
    }
    #[test]
    fn mmap_audit_reports_structural_metadata_and_unknown_type_bytes() {
        let mut mm = Vec::new();
        mm.extend_from_slice(&24u32.to_le_bytes());
        mm.extend_from_slice(&0u32.to_le_bytes());
        mm.extend_from_slice(&0x8bcde000u64.to_le_bytes());
        mm.extend_from_slice(&0x200000u64.to_le_bytes());
        mm.extend_from_slice(&20u32.to_le_bytes());
        mm.extend_from_slice(&0u32.to_le_bytes());
        let a = mmap_audit(&info(&[tag(TAG_MMAP, &mm)])).unwrap();
        assert_eq!(a, MmapAudit { tags: 1, entry_size: 24, version: 0, entries: 1,
            trailing_bytes: 0, unknown_entries: 1, unknown_bytes: 0x200000 });
    }

    #[test]
    fn mmap_audit_does_not_hide_multiple_tags_or_residual_payload() {
        let mut first = Vec::new();
        first.extend_from_slice(&32u32.to_le_bytes()); first.extend_from_slice(&0u32.to_le_bytes());
        first.extend_from_slice(&[0u8; 25]); // payload menor que entry_size: todo residual
        let second = { let mut b = Vec::new(); b.extend_from_slice(&24u32.to_le_bytes()); b.extend_from_slice(&0u32.to_le_bytes()); b };
        let a = mmap_audit(&info(&[tag(TAG_MMAP, &first), tag(TAG_MMAP, &second)])).unwrap();
        assert_eq!(a.tags, 2);
        assert_eq!(a.trailing_bytes, 25);
        assert_eq!(a.entries, 0);
    }

    #[test]
    fn unknown_entry_forensics_preserves_index_and_reserved_field() {
        let mut mm = Vec::new();
        mm.extend_from_slice(&24u32.to_le_bytes()); mm.extend_from_slice(&0u32.to_le_bytes());
        for (base, len, kind, reserved) in [(0x1000u64, 0x1000u64, 1u32, 0u32), (0x8bcde000u64, 0x200000u64, 20u32, 0xA5A55A5Au32)] {
            mm.extend_from_slice(&base.to_le_bytes()); mm.extend_from_slice(&len.to_le_bytes());
            mm.extend_from_slice(&kind.to_le_bytes()); mm.extend_from_slice(&reserved.to_le_bytes());
        }
        let mut out = [MmapUnknownEntry::default(); 2];
        let n = mmap_unknown_entries(&info(&[tag(TAG_MMAP, &mm)]), &mut out);
        assert_eq!(n, 1);
        assert_eq!(out[0], MmapUnknownEntry { index: 1, base: 0x8bcde000, len: 0x200000, kind: 20, reserved: 0xA5A55A5A, entry_size: 24 });
    }

    #[test]
    fn unknown_multiboot_memory_types_are_never_returned_as_free_ram() {
        let mut mm = Vec::new();
        mm.extend_from_slice(&24u32.to_le_bytes());
        mm.extend_from_slice(&0u32.to_le_bytes());
        for (base, len, kind) in [
            (0x1000u64, 0x3000u64, 1u32),
            (0x4000u64, 0x200000u64, 20u32),
            (0x204000u64, 0x1000u64, 2u32),
        ] {
            mm.extend_from_slice(&base.to_le_bytes());
            mm.extend_from_slice(&len.to_le_bytes());
            mm.extend_from_slice(&kind.to_le_bytes());
            mm.extend_from_slice(&0u32.to_le_bytes());
        }
        let mut out = [(0u64, 0u64); 8];
        let n = ram_regions(&info(&[tag(TAG_MMAP, &mm)]), &mut out);
        assert_eq!(&out[..n], &[(0x1000, 0x4000)], "tipo 20 não pode entrar na lista de RAM livre");
    }

    #[test]
    fn acpi_regions_lists_reserved_reclaim_and_nvs_but_not_ram_or_huge_regions() {
        let mut mm = Vec::new();
        mm.extend_from_slice(&24u32.to_le_bytes()); mm.extend_from_slice(&0u32.to_le_bytes());
        for (b, l, t) in [(0u64, 0x9f000u64, 1u32), (0x7000_0000, 0x20000, 3), (0x7002_0000, 0x10000, 4), (0x8000_0000, 0x1000, 2), (0x9000_0000, 0x1000_0000, 2)] {
            mm.extend_from_slice(&b.to_le_bytes()); mm.extend_from_slice(&l.to_le_bytes()); mm.extend_from_slice(&t.to_le_bytes()); mm.extend_from_slice(&0u32.to_le_bytes());
        }
        let mut out = [(0u64, 0u64); 8];
        let n = acpi_regions(&info(&[tag(TAG_MMAP, &mm)]), &mut out);
        assert_eq!(&out[..n], &[(0x7000_0000, 0x7002_0000), (0x7002_0000, 0x7003_0000), (0x8000_0000, 0x8000_1000)]);
    }
}
