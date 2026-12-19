//! A parte do carregador que não fala com a UEFI (testada no host): `grubenv` e a escolha do slot A/B (as mesmas
//! regras do `grub.cfg` do Instalador), o `boot.cfg` do slot, o ELF do kernel e a informação Multiboot2 que o kernel
//! lê (linha de comando, módulos, framebuffer, ACPI, mapas de memória).
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub const ENV_SIZE: usize = 1024;
pub const ENV_HEADER: &str = "# GRUB Environment Block\n";
/// Boots seguidos sem o FerOS confirmar (a interface no ar) antes de o carregador passar a vez ao GRUB.
pub const MAX_UEFI_FAILS: u32 = 2;

/// `grubenv`: as mesmas variáveis que o GRUB e o FerOS (fer-install::grub::Env) usam.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env { pub vars: Vec<(String, String)> }

impl Env {
    pub fn parse(raw: &[u8]) -> Env {
        let text = core::str::from_utf8(raw).unwrap_or("");
        Env { vars: text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect() }
    }
    pub fn get(&self, k: &str) -> &str { self.vars.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("") }
    pub fn set(&mut self, k: &str, v: &str) {
        if v.is_empty() { self.vars.retain(|(a, _)| a != k); return; }
        match self.vars.iter_mut().find(|(a, _)| a == k) { Some(e) => e.1 = v.into(), None => self.vars.push((k.into(), v.into())) }
    }
    pub fn encode(&self) -> Option<[u8; ENV_SIZE]> {
        let mut s = String::from(ENV_HEADER);
        for (k, v) in &self.vars { s.push_str(k); s.push('='); s.push_str(v); s.push('\n'); }
        if s.len() > ENV_SIZE { return None; }
        let mut out = [b'#'; ENV_SIZE];
        out[..s.len()].copy_from_slice(s.as_bytes());
        Some(out)
    }
    fn slot_var(&self, k: &str) -> Option<char> { match self.get(k) { "A" => Some('A'), "B" => Some('B'), _ => None } }
}

