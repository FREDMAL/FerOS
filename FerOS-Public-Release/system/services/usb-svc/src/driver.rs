//! Driver USB: liga o xHCI (`xhcicore`), enumera hubs e pendrives (armazenamento em massa), monta os sistemas de
//! arquivos (`fatcore`) e atende o `/usb/<nome>`. C22: este é o mesmo código que até a C21 rodava DENTRO da interface;
//! agora roda no `usb-svc`, em processo próprio. Diagnóstico completo em `/downloads/usb.txt`.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::{println, sys};
use xhcicore::driver::{UsbEvent, Xhci};
use xhcicore::hw::Hw;
use xhcicore::msc::Msc;
use fatcore::{Block, Fs, FsError};

const LOG: &str = "/downloads/usb.txt";
const DMA_PAGES: u32 = 256;

struct Dev {
    mmio: sys::MmioRegion,
    dma: u64,
    phys: u64,
}

impl Hw for Dev {
    /// Dentro de uma tarefa de USB a tela continua viva enquanto o driver espera: pode esperar um pendrive lento em vez de cancelá-lo e resetá-lo.
    fn patient(&self) -> bool { true } // C22: processo próprio: esperar um pendrive lento não para a tela
    fn rd(&mut self, off: usize, w: u8) -> u32 {
        match w {
            1 => self.mmio.read8(off).map_or(0xFF, |v| v as u32),
            2 => self.mmio.read16(off).map_or(0xFFFF, |v| v as u32),
            _ => self.mmio.read32(off).unwrap_or(0xFFFF_FFFF),
        }
    }
    fn wr(&mut self, off: usize, w: u8, v: u32) {
        match w {
            1 => { self.mmio.write8(off, v as u8); }
            2 => { self.mmio.write16(off, v as u16); }
            _ => { self.mmio.write32(off, v); }
        }
    }
    fn sleep_ms(&mut self, ms: u32) { sys::sleep_ms(ms as u64); }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
    fn dma_phys(&self) -> u64 { self.phys }
    fn dma_len(&self) -> usize { DMA_PAGES as usize * 4096 }
    fn dma_read(&self, off: usize, out: &mut [u8]) {
        if off.checked_add(out.len()).is_some_and(|e| e <= self.dma_len()) {
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
            for (i, b) in out.iter_mut().enumerate() { *b = unsafe { core::ptr::read_volatile((self.dma + (off + i) as u64) as *const u8) }; }
        }
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        if off.checked_add(data.len()).is_some_and(|e| e <= self.dma_len()) {
            for (i, b) in data.iter().enumerate() { unsafe { core::ptr::write_volatile((self.dma + (off + i) as u64) as *mut u8, *b) }; }
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Volume montado de um pendrive (uma particao com sistema de arquivos reconhecido).
pub struct Vol {
    pub name: String,
    pub fs: alloc::boxed::Box<dyn Fs>,
    pub kind: &'static str,
    pub writable: bool,
}

pub struct Drive {
    pub slot: u8,
    pub msc: Msc,
    pub vols: Vec<Vol>,
    /// Unidade que contém um volume ISO9660 do Live USB: nunca reiniciar automaticamente.
    /// O ISO híbrido do Fer é reconhecido pelo scanner como ISO9660 (ex.: rótulo ISOIMAGE).
    pub boot_protected: bool,
    /// unidade que acabou de falhar com demora: recusa pedidos até este instante (ms) em vez de congelar a tela de novo
    pub bad_until: u64,
}

/// Dispositivo de blocos inteiro (LBAs absolutos) sobre o xHCI + armazenamento em massa.
struct Raw<'a> {
    x: &'a mut Xhci,
    h: &'a mut Dev,
    m: &'a mut Msc,
}
impl Block for Raw<'_> {
    fn block_size(&self) -> u32 { self.m.block_size }
    fn blocks(&self) -> u64 { self.m.blocks }
    fn read(&mut self, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), String> {
        let mut tmp = Vec::new();
        self.m.read(self.x, self.h, lba, count, &mut tmp).map_err(|e| e.text())?;
        out.extend_from_slice(&tmp);
        Ok(())
    }
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), String> { self.m.write(self.x, self.h, lba, data).map_err(|e| e.text()) }
}

