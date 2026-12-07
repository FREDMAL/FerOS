//! Toque do Surface Go 1 (ELAN, I2C-HID): acha o painel nos controladores I2C do chipset e lê os relatórios.
//! C22: é o mesmo código que até a C21 rodava DENTRO da interface; agora roda no `input-svc`, em processo próprio.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::sys;
use touchcore::dw::{Bus, Dw};
use touchcore::hid::Pointer;
use touchcore::ihid::Panel;
use touchcore::probe;

/// Controladores I2C0..I2C5 do chipset Sunrise Point-LP (PCI 8086:9D60..9D65), os que o kernel libera.
const DEVICES: [u16; 6] = [0x9D60, 0x9D61, 0x9D62, 0x9D63, 0x9D64, 0x9D65];

struct MmioBus(sys::MmioRegion);
impl Bus for MmioBus {
    fn rd(&mut self, off: usize) -> u32 { self.0.read32(off).unwrap_or(0xFFFF_FFFF) }
    fn wr(&mut self, off: usize, v: u32) { let _ = self.0.write32(off, v); }
    fn sleep_ms(&mut self, ms: u32) { sys::sleep_ms(ms as u64); }
}

pub struct Touch {
    dw: Dw<MmioBus>,
    panel: Panel,
    pub name: String,
}

pub struct Probe {
    pub touch: Option<Touch>,
    pub summary: String,
    pub log: Vec<String>,
}

/// Cadencia de consulta I2C: 50 Hz em repouso e tentativa rapida durante contato.
/// A primeira consulta e imediata; isto nao substitui IRQ/ACPI do painel.
pub fn poll_interval_ms(touch_down: bool) -> u64 { if touch_down { 8 } else { 20 } }

/// Procura o painel de toque. Demora (varredura de enderecos), entao roda uma vez, antes do laco principal.
pub fn init() -> Probe {
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — diagnostico do toque (Surface Go 1: painel ELAN por I2C-HID; sem ACPI, entao varre o barramento)", env!("CARGO_PKG_VERSION")));
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { log.push("caps: sem CAP_PCI — o Root Manager nao concedeu acesso a PCI".into()); }
    let mut found: Option<Touch> = None;
    let mut seen = 0;
    for (n, &dev) in DEVICES.iter().enumerate() {
        let name = format!("I2C{}", n);
        let bdf = sys::pci_find(0x8086, dev, 0);
        if bdf < 0 { log.push(format!("{}: 8086:{:04X} nao encontrado (errno {})", name, dev, -bdf)); continue; }
        seen += 1;
        let bdf = bdf as u16;
        let (id, cmd, cls, bar0, sub) = (sys::pci_cfg(bdf, 0), sys::pci_cfg(bdf, 4), sys::pci_cfg(bdf, 8), sys::pci_cfg(bdf, 0x10), sys::pci_cfg(bdf, 0x2C));
        log.push(format!("{}: PCI {:02x}:{:02x}.{} id {:08x} cmd/status {:08x} classe {:08x} BAR0 {:08x} subsis {:08x}", name, bdf >> 8, (bdf >> 3) & 31, bdf & 7, id, cmd, cls, bar0, sub));
        if found.is_some() { continue; } // ja achamos; os demais so entram no diagnostico
        let w = sys::pci_wake(bdf);
        log.push(format!("{}: pci_wake -> {}", name, if w < 0 { format!("erro {}", -w) } else if w >= 0x100 { "sem capacidade PM (ok)".into() } else { format!("estava em D{}", w) }));
        sys::sleep_ms(12);
        let va = sys::mmio_map(bdf, 0);
        if va < 0 { log.push(format!("{}: mmio_map falhou (errno {})", name, -va)); continue; }
        // SEGURANCA: o kernel mapeou a BAR0 (4 KiB) em `va`.
        let region = unsafe { sys::MmioRegion::new(va as u64, 4096) };
        let mut dw = Dw::new(MmioBus(region));
        if let Some(panel) = probe::run_controller(&mut dw, &name, &mut log) {
            found = Some(Touch { dw, panel, name: name.clone() });
        }
    }
    let summary = match &found {
        Some(t) => format!("ativa em {} @{:#04x} (VID {:04X} PID {:04X})", t.name, t.panel.addr, t.panel.desc.vendor, t.panel.desc.product),
        None if seen == 0 => "nenhum controlador I2C do chipset encontrado".into(),
        None => format!("painel nao encontrado em {} controlador(es) I2C — veja o diagnostico", seen),
    };
    log.push(format!("resultado: {}", summary));
    // Lista de TODOS os dispositivos PCI (so identificacao): se o toque nao estiver nos I2C acima, isto diz onde procurar.
    log.push("PCI: dispositivos presentes (bdf vendor:device classe):".into());
    let mut line = String::new();
    for i in 0..128u32 {
        let r = sys::pci_enum(i);
        if r < 0 { break; }
        let r = r as u64;
        line.push_str(&format!(" {:02x}:{:02x}.{} {:04x}:{:04x} c{:04x};", (r >> 56) & 0xFF, ((r >> 51) & 31), (r >> 48) & 7, r & 0xFFFF, (r >> 16) & 0xFFFF, (r >> 32) & 0xFFFF));
        if line.len() > 90 { log.push(format!("PCI:{}", core::mem::take(&mut line))); }
    }
    if !line.is_empty() { log.push(format!("PCI:{}", line)); }
    for l in &log { fer_rt::println!("[toque] {}", l); }
    save(&log);
    Probe { touch: found, summary, log }
}

fn save(log: &[String]) {
    let mut text = String::new();
    for l in log { text.push_str(l); text.push('\n'); }
    crate::arq::save_text("/downloads/touch-diagnostico.txt", &text);
}

impl Touch {
    /// Le no maximo um relatorio. `Err` = o barramento morreu (o toque e desligado).
    /// (leituras, relatorios vazios/invalidos, erros de barramento, relatorios entendidos)
    pub fn stats(&self) -> (u32, u32, u32, u32) { (self.panel.polls, self.panel.empty, self.panel.errs, self.panel.tracker.reports) }
    pub fn force_up(&mut self) { self.panel.force_up(); }
    pub fn poll(&mut self) -> Result<Option<Pointer>, ()> { self.panel.poll(&mut self.dw) }
    /// C22.7: consulta leve (só o tamanho do relatório, 2 bytes) para o repouso.
    pub fn probe(&mut self) -> Result<bool, ()> { self.panel.probe(&mut self.dw) }
    /// **Recuperação automática**: reinicializa o controlador I2C e reabre o painel (mesmo endereço; se falhar, varre de novo).
    /// Os contadores do diagnóstico continuam de onde estavam. `log` recebe o passo a passo.
    pub fn recover(&mut self, log: &mut Vec<String>) -> bool {
        match touchcore::probe::reopen(&mut self.dw, &self.name, self.panel.addr, log) {
            Some(mut p) => { p.polls = self.panel.polls; p.empty = self.panel.empty; p.errs = self.panel.errs; self.panel = p; true }
            None => false,
        }
    }
}