/// O que fazer neste boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Sobe o FerOS do slot, com `mode` (`fer.trial=1` num boot de teste) na linha de comando.
    Boot { slot: char, mode: &'static str },
    /// Passa a vez ao GRUB (o carregador falhou `n` vezes seguidas, ou a pessoa pediu o menu).
    Grub { why: &'static str },
}

/// As regras do `grub.cfg` do Instalador, mais o contador de falhas do próprio carregador (`fer_uefi_fail`, que o
/// FerOS apaga ao confirmar o boot). Muda `env`: o chamador grava antes de subir o kernel.
pub fn plan(env: &mut Env, menu_key: bool) -> Plan {
    if menu_key { return Plan::Grub { why: "tecla apertada: menu do GRUB" }; }
    let fails: u32 = env.get("fer_uefi_fail").parse().unwrap_or(0);
    if fails >= MAX_UEFI_FAILS { return Plan::Grub { why: "o FerOS nao confirmou os ultimos boots por este carregador" }; }
    let slot = if env.get("fer_slot") == "B" { 'B' } else { 'A' };
    let mut boot = slot;
    let mut mode = "";
    if let Some(t) = env.slot_var("fer_try") {
        boot = t;
        mode = "fer.trial=1";
        env.set("fer_trying", if t == 'A' { "A" } else { "B" });
        env.set("fer_try", "");
    } else if env.slot_var("fer_trying").is_some() {
        let b = env.get("fer_trying").to_string();
        env.set("fer_bad", &b);
        env.set("fer_trying", "");
    }
    env.set("fer_uefi_fail", &(fails + 1).to_string());
    Plan::Boot { slot: boot, mode }
}

/// Um `boot.cfg` de slot: o kernel e os módulos (caminhos com `/`, como o GRUB).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootCfg { pub kernel: String, pub args: String, pub modules: Vec<(String, String)> }

/// Lê o `boot.cfg`, trocando `${fer_mode}` e `${fer_extra}` pelos valores deste boot.
pub fn parse_boot_cfg(text: &str, mode: &str, extra: &str) -> Option<BootCfg> {
    let mut kernel = None;
    let mut modules = Vec::new();
    for l in text.lines().map(str::trim) {
        if let Some(rest) = l.strip_prefix("multiboot2 ") {
            let (path, args) = rest.split_once(' ').unwrap_or((rest, ""));
            let args = args.replace("${fer_mode}", mode).replace("${fer_extra}", extra);
            let args: Vec<&str> = args.split_ascii_whitespace().collect();
            kernel = Some((path.to_string(), args.join(" ")));
        } else if let Some(rest) = l.strip_prefix("module2 ") {
            let (path, name) = rest.split_once(' ').unwrap_or((rest, ""));
            modules.push((path.to_string(), name.trim().to_string()));
        }
    }
    let (kernel, args) = kernel?;
    Some(BootCfg { kernel, args, modules })
}

/// `/feros/A/x.nximg` -> `\feros\A\x.nximg` em UCS-2, terminado em zero.
pub fn efi_path(p: &str) -> Vec<u16> { p.chars().map(|c| if c == '/' { '\\' } else { c }).map(|c| c as u16).chain(core::iter::once(0)).collect() }

/// Endereço da entrada de 64 bits que o kernel anuncia ("FER64ENT" + u64) nos primeiros 32 KiB.
pub fn entry64(elf: &[u8]) -> Option<u64> {
    let lim = elf.len().min(32 << 10);
    (0..lim.saturating_sub(16)).step_by(8).find(|&i| &elf[i..i + 8] == b"FER64ENT").map(|i| u64::from_le_bytes(elf[i + 8..i + 16].try_into().unwrap()))
}

/// Um segmento carregável do ELF: (físico, deslocamento no arquivo, bytes no arquivo, bytes na memória).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seg { pub paddr: u64, pub off: u64, pub filesz: u64, pub memsz: u64 }

pub fn elf_segments(elf: &[u8]) -> Option<Vec<Seg>> {
    if elf.len() < 64 || &elf[..4] != b"\x7fELF" || elf[4] != 2 || elf[5] != 1 { return None; }
    let rd16 = |o: usize| u16::from_le_bytes(elf[o..o + 2].try_into().unwrap());
    let rd32 = |o: usize| u32::from_le_bytes(elf[o..o + 4].try_into().unwrap());
    let rd64 = |o: usize| u64::from_le_bytes(elf[o..o + 8].try_into().unwrap());
    if rd16(18) != 0x3E { return None; }
    let (phoff, phent, phnum) = (rd64(32) as usize, rd16(54) as usize, rd16(56) as usize);
    let mut v = Vec::new();
    for i in 0..phnum {
        let o = phoff.checked_add(i * phent)?;
        if o + 56 > elf.len() { return None; }
        if rd32(o) != 1 { continue; }
        let s = Seg { off: rd64(o + 8), paddr: rd64(o + 24), filesz: rd64(o + 32), memsz: rd64(o + 40) };
        if s.filesz > s.memsz || s.off.checked_add(s.filesz)? > elf.len() as u64 { return None; }
        if s.memsz > 0 { v.push(s); }
    }
    (!v.is_empty()).then_some(v)
}

/// Faixa de páginas (início, páginas) que cobre todos os segmentos.
pub fn span(segs: &[Seg]) -> (u64, u64) {
    let lo = segs.iter().map(|s| s.paddr).min().unwrap_or(0) & !0xFFF;
    let hi = segs.iter().map(|s| s.paddr + s.memsz).max().unwrap_or(0).div_ceil(4096) * 4096;
    (lo, (hi - lo) / 4096)
}

/// Um modo de vídeo da GOP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode { pub n: u32, pub w: u32, pub h: u32, pub format: u32 }

/// O modo: os de tela nativa do Surface Go (1800x1200, 1920x1280, a mesma ordem do `gfxmode` do GRUB); senão o
/// atual (o firmware já liga na resolução do painel); só formatos de 32 bits (RGB ou BGR).
pub fn pick_mode(modes: &[Mode], current: u32) -> Option<u32> {
    let ok = |m: &&Mode| m.format <= 1;
    for (w, h) in [(1800, 1200), (1920, 1280)] {
        if let Some(m) = modes.iter().filter(ok).find(|m| m.w == w && m.h == h) { return Some(m.n); }
    }
    if modes.iter().filter(ok).any(|m| m.n == current) { return Some(current); }
    modes.iter().filter(ok).max_by_key(|m| m.w as u64 * m.h as u64).map(|m| m.n)
}

/// Tipo do Multiboot2 para um tipo de memória da UEFI.
pub fn mb2_type(efi: u32) -> u32 {
    match efi {
        1..=4 | 7 => 1, // código/dados do carregador e dos serviços de boot, livre
        9 => 3,         // ACPI recuperável
        10 => 4,        // ACPI NVS
        8 => 5,         // defeituosa
        _ => 2,
    }
}

#[allow(dead_code)]
pub const MB2_MAGIC: u32 = 0x36D7_6289;

/// Informação Multiboot2 montada num buffer fixo (a parte final, os mapas de memória, é escrita depois do último
/// `GetMemoryMap`, sem alocar nada).
pub struct Mbi<'a> { pub buf: &'a mut [u8], pub len: usize }