/// Uma entrada de diretório para a interface.
pub struct FsEntry { pub name: String, pub dir: bool, pub size: u64 }

struct OpenFile { slot: u8, vol: usize, path: String, pos: u64, write: bool }
/// Identificadores de arquivos abertos em pendrives ficam acima deste valor (os do kernel sao pequenos).
const H_BASE: u64 = 1 << 32;

pub fn is_usb_path(p: &str) -> bool { p == "/usb" || p.starts_with("/usb/") }
fn dos_now() -> (u16, u16) {
    let Some(t) = sys::wall_time() else { return ((2026 - 1980) << 9 | 1 << 5 | 1, 0) };
    let (days, rem) = ((t / 86400) as i64, (t % 86400) as u32);
    // data civil a partir de dias desde 1970 (algoritmo de Howard Hinnant)
    let z = days + 719468; let era = z.div_euclid(146097); let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u16; let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u16; let y = (y + if m <= 2 { 1 } else { 0 }) as i64;
    let yy = (y.clamp(1980, 2107) - 1980) as u16;
    ((yy << 9) | (m << 5) | d, (((rem / 3600) as u16) << 11) | ((((rem / 60) % 60) as u16) << 5) | ((rem % 60) / 2) as u16)
}
fn clean_name(s: &str) -> String {
    let mut o: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else if c == ' ' { '_' } else { '_' }).collect();
    while o.starts_with('.') { o.remove(0); }
    o.truncate(24);
    if o.is_empty() { "Pendrive".into() } else { o }
}

pub struct Usb {
    dev: Option<Dev>,
    xhci: Option<Xhci>,
    pub drives: Vec<Drive>,
    pub status: String,
    head: Vec<String>,
    notes: Vec<String>,
    last_poll: u64,
    files: Vec<Option<OpenFile>>,
    dirty: bool,
    /// Pendrives que nao abriram: (slot, tentativas feitas, quando tentar de novo em ms).
    retries: Vec<(u8, u8, u64)>,
    /// Slots ejetados pelo usuário: não são montados de novo até o dispositivo ser desconectado.
    ejected: Vec<u8>,
    /// resets completos de dispositivo que travou: quantos e quando foi o último (ms)
    resets: u32,
    last_reset: u64,
}

impl Usb {
    pub fn new() -> Usb { Usb { dev: None, xhci: None, drives: Vec::new(), status: "usb: ainda nao iniciado".into(), head: Vec::new(), notes: Vec::new(), last_poll: 0, files: Vec::new(), dirty: false, retries: Vec::new(), ejected: Vec::new(), resets: 0, last_reset: 0 } }

    fn save(&self) {
        let mut t = String::new();
        for l in &self.head { t.push_str(l); t.push('\n'); }
        if let Some(x) = &self.xhci {
            for l in &x.log { t.push_str(l); t.push('\n'); }
            t.push_str("--- dispositivos ---\n");
            for d in &x.devs {
                let parent = d.parent.map(|(hub, port)| format!(" pai slot {} porta {}", hub, port))
                    .unwrap_or_else(|| " ligado direto à raiz".into());
                t.push_str(&format!("slot {}: {:04x}:{:04x} {} porta raiz {} rota {:#x} profundidade {}{}{}{}\\n",
                    d.slot, d.vid, d.pid, d.speed_name(), d.root_port, d.route, d.depth, parent,
                    if d.is_hub { format!(" HUB de {} portas", d.hub_ports) } else { String::new() },
                    if d.storage.is_some() { " ARMAZENAMENTO" } else { "" }));
            }
        }
        for d in &self.drives { for l in &d.msc.log { t.push_str(l); t.push('\n'); } }
        for l in &self.notes { t.push_str(l); t.push('\n'); }
        crate::arq::save_text(LOG, &t);
    }

