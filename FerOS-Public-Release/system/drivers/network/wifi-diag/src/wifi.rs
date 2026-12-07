//! Wi-Fi Marvell 88W8897 (Surface Go): estágio 1, SOMENTE LEITURA. Acha o chip, mapeia a BAR0 e lê o estado do firmware.
//! A decodificação está em `wificore` (testada no host). Não carrega firmware, não escreve no chip e não liga o rádio.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::sys;

struct Regs(sys::MmioRegion);
impl wificore::Mmio for Regs {
    fn rd(&mut self, off: usize) -> u32 { self.0.read32(off).unwrap_or(0xFFFF_FFFF) }
}

pub struct Wifi {
    pub summary: String,
    pub log: Vec<String>,
}

fn firmware_size() -> Option<usize> {
    for p in wificore::FIRMWARE_PATHS {
        let fd = sys::open(p, fer_rt::abi::O_READ);
        if fd < 0 { continue; }
        let mut n = 0usize;
        let mut buf = [0u8; 4096];
        loop {
            let r = sys::read(fd as u64, &mut buf);
            if r <= 0 { break; }
            n += r as usize;
        }
        sys::close(fd as u64);
        return Some(n);
    }
    None
}

pub fn probe() -> Wifi {
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — diagnostico do Wi-Fi (Marvell 88W8897 11AB:2B38; ESTAGIO 1, SOMENTE LEITURA: nada e escrito no chip)", env!("CARGO_PKG_VERSION")));
    let fw = firmware_size();
    let done = |summary: String, mut log: Vec<String>| {
        for l in wificore::roadmap(fw) { log.push(l); }
        log.push(format!("resultado: {}", summary));
        for l in &log { fer_rt::println!("[wifi] {}", l); }
        let mut text = String::new();
        for l in &log { text.push_str(l); text.push('\n'); }
        crate::touch::save_text("/downloads/wifi-diagnostico.txt", &text);
        Wifi { summary, log }
    };
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { return done("sem CAP_PCI".into(), log); }
    let bdf = sys::pci_find(wificore::VENDOR, wificore::DEVICE, 0);
    if bdf < 0 {
        // Lista TUDO que o kernel enxerga no PCI (so identificacao e classe), para ver se o Wi-Fi esta la com outro ID, atras de outra
        // barra, ou se nao aparece (desligado pelo firmware/ACPI do aparelho).
        log.push("dispositivos PCI visiveis (barras 0..7): bus:dev.fn vendor:device classe".into());
        let mut n = 0;
        for i in 0..256u32 {
            let r = sys::pci_enum(i);
            if r < 0 { break; }
            let r = r as u64;
            log.push(format!("  {:02x}:{:02x}.{} {:04x}:{:04x} classe {:04x}", (r >> 56) & 0xFF, (r >> 51) & 31, (r >> 48) & 7, r & 0xFFFF, (r >> 16) & 0xFFFF, (r >> 32) & 0xFFFF));
            n += 1;
        }
        for i in 0..n {
            let r = sys::pci_enum(i) as u64;
            if (r >> 32) & 0xFFFF == 0x0280 {
                let (v, d) = (r & 0xFFFF, (r >> 16) & 0xFFFF);
                let nome = if (v, d) == (0x168c, 0x003e) { "Qualcomm Atheros QCA6174 (driver ath10k no Linux; NAO e o Marvell)" } else { "desconhecido" };
                log.push(format!("adaptador de rede sem fio (classe 0280) em {:02x}:{:02x}.{}: {:04x}:{:04x} = {}", (r >> 56) & 0xFF, (r >> 51) & 31, (r >> 48) & 7, v, d, nome));
            }
        }
        let marvell = (0..n).any(|i| (sys::pci_enum(i) as u64) & 0xFFFF == 0x11AB);
        log.push(format!("{} dispositivos; algum da Marvell (11AB): {}", n, if marvell { "SIM (ID diferente do esperado)" } else { "NAO" }));
        return done(format!("chip 11AB:2B38 nao encontrado (errno {}); {} dispositivos PCI visiveis, Marvell: {}", -bdf, n, if marvell { "sim, outro ID" } else { "nenhuma" }), log);
    }
    let bdf = bdf as u16;
    let c = |o: u16| sys::pci_cfg(bdf, o) as u32;
    let (id, cmd, cls, bar0, bar0h, bar2, bar2h, sub) = (c(0), c(4), c(8), c(0x10), c(0x14), c(0x18), c(0x1C), c(0x2C));
    log.push(format!("PCI {:02x}:{:02x}.{} id {:08x} cmd/status {:08x} classe {:08x} subsis {:08x}", bdf >> 8, (bdf >> 3) & 31, bdf & 7, id, cmd, cls, sub));
    log.push(format!("comando PCI: {}", wificore::pci_command(cmd)));
    log.push(format!("BAR0 {:08x}:{:08x}  BAR2 {:08x}:{:08x}", bar0h, bar0, bar2h, bar2));
    if cmd & 2 == 0 { return done("o chip esta com a decodificacao de memoria DESLIGADA (cmd bit 1); nao mapeei a BAR0".into(), log); }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { return done(format!("mmio_map da BAR0 falhou (errno {})", -va), log); }
    // SEGURANCA: o kernel mapeou a BAR0 em `va`; so ha leituras.
    let mut regs = Regs(unsafe { sys::MmioRegion::new(va as u64, wificore::BAR0_LEN) });
    let rep = wificore::probe(&mut regs);
    for l in rep.lines() { log.push(l); }
    done(rep.summary(), log)
}