impl<'a> Mbi<'a> {
    pub fn new(buf: &'a mut [u8]) -> Mbi<'a> { buf[..8].fill(0); Mbi { buf, len: 8 } }
    fn tag(&mut self, kind: u32, body: &[u8]) -> Option<()> {
        let size = 8 + body.len();
        let end = self.len + size.div_ceil(8) * 8;
        if end > self.buf.len() { return None; }
        let b = &mut self.buf[self.len..end];
        b.fill(0);
        b[0..4].copy_from_slice(&kind.to_le_bytes());
        b[4..8].copy_from_slice(&(size as u32).to_le_bytes());
        b[8..8 + body.len()].copy_from_slice(body);
        self.len = end;
        Some(())
    }
    pub fn cmdline(&mut self, s: &str) -> Option<()> { let mut b = Vec::from(s.as_bytes()); b.push(0); self.tag(1, &b) }
    pub fn loader_name(&mut self, s: &str) -> Option<()> { let mut b = Vec::from(s.as_bytes()); b.push(0); self.tag(2, &b) }
    pub fn module(&mut self, start: u32, end: u32, name: &str) -> Option<()> {
        let mut b = Vec::new();
        b.extend_from_slice(&start.to_le_bytes());
        b.extend_from_slice(&end.to_le_bytes());
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        self.tag(3, &b)
    }
    /// Framebuffer RGB direto de 32 bits; `bgr` = formato da GOP 1 (azul no byte 0).
    pub fn framebuffer(&mut self, addr: u64, pitch: u32, w: u32, h: u32, bgr: bool) -> Option<()> {
        let mut b = Vec::new();
        b.extend_from_slice(&addr.to_le_bytes());
        b.extend_from_slice(&pitch.to_le_bytes());
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&[32, 1, 0, 0]);
        let (r, g, bl) = if bgr { (16u8, 8u8, 0u8) } else { (0, 8, 16) };
        b.extend_from_slice(&[r, 8, g, 8, bl, 8]);
        self.tag(8, &b)
    }
    pub fn acpi(&mut self, rsdp: &[u8]) -> Option<()> { self.tag(if rsdp.len() > 20 { 15 } else { 14 }, rsdp) }
    pub fn efi64(&mut self, systab: u64) -> Option<()> { self.tag(12, &systab.to_le_bytes()) }
    /// Os dois mapas (Multiboot2, com faixas vizinhas do mesmo tipo juntas, e o EFI cru) e a tag final.
    pub fn finish(&mut self, efi_map: &[u8], desc_size: usize, desc_version: u32) -> Option<()> {
        // mapa Multiboot2: escrito direto no buffer (sem Vec: depois do último GetMemoryMap nada pode alocar)
        let start = self.len;
        let hdr = start + 16;
        if hdr > self.buf.len() { return None; }
        let mut w = hdr;
        let mut last: Option<(u64, u64, u32)> = None;
        let flush = |buf: &mut [u8], w: &mut usize, e: (u64, u64, u32)| -> Option<()> {
            if *w + 24 > buf.len() { return None; }
            buf[*w..*w + 8].copy_from_slice(&e.0.to_le_bytes());
            buf[*w + 8..*w + 16].copy_from_slice(&e.1.to_le_bytes());
            buf[*w + 16..*w + 20].copy_from_slice(&e.2.to_le_bytes());
            buf[*w + 20..*w + 24].fill(0);
            *w += 24;
            Some(())
        };
        for d in efi_map.chunks_exact(desc_size.max(40)) {
            let ty = u32::from_le_bytes(d[0..4].try_into().unwrap());
            let base = u64::from_le_bytes(d[8..16].try_into().unwrap());
            let len = u64::from_le_bytes(d[24..32].try_into().unwrap()).saturating_mul(4096);
            let t = mb2_type(ty);
            match last {
                Some((b, l, lt)) if lt == t && b + l == base => last = Some((b, l + len, t)),
                Some(e) => { flush(self.buf, &mut w, e)?; last = Some((base, len, t)); }
                None => last = Some((base, len, t)),
            }
        }
        if let Some(e) = last { flush(self.buf, &mut w, e)?; }
        let size = (w - start) as u32;
        self.buf[start..start + 4].copy_from_slice(&6u32.to_le_bytes());
        self.buf[start + 4..start + 8].copy_from_slice(&size.to_le_bytes());
        self.buf[start + 8..start + 12].copy_from_slice(&24u32.to_le_bytes());
        self.buf[start + 12..start + 16].fill(0);
        self.len = w.div_ceil(8) * 8;
        // mapa EFI (tag 17): tamanho e versão do descritor + descritores
        let start = self.len;
        let size = 16 + efi_map.len();
        let end = start + size.div_ceil(8) * 8;
        if end + 8 > self.buf.len() { return None; }
        self.buf[start..start + 4].copy_from_slice(&17u32.to_le_bytes());
        self.buf[start + 4..start + 8].copy_from_slice(&(size as u32).to_le_bytes());
        self.buf[start + 8..start + 12].copy_from_slice(&(desc_size as u32).to_le_bytes());
        self.buf[start + 12..start + 16].copy_from_slice(&desc_version.to_le_bytes());
        self.buf[start + 16..start + 16 + efi_map.len()].copy_from_slice(efi_map);
        self.buf[start + 16 + efi_map.len()..end].fill(0);
        self.len = end;
        // tag final e cabeçalho
        self.buf[self.len..self.len + 8].copy_from_slice(&[0, 0, 0, 0, 8, 0, 0, 0]);
        self.len += 8;
        let total = self.len as u32;
        self.buf[0..4].copy_from_slice(&total.to_le_bytes());
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn env(s: &str) -> Env { Env::parse(s.as_bytes()) }

    #[test]
    fn slots_como_o_grub() {
        // boot normal: slot padrão, conta uma tentativa do carregador
        let mut e = env("fer_slot=B\n");
        assert_eq!(plan(&mut e, false), Plan::Boot { slot: 'B', mode: "" });
        assert_eq!(e.get("fer_uefi_fail"), "1");
        // versão nova: tenta uma vez
        let mut e = env("fer_slot=A\nfer_try=B\n");
        assert_eq!(plan(&mut e, false), Plan::Boot { slot: 'B', mode: "fer.trial=1" });
        assert_eq!((e.get("fer_try"), e.get("fer_trying")), ("", "B"));
        // o teste não confirmou: quarentena e volta para o A
        assert_eq!(plan(&mut e, false), Plan::Boot { slot: 'A', mode: "" });
        assert_eq!((e.get("fer_bad"), e.get("fer_trying")), ("B", ""));
        // duas falhas do próprio carregador seguidas: GRUB
        assert!(matches!(plan(&mut e, false), Plan::Grub { .. }));
        let mut e = env("fer_slot=A\n");
        assert!(matches!(plan(&mut e, true), Plan::Grub { .. }), "tecla: menu do GRUB");
    }

    #[test]
    fn grubenv_ida_e_volta() {
        let mut e = env("# GRUB Environment Block\nfer_slot=A\ntimeout=0\n####");
        e.set("fer_uefi_fail", "1");
        let b = e.encode().unwrap();
        assert_eq!(b.len(), 1024);
        assert!(b.starts_with(b"# GRUB Environment Block\nfer_slot=A\ntimeout=0\nfer_uefi_fail=1\n#"));
        assert_eq!(Env::parse(&b), e);
    }

    #[test]
    fn boot_cfg_do_slot() {
        let t = "# FerOS 0.25.0 (build 1) no slot A\nmultiboot2 /feros/A/feros-x86_64.elf fer.slot=A ${fer_mode} ${fer_extra}\nmodule2 /feros/A/disk.nximg disk\nmodule2 /feros/A/gui.nximg gui\nboot\n";
        let c = parse_boot_cfg(t, "", "fer.selftest=0").unwrap();
        assert_eq!(c.kernel, "/feros/A/feros-x86_64.elf");
        assert_eq!(c.args, "fer.slot=A fer.selftest=0");
        assert_eq!(c.modules, vec![("/feros/A/disk.nximg".into(), "disk".into()), ("/feros/A/gui.nximg".into(), "gui".into())]);
        let c = parse_boot_cfg(t, "fer.trial=1", "fer.selftest=0").unwrap();
        assert_eq!(c.args, "fer.slot=A fer.trial=1 fer.selftest=0");
        assert_eq!(efi_path("/feros/A/x"), "\\feros\\A\\x\0".encode_utf16().collect::<Vec<_>>());
        assert!(parse_boot_cfg("boot\n", "", "").is_none());
    }

    #[test]
    fn modo_de_video() {
        let m = |n, w, h, f| Mode { n, w, h, format: f };
        assert_eq!(pick_mode(&[m(0, 800, 600, 1), m(1, 1800, 1200, 1), m(2, 1920, 1280, 1)], 0), Some(1));
        assert_eq!(pick_mode(&[m(0, 800, 600, 1), m(1, 1280, 800, 1)], 1), Some(1), "o atual (nativo do painel)");
        assert_eq!(pick_mode(&[m(0, 1800, 1200, 3), m(1, 1024, 768, 0)], 0), Some(1), "so blt: nao serve");
    }

    #[test]
    fn elf_e_entrada_de_64_bits() {
        let mut e = vec![0u8; 8192];
        e[..4].copy_from_slice(b"\x7fELF"); e[4] = 2; e[5] = 1; e[18] = 0x3E;
        e[32..40].copy_from_slice(&64u64.to_le_bytes()); e[54] = 56; e[56] = 2;
        let ph = |e: &mut Vec<u8>, o: usize, paddr: u64, off: u64, fs: u64, ms: u64| {
            e[o..o + 4].copy_from_slice(&1u32.to_le_bytes());
            e[o + 8..o + 16].copy_from_slice(&off.to_le_bytes());
            e[o + 24..o + 32].copy_from_slice(&paddr.to_le_bytes());
            e[o + 32..o + 40].copy_from_slice(&fs.to_le_bytes());
            e[o + 40..o + 48].copy_from_slice(&ms.to_le_bytes());
        };
        ph(&mut e, 64, 0x100000, 0x1000, 0x800, 0x800);
        ph(&mut e, 120, 0x101000, 0x1800, 0x100, 0x3000);
        e[4144..4152].copy_from_slice(b"FER64ENT"); e[4152..4160].copy_from_slice(&0x1010b8u64.to_le_bytes());
        let s = elf_segments(&e).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(span(&s), (0x100000, 4));
        assert_eq!(entry64(&e), Some(0x1010b8));
        assert!(entry64(&e[..4000]).is_none(), "kernel antigo sem a marca: o carregador passa ao GRUB");
    }

    #[test]
    fn info_multiboot2_que_o_kernel_le() {
        let mut buf = vec![0u8; 8192];
        let mut m = Mbi::new(&mut buf);
        m.cmdline("fer.slot=A fer.boot=uefi").unwrap();
        m.module(0x200000, 0x300000, "gui").unwrap();
        m.framebuffer(0x8000_0000, 7200, 1800, 1200, true).unwrap();
        let mut rsdp = vec![0u8; 36]; rsdp[..8].copy_from_slice(b"RSD PTR ");
        m.acpi(&rsdp).unwrap();
        m.efi64(0x7F00_0000).unwrap();
        // mapa EFI: livre 0..640K, livre 1M..(dados do carregador, vizinho, junta), reservado
        let mut map = vec![0u8; 48 * 3];
        let d = |map: &mut Vec<u8>, i: usize, ty: u32, base: u64, pages: u64| {
            map[i * 48..i * 48 + 4].copy_from_slice(&ty.to_le_bytes());
            map[i * 48 + 8..i * 48 + 16].copy_from_slice(&base.to_le_bytes());
            map[i * 48 + 24..i * 48 + 32].copy_from_slice(&pages.to_le_bytes());
        };
        d(&mut map, 0, 7, 0x100000, 256); d(&mut map, 1, 2, 0x200000, 256); d(&mut map, 2, 0, 0x300000, 16);
        m.finish(&map, 48, 1).unwrap();
        let len = m.len;
        let total = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
        assert_eq!(total, len);
        // percorre as tags como o kernel
        let mut kinds = Vec::new();
        let mut o = 8;
        while o < total {
            let k = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
            let sz = u32::from_le_bytes(buf[o + 4..o + 8].try_into().unwrap()) as usize;
            kinds.push(k);
            if k == 6 {
                let n = (sz - 16) / 24;
                assert_eq!(n, 2, "livre + carregador vizinhos viraram uma faixa");
                assert_eq!(u64::from_le_bytes(buf[o + 24..o + 32].try_into().unwrap()), 0x200000);
            }
            if k == 8 { assert_eq!(&buf[o + 28..o + 32], &[32, 1, 0, 0]); assert_eq!(buf[o + 32], 16, "vermelho no bit 16 (BGR)"); }
            if k == 0 { break; }
            o += sz.div_ceil(8) * 8;
        }
        assert_eq!(kinds, vec![1, 3, 8, 15, 12, 6, 17, 0]);
    }
}