    fn fail(&mut self, msg: String) -> String {
        self.head.push(format!("resultado: {}", msg));
        self.status = format!("usb: {}", msg);
        self.save();
        self.status.clone()
    }

    pub fn start(&mut self) -> String {
        self.head.push(format!("Fer {} - driver USB (xHCI, hubs e armazenamento em massa; baseado em xhcicore)", env!("CARGO_PKG_VERSION")));
        let need = fer_rt::abi::CAP_PCI | fer_rt::abi::CAP_DMA;
        if sys::caps() & need != need { return self.fail("sem CAP_PCI/CAP_DMA".into()); }
        let mut found = None;
        for &(v, d, name) in &xhcicore::IDS {
            let b = sys::pci_find(v, d, 0);
            if b >= 0 { found = Some((b as u16, v, d, name)); break; }
        }
        let Some((bdf, v, d, name)) = found else { return self.fail("nenhum controlador xHCI (8086:9D2F / 1b36:000d) encontrado".into()) };
        let cls = sys::pci_cfg(bdf, 8) as u32;
        self.head.push(format!("{} - PCI {:02x}:{:02x}.{} id {:04x}:{:04x} classe {:06x} comando {:08x}", name, bdf >> 8, (bdf >> 3) & 31, bdf & 7, v, d, cls >> 8, sys::pci_cfg(bdf, 4) as u32));
        crate::arq::save_text(LOG, &format!("(iniciando o driver USB; se este texto nao mudar, a inicializacao travou)\n{}\n", self.head.join("\n")));
        let prev = sys::pci_wake(bdf);
        self.head.push(format!("pci_wake -> {} (estado de energia anterior; 0x100|n = sem capacidade PM)", prev));
        sys::sleep_ms(15);
        let va = sys::mmio_map(bdf, 0);
        if va < 0 { return self.fail(format!("mmio_map da BAR0 falhou (errno {})", -va)); }
        let len = if v == 0x8086 { 64 * 1024 } else { xhcicore::BAR0_LEN };
        let mmio = unsafe { sys::MmioRegion::new(va as u64, len) };
        let r = sys::pci_busmaster(bdf, true);
        self.head.push(format!("pci_busmaster(ligar) -> {}", r));
        if r < 0 { return self.fail(format!("pci_busmaster recusado (errno {})", -r)); }
        let (dva, phys) = match sys::dma_alloc(DMA_PAGES) { Ok(x) => x, Err(e) => { sys::pci_busmaster(bdf, false); return self.fail(format!("dma_alloc de {} paginas falhou (errno {})", DMA_PAGES, -e)); } };
        self.head.push(format!("DMA: {} paginas em fisico {:#x}", DMA_PAGES, phys));
        let mut dev = Dev { mmio, dma: dva, phys };
        match Xhci::init(&mut dev) {
            Ok(x) => {
                self.status = format!("usb: {}", x.summary());
                self.head.push("resultado: controlador iniciado; hubs e pendrives sao detectados a cada ~200 ms".into());
                self.xhci = Some(x);
                self.dev = Some(dev);
                self.save();
            }
            Err(e) => {
                sys::pci_busmaster(bdf, false);
                return self.fail(e.text());
            }
        }
        self.status.clone()
    }