/// ETAPA 5a (EXPERIMENTAL, so com opt-in): liga o bus-master do chip por um instante, SEM escrever em nenhum registrador do
/// chip e SEM enviar firmware. So roda se existir `/downloads/wifi-dma.cfg` (crie o arquivo de proposito). Passos:
/// 1) le os registradores; 2) aloca 1 pagina contigua de DMA e confere escrita/leitura pela CPU; 3) liga o bus-master;
/// 4) le de novo e compara; 5) DESLIGA o bus-master. Tudo vai para `/downloads/wifi-dma-diagnostico.txt`.
pub fn dma_step() {
    let fd = sys::open("/downloads/wifi-dma.cfg", fer_rt::abi::O_READ);
    if fd < 0 { return; }
    sys::close(fd as u64);
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — Wi-Fi etapa 5a (bus-master ligado por instantes; NENHUM registrador do chip e escrito; sem firmware)", env!("CARGO_PKG_VERSION")));
    let finish = |log: Vec<String>| {
        let mut text = String::new();
        for l in &log { fer_rt::println!("[wifi-dma] {}", l); text.push_str(l); text.push('\n'); }
        crate::touch::save_text("/downloads/wifi-dma-diagnostico.txt", &text);
    };
    if sys::caps() & (fer_rt::abi::CAP_PCI | fer_rt::abi::CAP_DMA) != (fer_rt::abi::CAP_PCI | fer_rt::abi::CAP_DMA) { log.push("sem CAP_PCI/CAP_DMA".into()); return finish(log); }
    let bdf = sys::pci_find(wificore::VENDOR, wificore::DEVICE, 0);
    if bdf < 0 { log.push(format!("chip nao encontrado (errno {})", -bdf)); return finish(log); }
    let bdf = bdf as u16;
    let cmd0 = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("comando PCI antes: {:08x} ({})", cmd0, wificore::pci_command(cmd0)));
    if cmd0 & 2 == 0 { log.push("decodificacao de memoria desligada: parei (nao ligo nada)".into()); return finish(log); }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { log.push(format!("mmio_map falhou (errno {})", -va)); return finish(log); }
    let mut regs = Regs(unsafe { sys::MmioRegion::new(va as u64, wificore::BAR0_LEN) });
    let before = wificore::probe(&mut regs);
    log.push(format!("antes: {}", before.summary()));
    match sys::dma_alloc(1) {
        Err(e) => { log.push(format!("dma_alloc falhou (errno {})", -e)); return finish(log); }
        Ok((v, p)) => {
            log.push(format!("pagina de DMA: virtual {:#x}, fisico {:#x} ({})", v, p, if p % 4096 == 0 { "alinhada" } else { "NAO ALINHADA" }));
            let ptr = v as *mut u32;
            let ok = unsafe { for i in 0..1024 { core::ptr::write_volatile(ptr.add(i), 0xA5A5_0000 | i as u32); } (0..1024).all(|i| core::ptr::read_volatile(ptr.add(i)) == 0xA5A5_0000 | i as u32) };
            log.push(format!("escrita/leitura da pagina pela CPU: {}", if ok { "ok" } else { "FALHOU" }));
        }
    }
    let r = sys::pci_busmaster(bdf, true);
    log.push(format!("pci_busmaster(ligar) -> {}", r));
    let cmd1 = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("comando PCI com bus-master: {:08x} ({})", cmd1, wificore::pci_command(cmd1)));
    let after = wificore::probe(&mut regs);
    log.push(format!("durante: {}", after.summary()));
    log.push(format!("estado do firmware mudou: {}", if before.state != after.state { "SIM (inesperado)" } else { "nao" }));
    let r2 = sys::pci_busmaster(bdf, false);
    let cmd2 = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("pci_busmaster(desligar) -> {}; comando PCI depois: {:08x} ({})", r2, cmd2, wificore::pci_command(cmd2)));
    log.push("fim: nada foi enviado ao chip. Mande este arquivo antes da proxima etapa (enviar o 1o bloco de firmware).".into());
    finish(log);
}
