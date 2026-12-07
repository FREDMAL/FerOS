//! Áudio Intel HD Audio: estágio 1, SOMENTE LEITURA. Acha o controlador, mapeia a BAR0 e lê os registradores globais.
//! A decodificação está em `hdacore` (testada no host). Não reseta, não usa DMA e não toca som.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::sys;

struct Regs(sys::MmioRegion);
impl hdacore::Mmio for Regs {
    fn rd(&mut self, off: usize) -> u32 { self.0.read32(off).unwrap_or(0xFFFF_FFFF) }
}

pub struct Audio {
    pub summary: String,
    pub log: Vec<String>,
}

pub fn probe() -> Audio {
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — diagnostico do audio (Intel HD Audio; ESTAGIO 1, SOMENTE LEITURA: nada e escrito no controlador)", env!("CARGO_PKG_VERSION")));
    let done = |summary: String, mut log: Vec<String>| {
        for l in hdacore::roadmap() { log.push(l); }
        log.push(format!("resultado: {}", summary));
        for l in &log { fer_rt::println!("[audio] {}", l); }
        let mut text = String::new();
        for l in &log { text.push_str(l); text.push('\n'); }
        crate::touch::save_text("/downloads/audio-diagnostico.txt", &text);
        Audio { summary, log }
    };
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { return done("sem CAP_PCI".into(), log); }
    let mut found = None;
    for &(v, d, name) in &hdacore::IDS {
        let b = sys::pci_find(v, d, 0);
        if b >= 0 { found = Some((b as u16, v, d, name)); break; }
    }
    let Some((bdf, v, d, name)) = found else { return done("nenhum controlador HDA conhecido (9D71/9D70/2668/293E) encontrado; no Surface Go o audio pode ser um DSP SST de outro ID".into(), log) };
    let c = |o: u16| sys::pci_cfg(bdf, o) as u32;
    let (cmd, cls, sub) = (c(4), c(8), c(0x2C));
    log.push(format!("{} — PCI {:02x}:{:02x}.{} id {:04x}:{:04x} cmd/status {:08x} classe {:08x} subsis {:08x}", name, bdf >> 8, (bdf >> 3) & 31, bdf & 7, v, d, cmd, cls, sub));
    log.push(format!("classe PCI {:04x} ({})", cls >> 16, match cls >> 16 { 0x0403 => "HD Audio puro", 0x0401 => "multimidia/audio (DSP?)", _ => "outra" }));
    if cmd & 2 == 0 { return done("o controlador esta com a decodificacao de memoria DESLIGADA (cmd bit 1); nao mapeei a BAR0".into(), log); }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { return done(format!("mmio_map da BAR0 falhou (errno {})", -va), log); }
    // SEGURANCA: so leituras.
    let mut regs = Regs(unsafe { sys::MmioRegion::new(va as u64, hdacore::BAR0_LEN) });
    let rep = hdacore::probe(&mut regs);
    for l in rep.lines() { log.push(l); }
    done(rep.summary(), log)
}