    /// Chamado a cada volta do laco principal; so trabalha a cada ~200 ms. Devolve `true` se a lista de unidades mudou.
    pub fn update(&mut self, now: u64) -> bool {
        let (Some(dev), Some(x)) = (self.dev.as_mut(), self.xhci.as_mut()) else { return false };
        if now.saturating_sub(self.last_poll) < 200 { return false; }
        self.last_poll = now;
        let mut ev = x.poll(dev);
        // pendrives que nao abriram antes (hub ainda acordando, etc.): tenta de novo, com o dispositivo ainda na lista
        let mut i = 0;
        while i < self.retries.len() {
            let (slot, _, due) = self.retries[i];
            if x.dev(slot).is_none() { self.retries.remove(i); continue; }
            if now >= due && !ev.iter().any(|e| matches!(e, UsbEvent::Storage(s) if *s == slot)) { ev.push(UsbEvent::Storage(slot)); }
            i += 1;
        }
        if ev.is_empty() { return false; }
        let mut changed = false;
        for e in ev {
            match e {
                UsbEvent::Added(s) => {
                    if let Some(d) = x.dev(s) { println!("[usb] dispositivo {:04x}:{:04x} (slot {})", d.vid, d.pid, s); }
                    changed = true;
                }
                UsbEvent::Storage(s) if self.ejected.contains(&s) => {}
                UsbEvent::Removed(s) => {
                    self.ejected.retain(|&e| e != s);
                    if let Some(i) = self.drives.iter().position(|d| d.slot == s) { self.drives.remove(i); self.notes.push(format!("pendrive do slot {} removido", s)); }
                    for f in self.files.iter_mut() { if f.as_ref().is_some_and(|o| o.slot == s) { *f = None; } }
                    println!("[usb] slot {} removido", s);
                    changed = true;
                }
                UsbEvent::Storage(s) => {
                    match Msc::open(x, dev, s) {
                        Ok(mut m) => {
                            let mut sec = Vec::new();
                            match m.read(x, dev, 0, 1, &mut sec) {
                                Ok(()) => {
                                    let sig = sec.len() >= 512 && sec[510] == 0x55 && sec[511] == 0xAA;
                                    let mut t = format!("setor 0: assinatura 55AA={}", sig);
                                    if sig { for p in 0..4 { let o = 446 + 16 * p; let ty = sec[o + 4]; if ty != 0 { t.push_str(&format!("; particao {}: tipo {:02x} inicio {} tamanho {}", p + 1, ty, u32::from_le_bytes(sec[o + 8..o + 12].try_into().unwrap()), u32::from_le_bytes(sec[o + 12..o + 16].try_into().unwrap()))); } } }
                                    if sec.len() >= 520 && &sec[512..520] == b"EFI PART" { t.push_str("; GPT"); }
                                    m.log.push(t);
                                }
                                Err(e) => m.log.push(format!("leitura do setor 0 falhou: {}", e.text())),
                            }
                            self.retries.retain(|r| r.0 != s);
                            println!("[usb] pendrive: {} ({} MiB)", m.label(), m.blocks * m.block_size as u64 >> 20);
                            let mut vols = Vec::new();
                            {
                                let mut raw = Raw { x, h: dev, m: &mut m };
                                let (found, log) = fatcore::part::scan(&mut raw);
                                let mut pending = Vec::new();
                                for l in log { pending.push(l); }
                                for v in found {
                                    pending.push(format!("volume: {} {} \"{}\" a partir do setor {}", v.fs.kind(), if v.fs.writable() { "leitura+escrita" } else { "somente leitura" }, v.fs.label(), v.start));
                                    vols.push(v);
                                }
                                for l in pending { raw.m.log.push(l); }
                            }
                            let mut out = Vec::new();
                            for v in vols {
                                let lbl = v.fs.label();
                                let fallback = m.label();
                                let base = clean_name(if lbl.is_empty() { &fallback } else { &lbl });
                                let mut name = base.clone();
                                let mut n = 2;
                                while self.drives.iter().flat_map(|d| d.vols.iter()).chain(out.iter()).any(|o: &Vol| o.name.eq_ignore_ascii_case(&name)) { name = format!("{}-{}", base, n); n += 1; }
                                let (kind, writable) = (v.fs.kind(), v.fs.writable());
                                out.push(Vol { name, fs: v.fs, kind, writable });
                            }
                            for v in &out { m.log.push(format!("montado em /usb/{} ({}, {})", v.name, v.kind, if v.writable { "leitura+escrita" } else { "somente leitura" })); }
                            if out.is_empty() { m.log.push("nenhum sistema de arquivos reconhecido (FAT12/16/32, exFAT, NTFS, ISO9660)".into()); }
                            // O Live USB híbrido do Fer expõe ISO9660 ("ISOIMAGE") além
                            // da partição auxiliar. Como o caminho de boot pode depender
                            // desse mesmo dispositivo, qualquer mídia com ISO9660 é tratada
                            // conservadoramente como protegida contra reset automático.
                            let boot_protected = out.iter().any(|v| v.kind == "ISO9660"
                                || v.name.eq_ignore_ascii_case("ISOIMAGE"));
                            if boot_protected {
                                m.log.push("proteção: mídia Live/ISO9660; reset automático desabilitado".into());
                            }
                            self.drives.push(Drive { slot: s, msc: m, vols: out, boot_protected, bad_until: 0 });
                            changed = true;
                        }
                        Err(e) => {
                            let tries = self.retries.iter().position(|r| r.0 == s).map(|i| self.retries.remove(i).1).unwrap_or(0) + 1;
                            self.notes.push(format!("slot {}: nao consegui abrir o pendrive (tentativa {}): {}", s, tries, e.text()));
                            println!("[usb] slot {}: {}", s, e.text());
                            if tries < 3 { self.retries.push((s, tries, now + 2000)); }
                        }
                    }
                }
            }
        }
        self.status = format!("usb: {}; {} unidade(s)", x.summary(), self.drives.len());
        self.save();
        changed
    }


    /// Últimas linhas do que o driver diz de cada unidade (tamanho de leitura, tempos esgotados, volumes) e dos avisos: vai para o visor da música.
    pub fn diag_tail(&self) -> Vec<String> {
        let mut v = Vec::new();
        for d in &self.drives {
            let (cap, to) = d.msc.io_info();
            v.push(format!("unidade do slot {}: lê no máximo {} KiB por vez, tempo limite {} ms{}{}",
                d.slot, cap / 1024, to,
                if d.boot_protected { " | LIVE USB PROTEGIDO" } else { "" },
                if sys::time_ms() < d.bad_until { " | RECUSANDO PEDIDOS (falhou há pouco)" } else { "" }));
            let n = d.msc.log.len();
            v.extend(d.msc.log[n.saturating_sub(5)..].iter().cloned());
        }
        v.push(format!("resets completos de porta por travamento: {}", self.resets));
        let n = self.notes.len();
        v.extend(self.notes[n.saturating_sub(4)..].iter().cloned());
        v
    }

    /// **Ejetar com segurança** o pendrive que tem o volume `vol`: fecha os arquivos abertos dele, grava o que faltava (marca de volume limpa),
    /// descarrega o cache do dispositivo, para a unidade e a esquece (só volta quando for desconectada e conectada de novo).
    /// Devolve o nome do pendrive para a mensagem "pode remover"; `Err` diz por que não deu (os dados podem não ter sido gravados: não remova).
    pub fn eject(&mut self, vol: &str) -> Result<String, String> {
        let (Some(dev), Some(x)) = (self.dev.as_mut(), self.xhci.as_mut()) else { return Err("o driver USB não está ativo".into()) };
        let di = self.drives.iter().position(|d| d.vols.iter().any(|v| v.name.eq_ignore_ascii_case(vol))).ok_or_else(|| String::from("esse pendrive já não está na lista"))?;
        let slot = self.drives[di].slot;
        for f in self.files.iter_mut() { if f.as_ref().is_some_and(|o| o.slot == slot) { *f = None; } }
        let d = &mut self.drives[di];
        let label = d.msc.label();
        {
            let Drive { msc, vols, .. } = d;
            for v in vols.iter_mut() {
                let mut raw = Raw { x, h: dev, m: msc };
                if let Err(e) = v.fs.sync(&mut raw) { return Err(format!("não consegui gravar o que faltava em \"{}\" ({:?}); NÃO remova ainda", v.name, e)); }
            }
        }
        d.msc.eject(x, dev).map_err(|e| format!("o pendrive não confirmou ({}); NÃO remova ainda", e.text()))?;
        self.notes.push(format!("pendrive do slot {} ({}) ejetado com segurança", slot, label));
        self.drives.remove(di);
        self.ejected.push(slot);
        self.dirty = false;
        self.save();
        Ok(label)
    }

    /// C17: pendrives para o Instalador: (slot, rótulo, blocos de 512 bytes, é a mídia do modo live).
    pub fn installer_drives(&self) -> Vec<(u8, String, u64, bool)> {
        self.drives.iter().filter(|d| d.msc.block_size == 512).map(|d| (d.slot, d.msc.label(), d.msc.blocks, d.boot_protected)).collect()
    }
    /// C17: o pendrive inteiro como dispositivo de blocos (LBAs absolutos), pelo tempo de `f`.
    pub fn with_block(&mut self, slot: u8, f: &mut dyn FnMut(&mut dyn Block)) -> bool {
        let (Some(dev), Some(x)) = (self.dev.as_mut(), self.xhci.as_mut()) else { return false };
        let Some(d) = self.drives.iter_mut().find(|d| d.slot == slot) else { return false };
        let mut raw = Raw { x, h: dev, m: &mut d.msc };
        f(&mut raw);
        true
    }

    /// Nomes dos volumes montados (`/usb/<nome>`), na ordem de conexao.
    pub fn volume_names(&self) -> Vec<String> { self.drives.iter().flat_map(|d| d.vols.iter().map(|v| v.name.clone())).collect() }

    /// Separa `/usb/NOME/resto` em (indice do drive, indice do volume, `/resto`).
    fn locate(&self, path: &str) -> Result<Option<(usize, usize, String)>, i64> {
        let rest = path.strip_prefix("/usb").ok_or(2i64)?.trim_start_matches('/');
        if rest.is_empty() { return Ok(None); }
        let (name, tail) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "") };
        for (di, d) in self.drives.iter().enumerate() {
            for (vi, v) in d.vols.iter().enumerate() {
                if v.name.eq_ignore_ascii_case(name) { return Ok(Some((di, vi, if tail.is_empty() { "/".into() } else { tail.into() }))); }
            }
        }
        Err(2)
    }

    /// Roda `f` com o sistema de arquivos do volume e o dispositivo de blocos.
    ///
    /// Uma falha lenta de I/O pode significar que o xHC perdeu o pendrive. Nesse caso,
    /// `reset_device` remove o slot e enfileira `Removed`; manter o `Drive` antigo até
    /// o próximo poll deixa caminhos/handles apontando para um MSC e um FAT obsoletos.
    /// Retiramos a montagem imediatamente após pedir o reset e invalidamos seus handles.
    fn with_fs<T>(&mut self, di: usize, vi: usize, f: impl FnOnce(&mut dyn Fs, &mut dyn Block) -> Result<T, FsError>) -> Result<T, i64> {
        let (Some(dev), Some(x)) = (self.dev.as_mut(), self.xhci.as_mut()) else { return Err(5) };
        let (slot, result, took, slow_io) = {
            let d = self.drives.get_mut(di).ok_or(2i64)?;
            let t0 = sys::time_ms();
            if t0 < d.bad_until { return Err(5); }
            let slot = d.slot;
            let Drive { msc, vols, bad_until, .. } = d;
            let v = vols.get_mut(vi).ok_or(2i64)?;
            let (dt, tm) = dos_now();
            v.fs.set_clock(dt, tm);
            let mut raw = Raw { x, h: dev, m: msc };
            let raw_result = f(&mut *v.fs, &mut raw);
            let took = sys::time_ms().saturating_sub(t0);
            // Só um erro de transporte/armazenamento (FsError::Io) justifica reset.
            // Erros de nome, diretório, espaço ou metadados não devem derrubar o USB.
            let slow_io = matches!(&raw_result, Err(FsError::Io(_))) && took >= 1500;
            if slow_io { *bad_until = sys::time_ms() + 15_000; }
            let result = raw_result.map_err(|e| {
                println!("[usb] erro de arquivo no slot {} após {} ms: {:?}", slot, took, e);
                e.errno()
            });
            (slot, result, took, slow_io)
        };

        if slow_io {
            let protected = self.drives.iter().find(|d| d.slot == slot).is_some_and(|d| d.boot_protected);
            if protected {
                // Nunca reiniciar automaticamente o dispositivo que contém o Live USB.
                // Mantém a montagem visível e reporta a falha; a recuperação exige ação
                // explícita/reinicialização, evitando derrubar a própria mídia de boot.
                self.notes.push(format!("slot {}: erro de I/O após {} ms; LIVE USB protegido, reset automático bloqueado", slot, took));
            } else {
                self.notes.push(format!("slot {}: erro de I/O após {} ms; unidade marcada para recuperação", slot, took));
                let now = sys::time_ms();
                // Reset somente em tarefa de fundo: não bloquear o loop gráfico.
                if self.resets == 0 || now.saturating_sub(self.last_reset) >= 20_000 {
                    self.last_reset = now;
                    self.resets += 1;
                    let reset = x.reset_device(dev, slot);
                    // reset_device remove o slot antes de tentar a porta. Mesmo se o reset
                    // físico falhar, a montagem antiga não pode continuar sendo usada.
                    self.drives.retain(|d| d.slot != slot);
                    for handle in self.files.iter_mut() {
                        if handle.as_ref().is_some_and(|o| o.slot == slot) { *handle = None; }
                    }
                    match reset {
                        Ok(()) => self.notes.push(format!("slot {}: reset completo solicitado (nº {}); aguardando nova enumeração e montagem", slot, self.resets)),
                        Err(e) => self.notes.push(format!("slot {}: slot descartado; reset da porta falhou: {}", slot, e.text())),
                    }
                }
            }
        }
        result
    }

    pub fn u_list(&mut self, path: &str) -> Result<Vec<FsEntry>, i64> {
        match self.locate(path)? {
            None => Ok(self.volume_names().into_iter().map(|name| FsEntry { name, dir: true, size: 0 }).collect()),
            Some((d, v, p)) => {
                let mut e = self.with_fs(d, v, |fs, b| fs.list(b, &p))?;
                e.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
                e.truncate(256);
                Ok(e.into_iter().map(|e| FsEntry { name: e.name, dir: e.dir, size: e.size }).collect())
            }
        }
    }
    pub fn u_stat(&mut self, path: &str) -> Result<(bool, u64), i64> {
        match self.locate(path)? { None => Ok((true, 0)), Some((d, v, p)) => self.with_fs(d, v, |fs, b| fs.stat(b, &p)) }
    }
    fn open_handle(&mut self, slot: u8, vol: usize, path: String, write: bool) -> u64 {
        let f = OpenFile { slot, vol, path, pos: 0, write };
        if let Some(i) = self.files.iter().position(|o| o.is_none()) { self.files[i] = Some(f); H_BASE + i as u64 } else { self.files.push(Some(f)); H_BASE + self.files.len() as u64 - 1 }
    }
    pub fn u_open_read(&mut self, path: &str) -> Result<u64, i64> {
        let Some((d, v, p)) = self.locate(path)? else { return Err(21) };
        let (dir, _) = self.with_fs(d, v, |fs, b| fs.stat(b, &p))?;
        if dir { return Err(21); }
        let slot = self.drives[d].slot;
        Ok(self.open_handle(slot, v, p, false))
    }
    pub fn u_open_write(&mut self, path: &str) -> Result<u64, i64> {
        let Some((d, v, p)) = self.locate(path)? else { return Err(21) };
        self.with_fs(d, v, |fs, b| fs.create(b, &p))?;
        self.dirty = true;
        let slot = self.drives[d].slot;
        Ok(self.open_handle(slot, v, p, true))
    }
    pub fn u_read(&mut self, h: u64, buf: &mut [u8]) -> Result<usize, i64> {
        let i = (h - H_BASE) as usize;
        let (slot, vol, path, pos) = match self.files.get(i).and_then(|o| o.as_ref()) { Some(o) => (o.slot, o.vol, o.path.clone(), o.pos), None => return Err(9) };
        let d = self.drives.iter().position(|d| d.slot == slot).ok_or(5i64)?;
        let n = self.with_fs(d, vol, |fs, b| fs.read(b, &path, pos, buf))?;
        if let Some(Some(o)) = self.files.get_mut(i) { o.pos += n as u64; }
        Ok(n)
    }
    /// Leitura sem abrir handle e sem posição guardada (o player de música e as miniaturas pedem pedaços de lugares diferentes).
    pub fn u_read_at(&mut self, path: &str, off: u64, buf: &mut [u8]) -> Result<usize, i64> {
        let Some((d, v, p)) = self.locate(path)? else { return Err(21) };
        self.with_fs(d, v, |fs, b| fs.read(b, &p, off, buf))
    }
    pub fn u_write(&mut self, h: u64, buf: &[u8]) -> Result<usize, i64> {
        let i = (h - H_BASE) as usize;
        let (slot, vol, path, pos, w) = match self.files.get(i).and_then(|o| o.as_ref()) { Some(o) => (o.slot, o.vol, o.path.clone(), o.pos, o.write), None => return Err(9) };
        if !w { return Err(9); }
        let d = self.drives.iter().position(|d| d.slot == slot).ok_or(5i64)?;
        let n = self.with_fs(d, vol, |fs, b| fs.write(b, &path, pos, buf))?;
        self.dirty = true;
        if let Some(Some(o)) = self.files.get_mut(i) { o.pos += n as u64; }
        Ok(n)
    }
    pub fn u_close(&mut self, h: u64) {
        let i = (h - H_BASE) as usize;
        if i < self.files.len() { self.files[i] = None; }
    }
    pub fn u_mkdir(&mut self, path: &str) -> Result<(), i64> {
        let Some((d, v, p)) = self.locate(path).or_else(|e| if e == 2 { Ok(None) } else { Err(e) })? else { return Err(30) };
        self.dirty = true;
        self.with_fs(d, v, |fs, b| fs.mkdir(b, &p))
    }
    pub fn u_unlink(&mut self, path: &str) -> Result<(), i64> {
        let Some((d, v, p)) = self.locate(path)? else { return Err(30) };
        self.dirty = true;
        self.with_fs(d, v, |fs, b| fs.unlink(b, &p))
    }
    pub fn u_rmdir(&mut self, path: &str) -> Result<(), i64> {
        let Some((d, v, p)) = self.locate(path)? else { return Err(30) };
        self.dirty = true;
        self.with_fs(d, v, |fs, b| fs.rmdir(b, &p))
    }
    /// Termina a escrita pendente (limpa a marca "volume sujo" dos FATs). Chame quando um trabalho de copia acabar.
    pub fn sync(&mut self) {
        if !self.dirty { return; }
        self.dirty = false;
        for d in 0..self.drives.len() { for v in 0..self.drives[d].vols.len() { let _ = self.with_fs(d, v, |fs, b| fs.sync(b)); } }
    }
}
