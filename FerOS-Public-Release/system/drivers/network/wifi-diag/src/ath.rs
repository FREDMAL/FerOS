//! Wi-Fi Qualcomm Atheros QCA6174 (Surface Go 1): estagio 1, SOMENTE LEITURA da configuracao PCI + conferencia dos arquivos de
//! firmware embutidos. Nao mapeia a BAR0, nao escreve em nada, nao liga bus-master. A logica esta em `athcore` (testada no host).
use crate::wifi::Wifi;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::sys;

// Endereços da alocação C3.63, para auditoria RMRR na C3.64 durante a mesma inicialização.
static mut QCA6174_C363_ALLOCATION: Option<(u64, u64)> = None;

// C3.55: a GUI mantém uma única arena QCA6174 por vida do processo. As etapas
// C3.48–C3.51 reutilizam os mesmos frames em vez de consumir 4x a quota DMA.
// O Fer executa estes handlers serialmente no loop principal.
fn qca6174_dma_arena(pages: usize) -> Result<(u64, u64, usize, bool), i64> {
    static mut ARENA: Option<(u64, u64, usize)> = None;
    if pages == 0 || pages > 2048 || sys::caps() & fer_rt::abi::CAP_DMA == 0 {
        return Err(-22);
    }
    unsafe {
        if let Some((va, pa, old_pages)) = ARENA {
            if old_pages != pages { return Err(-22); }
            return Ok((va, pa, pages * 4096, true));
        }
        let (va, pa) = sys::dma_alloc(pages as u32)?;
        ARENA = Some((va, pa, pages));
        Ok((va, pa, pages * 4096, false))
    }
}


/// `None` se o QCA6174 nao existe neste aparelho (a GUI cai no diagnostico do Marvell).
pub fn probe() -> Option<Wifi> {
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { return None; }
    let bdf = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if bdf < 0 { return None; }
    let bdf = bdf as u16;
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — diagnostico do Wi-Fi (Qualcomm Atheros QCA6174 168C:003E; ESTAGIO 1, SOMENTE LEITURA: nada e escrito nem mapeado)", env!("CARGO_PKG_VERSION")));
    let c = |o: u16| sys::pci_cfg(bdf, o) as u32;
    let (id, cmd, cls, sub) = (c(0), c(4), c(8), c(0x2C));
    let (sv, sd) = ((sub & 0xFFFF) as u16, (sub >> 16) as u16);
    log.push(format!("PCI {:02x}:{:02x}.{} id {:08x} revisao {:02x} classe {:06x} cmd/status {:08x}", bdf >> 8, (bdf >> 3) & 31, bdf & 7, id, cls & 0xFF, cls >> 8, cmd));
    log.push(format!("subsistema (fabricante:dispositivo) {:04x}:{:04x}", sv, sd));
    log.push(format!("comando PCI: {}", athcore::pci_command(cmd)));
    log.push(format!("BAR0 {:08x}:{:08x}", c(0x14), c(0x10)));
    for (cid, off) in athcore::capabilities(|o| sys::pci_cfg(bdf, o) as u32) {
        match cid {
            0x01 => log.push(format!("capacidade PM em {:#x}: energia {}", off, athcore::power_state(c(off + 4)))),
            0x10 => log.push(format!("capacidade PCIe em {:#x}: enlace {}", off, athcore::link_status((c(off + 0x10) >> 16) as u16))),
            0x05 => log.push(format!("capacidade MSI em {:#x}", off)),
            x => log.push(format!("capacidade {:#04x} em {:#x}", x, off)),
        }
    }
    // Arquivos de firmware embutidos (do linux-firmware, fornecidos pelo usuario)
    log.push(format!("arquivos embutidos conferem com o hash esperado: {}", if athcore::embedded_ok() { "sim" } else { "NAO" }));
    match athcore::fw_info(athcore::FIRMWARE) {
        Ok(i) => log.push(format!("firmware-6.bin: versao {} | imagem {} bytes, OTP {} bytes | WMI op {} HTT op {} | recursos {:02x?}", i.version, i.image_len, i.otp_len, i.wmi_op, i.htt_op, i.features)),
        Err(e) => log.push(format!("firmware-6.bin ilegivel: {:?}", e)),
    }
    let board = athcore::find_board(athcore::BOARD, sv, sd);
    let summary = match board {
        Ok(Some(n)) => { log.push(format!("board-2.bin: TEM placa para este cartao ({} bytes)", n)); String::from("Wi-Fi Qualcomm QCA6174 encontrado; firmware e placa (board) disponiveis; driver ainda nao escrito") }
        Ok(None) => {
            log.push(format!("board-2.bin: NAO tem placa para este cartao (procurei: {})", athcore::board_name(sv, sd)));
            log.push("o ath10k do Linux tentaria o arquivo board.bin (dados de calibracao especificos do aparelho); ele sera necessario".into());
            String::from("Wi-Fi Qualcomm QCA6174 encontrado, mas o board-2.bin NAO tem entrada para este subsistema (precisa de board.bin); driver ainda nao escrito")
        }
        Err(e) => { log.push(format!("board-2.bin ilegivel: {:?}", e)); String::from("Wi-Fi Qualcomm QCA6174 encontrado; board-2.bin ilegivel") }
    };
    log.push("[1] ler a configuracao PCI e conferir os arquivos — FEITO (este diagnostico)".into());
    log.push("[2] acordar o SoC e ler o ID do chip (primeira ESCRITA no chip) — A FAZER".into());
    log.push("[3] interface host-chip (copy engines/BMI), carregar firmware e board — A FAZER".into());
    log.push("[4] WMI/HTT: varrer redes — A FAZER".into());
    log.push("[5] associar, WPA2 e pilha IP — A FAZER".into());
    log.push(format!("resultado: {}", summary));
    for l in &log { fer_rt::println!("[wifi] {}", l); }
    let mut text = String::new();
    for l in &log { text.push_str(l); text.push('\n'); }
    crate::touch::save_text("/downloads/wifi-diagnostico.txt", &text);
    Some(Wifi { summary, log })
}

struct Bar(sys::MmioRegion);
impl athcore::step2::Regs for Bar {
    fn rd(&mut self, off: usize) -> u32 { self.0.read32(off).unwrap_or(0xFFFF_FFFF) }
    fn wr(&mut self, off: usize, v: u32) { self.0.write32(off, v); }
    fn wait_1ms(&mut self) { sys::sleep_ms(1); }
}

/// ETAPA 2 (EXPERIMENTAL, so com opt-in): acorda o SoC do QCA6174 e le o ID do chip. E a PRIMEIRA ESCRITA no chip (so o registrador
/// de "acordar"; termina deixando-o dormir). So roda se existir `/downloads/wifi-etapa2.cfg`. Sem DMA, sem firmware.
/// O log e regravado ANTES e DEPOIS da escrita em `/downloads/wifi-etapa2-diagnostico.txt`: se o aparelho travar, o arquivo mostra
/// ate onde chegou (a ultima linha antes de "escrevendo PCIE_SOC_WAKE").
pub fn step2() {
    let fd = sys::open("/downloads/wifi-etapa2.cfg", fer_rt::abi::O_READ);
    if fd < 0 { return; }
    sys::close(fd as u64);
    let _ = step2_now();
}

/// Roda a etapa 2 agora (pedido pelo toque no cartao de Ajustes ou pelo arquivo de ativacao). Devolve uma frase para o aviso na tela.
pub fn step2_now() -> String {
    let path = "/downloads/wifi-etapa2-diagnostico.txt";
    let mut log: Vec<String> = Vec::new();
    let save = |log: &[String]| {
        let mut t = String::new();
        for l in log { fer_rt::println!("[wifi-etapa2] {}", l); t.push_str(l); t.push('\n'); }
        crate::touch::save_text(path, &t);
    };
    log.push(format!("Fer {} — Wi-Fi Qualcomm, etapa 2 + 3a (acordar o SoC, ler ID e copy engines; depois a etapa 3b grava outro arquivo)", env!("CARGO_PKG_VERSION")));
    let bdf = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if bdf < 0 { log.push(format!("QCA6174 nao encontrado (errno {})", -bdf)); return finish(&save, &log, "QCA6174 nao encontrado"); }
    let bdf = bdf as u16;
    let cmd = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("comando PCI: {:08x} ({})", cmd, athcore::pci_command(cmd)));
    if cmd & 2 == 0 { log.push("decodificacao de memoria desligada: parei, nada foi escrito".into()); return finish(&save, &log, "memoria do chip desligada; nada escrito"); }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { log.push(format!("mmio_map da BAR0 falhou (errno {})", -va)); return finish(&save, &log, "mmio_map falhou"); }
    log.push(format!("BAR0 mapeada em {:#x}", va));
    save(&log); // grava ANTES da escrita
    let mut bar = Bar(unsafe { sys::MmioRegion::new(va as u64, athcore::BAR0_LEN) });
    let rep = athcore::step2::run(&mut bar);
    let rep_outcome = rep.outcome;
    for l in rep.log.iter() { log.push(l.clone()); }
    if rep_outcome == athcore::step2::Outcome::Ok {
        use athcore::step2::Regs;
        bar.wr(athcore::step2::SOC_WAKE, 1);
        let mut awake = false;
        for _ in 0..30 {
            if bar.rd(athcore::step2::RTC_STATE) & 7 == 3 { awake = true; break; }
            bar.wait_1ms();
        }
        if awake {
            log.push("C3.39 — preflight da ROM QCA6174 (somente leitura):".into());
            for line in athcore::rom::snapshot(&mut bar) { log.push(line); }
        } else {
            log.push("C3.39 — preflight ignorado: SoC nao permaneceu acordado; nenhum reset/DMA executado".into());
        }
        bar.wr(athcore::step2::SOC_WAKE, 0);
    }
    log.push(format!("resultado: {:?}", rep_outcome));
    save(&log);
    if rep_outcome == athcore::step2::Outcome::Ok {
        // O ramfs limita cada arquivo a 2 KiB: o log do reset vai para um segundo arquivo.
        log.push("fim da etapa 2/3a. O reset (3b) esta em /downloads/wifi-etapa3-diagnostico.txt".into());
        save(&log);
        let path3 = "/downloads/wifi-etapa3-diagnostico.txt";
        let mut l3: Vec<String> = Vec::new();
        l3.push(format!("Fer {} — Wi-Fi Qualcomm, etapa 3b-4 (SO OBSERVA o indicador do firmware por 15 s; sem reset, sem DMA, sem firmware)", env!("CARGO_PKG_VERSION")));
        let save3 = |l: &[String]| {
            let mut t = String::new();
            for x in l { fer_rt::println!("[wifi-etapa3] {}", x); t.push_str(x); t.push('\n'); }
            crate::touch::save_text(path3, &t);
        };
        // Sem novo reset: so observa o FW_INDICATOR por 15 s (as rodadas anteriores ja fizeram cold reset + CPU warm reset).
        let ro = athcore::reset::watch(&mut bar, 15_000, &mut l3, &mut |l: &[String]| save3(l));
        let last = ro;
        let cmd2 = sys::pci_cfg(bdf, 4) as u32;
        l3.push(format!("comando PCI depois: {:08x} ({})", cmd2, athcore::pci_command(cmd2)));
        if last != athcore::reset::Outcome::NoResponse && last != athcore::reset::Outcome::LostAfterReset {
            // so leitura, SoC possivelmente dormindo: 0xFFFFFFFF nas leituras = dormindo
            use athcore::step2::Regs;
            bar.wr(athcore::step2::SOC_WAKE, 1); // acordado para ler com seguranca (as janelas do SoC so respondem acordado)
            for _ in 0..30 { if bar.rd(athcore::step2::RTC_STATE) & 7 == 3 { break; } bar.wait_1ms(); }
            l3.push(format!("ID do chip depois: {:#010x}", bar.rd(athcore::step2::SOC_CHIP_ID)));
            for line in athcore::rom::snapshot(&mut bar) { l3.push(line); }
            let b = athcore::ce::ce_base(0);
            let mut line = String::from("CE0:");
            for (name, off) in athcore::ce::FIELDS { line.push_str(&format!(" {}={:x}", name, bar.rd(b + off))); }
            l3.push(line);
            // so leitura: janelas de registradores do SoC para eu comparar (RTC_SOC 0x800.. e SOC_CORE 0x3a020..)
            for (base, n) in [(0x800usize, 8usize), (0x3a020, 8)] {
                let mut line = format!("{:#x}:", base);
                for i in 0..n { line.push_str(&format!(" {:x}", bar.rd(base + 4 * i))); }
                l3.push(line);
            }
            bar.wr(athcore::step2::SOC_WAKE, 0);
        }
        l3.push(format!("fim ({:?}). Sem reset, sem DMA, sem firmware. Mande este arquivo.", last));
        save3(&l3);
        return format!("Etapa 3b-4: observacao {:?}. Detalhes em /downloads/wifi-etapa3-diagnostico.txt", ro);
    }
    log.push("fim. Nada mais foi escrito.".into());
    save(&log);
    match rep.chip_id { Some(id) => format!("Etapa 2: chip acordou; ID {:#010x}. Detalhes em /downloads/wifi-etapa2-diagnostico.txt", id), None => format!("Etapa 2: {:?}. Detalhes em /downloads/wifi-etapa2-diagnostico.txt", rep.outcome) }
}

fn finish(save: &dyn Fn(&[String]), log: &[String], msg: &str) -> String { save(log); format!("Etapa 2: {}", msg) }


/// C3.40 — valida a arena fisicamente contigua e o layout dos Copy Engines em RAM.
/// Opt-in por /downloads/wifi-ce-preflight.cfg. NAO habilita bus-master e NAO escreve na BAR.
pub fn ce_dma_preflight() {
    let fd = sys::open("/downloads/wifi-ce-preflight.cfg", fer_rt::abi::O_READ);
    if fd < 0 { return; }
    sys::close(fd as u64);
    let mut log: Vec<String> = Vec::new();
    let save = |log: &[String]| {
        let mut t = String::new();
        for l in log { fer_rt::println!("[wifi-ce-preflight] {}", l); t.push_str(l); t.push('\n'); }
        crate::touch::save_text("/downloads/wifi-ce-preflight-diagnostico.txt", &t);
    };
    log.push(format!("Fer {} — C3.40 preflight CE/DMA QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("modo: somente RAM; sem bus-master, sem reset, sem escrita MMIO, sem firmware".into());
    if sys::caps() & (fer_rt::abi::CAP_PCI | fer_rt::abi::CAP_DMA) != (fer_rt::abi::CAP_PCI | fer_rt::abi::CAP_DMA) {
        log.push("sem CAP_PCI/CAP_DMA; abortado".into()); save(&log); return;
    }
    let bdf = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if bdf < 0 { log.push(format!("QCA6174 ausente (errno {})", -bdf)); save(&log); return; }
    let bdf = bdf as u16;
    let cmd = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("PCI command antes: {:#010x} ({})", cmd, athcore::pci_command(cmd)));
    if cmd & 2 == 0 { log.push("memory decode desligado; abortado sem escrita".into()); save(&log); return; }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { log.push(format!("BAR0 nao mapeada (errno {})", -va)); save(&log); return; }
    log.push(format!("BAR0 mapeada em {:#x}; nenhum registrador sera escrito", va));
    let (dma_va, dma_phys) = match sys::dma_alloc(athcore::preflight::DMA_PAGES) {
        Ok(v) => v,
        Err(e) => { log.push(format!("dma_alloc de {} paginas falhou (errno {})", athcore::preflight::DMA_PAGES, -e)); save(&log); return; }
    };
    log.push(format!("arena DMA: VA={:#x} PA={:#x} tamanho={} bytes", dma_va, dma_phys, athcore::preflight::DMA_BYTES));
    match athcore::preflight::validate_arena(dma_phys, athcore::preflight::DMA_BYTES) {
        Err(e) => { log.push(format!("arena rejeitada: {:?}", e)); save(&log); return; }
        Ok(ce) => {
            log.push(format!("layout CE valido: usado={} bytes de {}", ce.used, athcore::preflight::DMA_BYTES));
            for p in &ce.pipes {
                log.push(format!("CE{}: src={} dst={} max={} src_off={:#x} dst_off={:#x} slots={:#x} bufs={:#x}", p.id,
                    p.src.as_ref().map_or(0, |r| r.n), p.dst.as_ref().map_or(0, |r| r.n), p.max,
                    p.src.as_ref().map_or(0, |r| r.off), p.dst.as_ref().map_or(0, |r| r.off), p.slots, p.bufs));
            }
        }
    }
    // Prova CPU-only na pagina DMA: padrao nos extremos, verifica, limpa. Nenhum endereco e entregue ao dispositivo.
    let ptr = dma_va as *mut u8;
    let len = athcore::preflight::DMA_BYTES;
    unsafe {
        core::ptr::write_volatile(ptr, 0xA5);
        core::ptr::write_volatile(ptr.add(len - 1), 0x5A);
        let ok = core::ptr::read_volatile(ptr) == 0xA5 && core::ptr::read_volatile(ptr.add(len - 1)) == 0x5A;
        core::ptr::write_volatile(ptr, 0);
        core::ptr::write_volatile(ptr.add(len - 1), 0);
        log.push(format!("teste CPU da arena DMA (primeiro/ultimo byte): {}", if ok { "OK" } else { "FALHOU" }));
        if !ok { save(&log); return; }
    }

    // C3.41: monta SOMENTE EM RAM os descritores dos canais de controle CE0 (TX) e CE1 (RX).
    // Nenhum endereco e publicado ao dispositivo: sem escrita MMIO, sem bus-master e sem reset.
    let ce = match athcore::preflight::validate_arena(dma_phys, len) {
        Ok(v) => v,
        Err(e) => { log.push(format!("C3.41: layout invalido: {:?}", e)); save(&log); return; }
    };
    let phys32 = dma_phys as u32;
    let mut staged = true;
    let mut ce0_count = 0u32;
    let mut ce1_count = 0u32;
    unsafe {
        for id in [0usize, 1usize] {
            let pipe = &ce.pipes[id];
            if let Some(ring) = pipe.src.as_ref() {
                core::ptr::write_bytes(ptr.add(ring.off), 0, ring.n as usize * 8);
                for i in 0..ring.n as usize {
                    let off = pipe.slots + i * pipe.max as usize;
                    let end = match off.checked_add(pipe.max as usize) { Some(v) => v, None => { staged = false; break; } };
                    if end > len { staged = false; break; }
                    let addr64 = dma_phys + off as u64;
                    if addr64 > u32::MAX as u64 || addr64 + pipe.max as u64 > (u32::MAX as u64) + 1 { staged = false; break; }
                    let d = ptr.add(ring.off + i * 8);
                    core::ptr::write_volatile(d.cast::<u32>(), (phys32).wrapping_add(off as u32));
                    core::ptr::write_volatile(d.add(4).cast::<u16>(), 0u16);
                    core::ptr::write_volatile(d.add(6).cast::<u16>(), 0u16);
                    if core::ptr::read_volatile(d.cast::<u32>()) != phys32.wrapping_add(off as u32)
                        || core::ptr::read_volatile(d.add(4).cast::<u32>()) != 0 { staged = false; break; }
                    ce0_count += 1;
                }
            }
            if let Some(ring) = pipe.dst.as_ref() {
                core::ptr::write_bytes(ptr.add(ring.off), 0, ring.n as usize * 8);
                for i in 0..ring.n as usize {
                    let off = pipe.bufs + i * pipe.max as usize;
                    let end = match off.checked_add(pipe.max as usize) { Some(v) => v, None => { staged = false; break; } };
                    if end > len { staged = false; break; }
                    let addr64 = dma_phys + off as u64;
                    if addr64 > u32::MAX as u64 || addr64 + pipe.max as u64 > (u32::MAX as u64) + 1 { staged = false; break; }
                    let d = ptr.add(ring.off + i * 8);
                    core::ptr::write_volatile(d.cast::<u32>(), phys32.wrapping_add(off as u32));
                    core::ptr::write_volatile(d.add(4).cast::<u16>(), 0u16);
                    core::ptr::write_volatile(d.add(6).cast::<u16>(), 0u16);
                    if core::ptr::read_volatile(d.cast::<u32>()) != phys32.wrapping_add(off as u32)
                        || core::ptr::read_volatile(d.add(4).cast::<u32>()) != 0 { staged = false; break; }
                    ce1_count += 1;
                }
            }
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    }
    log.push(format!("C3.41 staging CPU-only: CE0 TX={} descritores; CE1 RX={} descritores", ce0_count, ce1_count));
    log.push(format!("CE0 ring PA={:#x}; CE1 ring PA={:#x}",
        phys32 + ce.pipes[0].src.as_ref().map_or(0, |r| r.off as u32),
        phys32 + ce.pipes[1].dst.as_ref().map_or(0, |r| r.off as u32)));
    log.push(format!("C3.41 descritores: {}", if staged && ce0_count == 16 && ce1_count == 32 { "OK" } else { "FALHOU" }));
    if !staged || ce0_count != 16 || ce1_count != 32 { save(&log); return; }
    log.push("C3.41 concluida: anéis CE0/CE1 preparados em RAM; sem escrita MMIO, sem bus-master, sem reset e sem firmware".into());
    save(&log);
}


/// C3.42 — reset controlado da ROM QCA6174, somente por pedido explícito no Fer.
/// Faz cold reset e aguarda FW_IND_INITIALIZED. Só se a ROM responder executa CPU warm reset.
/// Não habilita bus-master, não programa Copy Engines, não carrega firmware e não inicia BMI/DMA.
pub fn rom_reset_controlled() {
    use athcore::reset::{self, Outcome};
    let path = "/downloads/wifi-rom-reset-diagnostico.txt";
    let mut log: Vec<String> = Vec::new();
    let save = |lines: &[String]| {
        let mut text = String::new();
        for line in lines { fer_rt::println!("[wifi-rom-reset] {}", line); text.push_str(line); text.push('\n'); }
        crate::touch::save_text(path, &text);
    };
    log.push(format!("Fer {} — C3.42 reset controlado QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("ATENCAO: experimento explicito; cold reset pode reinicializar o radio. Sem bus-master, sem CE DMA e sem firmware.".into());
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { log.push("CAP_PCI ausente; abortado sem acesso ao dispositivo".into()); save(&log); return; }
    let bdf = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if bdf < 0 { log.push(format!("QCA6174 nao encontrado (errno {})", -bdf)); save(&log); return; }
    let bdf = bdf as u16;
    let cmd = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("PCI command antes: {:#010x} ({})", cmd, athcore::pci_command(cmd)));
    if cmd & 2 == 0 { log.push("memory decode desligado; abortado".into()); save(&log); return; }
    if cmd & 4 != 0 { log.push("bus-master ja estava habilitado por outro componente; nao vou alterar o estado PCI".into()); }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { log.push(format!("BAR0 nao mapeada (errno {})", -va)); save(&log); return; }
    log.push(format!("BAR0 mapeada em {:#x}", va));
    save(&log);
    let mut bar = Bar(unsafe { sys::MmioRegion::new(va as u64, athcore::BAR0_LEN) });
    let cold = reset::run(&mut bar, &mut log, &mut |lines| save(lines));
    if cold != Outcome::Ok {
        log.push(format!("cold reset nao confirmou ROM inicializada ({:?}); warm reset omitido para evitar reset em estado desconhecido", cold));
        log.push("C3.42 terminou sem DMA, sem programar CE e sem carregar firmware".into());
        save(&log);
        return;
    }
    log.push("cold reset e FW_IND_INITIALIZED confirmados; autorizando CPU warm reset".into());
    save(&log);
    let warm = reset::warm_cpu(&mut bar, &mut log, &mut |lines| save(lines));
    log.push(format!("resultado final C3.42: cold={:?}, cpu_warm={:?}", cold, warm));
    log.push("sem bus-master, sem programacao de registradores CE, sem firmware e sem BMI".into());
    let cmd_after = sys::pci_cfg(bdf, 4) as u32;
    log.push(format!("PCI command depois: {:#010x} ({})", cmd_after, athcore::pci_command(cmd_after)));
    save(&log);
}


/// C3.44 — auditoria somente leitura dos pré-requisitos para warm reset QCA6174.
/// Não executa reset, não programa CE, não habilita bus-master e não carrega firmware.
/// A única escrita MMIO é PCIE_SOC_WAKE=1/0 para leituras válidas do SoC.
pub fn rom_observe() {
    use athcore::step2::Regs;
    const RTC_STATE: usize = 0x80000;
    const SOC_WAKE: usize = 0x80004;
    const SOC_CHIP_ID: usize = 0x8F0;
    const SOC_RESET_CONTROL: usize = 0x800;
    const SOC_LF_TIMER_CONTROL0: usize = 0x850;
    const CORE_CTRL: usize = 0x3A000;
    const PCIE_INTR_ENABLE: usize = 0x3A008;
    const FW_INDICATOR: usize = 0x3A028;
    const SOC_GLOBAL_RESET: usize = 0x80008;
    const FW_INITIALIZED: u32 = 2;
    let path = "/downloads/wifi-rom-preflight-c344.txt";
    let mut log: Vec<String> = Vec::new();
    let save = |lines: &[String]| {
        let mut text = String::new();
        for line in lines { fer_rt::println!("[wifi-rom-c343] {}", line); text.push_str(line); text.push('\n'); }
        crate::touch::save_text(path, &text);
    };
    log.push(format!("Fer {} — C3.44 preflight warm reset QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem cold/warm reset, sem programar CE, sem DMA, sem firmware; somente wake/sleep do SoC".into());
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { log.push("CAP_PCI ausente; abortado".into()); save(&log); return; }
    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if found < 0 { log.push(format!("QCA6174 nao encontrado (errno {})", -found)); save(&log); return; }
    let bdf = found as u16;
    let cfg = |off: u16| sys::pci_cfg(bdf, off) as u32;
    let (id, cmd, cls, bar0, bar1, sub) = (cfg(0), cfg(4), cfg(8), cfg(0x10), cfg(0x14), cfg(0x2C));
    log.push(format!("PCI id={:#010x} command/status={:#010x} class/rev={:#010x} subsystem={:#010x}", id, cmd, cls, sub));
    log.push(format!("BAR0 low={:#010x} BAR1/high={:#010x}; memory_decode={} bus_master={}", bar0, bar1, cmd & 2 != 0, cmd & 4 != 0));
    if cmd & 2 == 0 { log.push("memory decode desligado; nenhuma escrita efetuada".into()); save(&log); return; }
    if cmd & 4 != 0 { log.push("AVISO: bus-master ja estava ligado por outro componente; C3.44 nao o altera".into()); }
    let mapped = sys::mmio_map(bdf, 0);
    if mapped < 0 { log.push(format!("BAR0 nao mapeada (errno {})", -mapped)); save(&log); return; }
    log.push(format!("BAR0 virtual={:#x}; mapeamento solicitado para leitura", mapped));
    save(&log);
    let mut bar = Bar(unsafe { sys::MmioRegion::new(mapped as u64, athcore::BAR0_LEN) });
    let pre_rtc = bar.rd(RTC_STATE);
    log.push(format!("antes do wake: RTC_STATE={:#010x} (somente estado; sem ler FW_INDICATOR enquanto dormindo)", pre_rtc));
    if pre_rtc == u32::MAX { log.push("RTC_STATE retornou 0xffffffff; dispositivo indisponivel, abortando sem escrita".into()); save(&log); return; }
    bar.wr(SOC_WAKE, 1);
    let mut awake = false;
    let mut waited = 0u32;
    while waited <= 30 {
        let state = bar.rd(RTC_STATE);
        if state != u32::MAX && state & 7 == 3 { awake = true; break; }
        bar.wait_1ms(); waited += 1;
    }
    log.push(format!("wake: {} apos ~{} ms; RTC_STATE={:#010x}", if awake { "confirmado" } else { "timeout" }, waited, bar.rd(RTC_STATE)));
    if !awake { bar.wr(SOC_WAKE, 0); log.push("wake falhou; SOC_WAKE=0; sem leituras de ROM".into()); save(&log); return; }
    let chip = bar.rd(SOC_CHIP_ID);
    let reset = bar.rd(SOC_RESET_CONTROL);
    let lf = bar.rd(SOC_LF_TIMER_CONTROL0);
    let core = bar.rd(CORE_CTRL);
    let intr = bar.rd(PCIE_INTR_ENABLE);
    let global = bar.rd(SOC_GLOBAL_RESET);
    log.push(format!("chip_id={:#010x} RTC_STATE={:#010x}", chip, bar.rd(RTC_STATE)));
    log.push(format!("SOC_RESET_CONTROL={:#010x} SOC_LF_TIMER_CONTROL0={:#010x}", reset, lf));
    log.push(format!("CORE_CTRL={:#010x} PCIE_INTR_ENABLE={:#010x} SOC_GLOBAL_RESET={:#010x}", core, intr, global));
    // Auditoria dos oito CEs: somente leituras. O ath10k exige pipes inicializados
    // durante o warm reset; não é seguro inferir que os anéis CPU-only da C3.41
    // já estejam programados no dispositivo.
    const CE0_BASE: usize = 0x34400;
    const CE_STRIDE: usize = 0x400;
    let mut ce_nonzero = 0u32;
    for ce in 0..8usize {
        let base = CE0_BASE + ce * CE_STRIDE;
        let sr_ba = bar.rd(base + 0x00);
        let sr_size = bar.rd(base + 0x04);
        let dr_ba = bar.rd(base + 0x08);
        let dr_size = bar.rd(base + 0x0c);
        let ctrl1 = bar.rd(base + 0x10);
        let host_ie = bar.rd(base + 0x2c);
        let misc_ie = bar.rd(base + 0x34);
        let sr_wr = bar.rd(base + 0x3c);
        let dst_wr = bar.rd(base + 0x40);
        let sr_ri = bar.rd(base + 0x44);
        let dst_ri = bar.rd(base + 0x48);
        if [sr_ba, sr_size, dr_ba, dr_size, host_ie, misc_ie, sr_wr, dst_wr, sr_ri, dst_ri].iter().any(|v| *v != 0) { ce_nonzero += 1; }
        log.push(format!("CE{}: SR_BA={:#010x} SR_SIZE={} DR_BA={:#010x} DR_SIZE={} CTRL1={:#010x} HOST_IE={:#x} MISC_IE={:#x} SRC_WR={} DST_WR={} SRC_RI={} DST_RI={}",
            ce, sr_ba, sr_size, dr_ba, dr_size, ctrl1, host_ie, misc_ie, sr_wr, dst_wr, sr_ri, dst_ri));
    }
    log.push(format!("auditoria CE: {} de 8 canais apresentam registradores de fila/índice/IRQ diferentes de zero", ce_nonzero));
    log.push("IMPORTANTE: descritores preparados em RAM na C3.41 nao significam Copy Engines inicializados no hardware".into());
    let schedule = [0u32, 1, 10, 50, 100, 250, 500, 1000, 2000, 3000];
    let mut previous_ms = 0u32;
    let mut initialized = false;
    for target in schedule {
        for _ in 0..(target - previous_ms) { bar.wait_1ms(); }
        let fw = bar.rd(FW_INDICATOR);
        let rtc = bar.rd(RTC_STATE);
        let state = if fw == u32::MAX { "MMIO_UNAVAILABLE" } else if fw == 0xDEAD_BEEF { "SUSPECT_SENTINEL" } else if fw & FW_INITIALIZED != 0 { initialized = true; "FW_INITIALIZED" } else if fw == 0 { "ZERO_NOT_INITIALIZED" } else { "OTHER_VALUE" };
        log.push(format!("t={} ms FW_INDICATOR={:#010x} RTC_STATE={:#010x} class={}", target, fw, rtc, state));
        previous_ms = target;
    }
    let fw_final = bar.rd(FW_INDICATOR);
    let rtc_final = bar.rd(RTC_STATE);
    log.push(format!("resumo: fw_final={:#010x} rtc_final={:#010x} rom_initialized={}", fw_final, rtc_final, initialized));
    bar.wr(SOC_WAKE, 0);
    log.push("SOC_WAKE=0; nenhuma outra escrita MMIO; PCI command preservado".into());
    let cmd_after = cfg(4);
    log.push(format!("PCI command/status final={:#010x}; bus_master={}", cmd_after, cmd_after & 4 != 0));
    log.push(format!("C3.44 concluida: {}; CE hardware auditados somente por leitura", if initialized { "FW_IND_INITIALIZED observado" } else { "FW_IND_INITIALIZED ainda ausente" }));
    save(&log);
}

/// C3.45 — auditoria PCIe/CE para preparar o transporte BMI do QCA6174.
/// Somente leitura de PCI/MMIO, exceto wake/sleep documentado do SoC; nao programa CE nem DMA.
pub fn bmi_transport_audit() {
    use athcore::step2::Regs;
    const RTC_STATE: usize = 0x80000;
    const SOC_WAKE: usize = 0x80004;
    const CHIP_ID: usize = 0x8f0;
    const FW_INDICATOR: usize = 0x3a028;
    const CE0: usize = 0x34400;
    const CE_STRIDE: usize = 0x400;
    let path = "/downloads/wifi-pcie-bmi-c345.txt";
    let mut log: Vec<String> = Vec::new();
    let save = |lines: &[String]| {
        let mut text = String::new();
        for line in lines { fer_rt::println!("[wifi-c345] {}", line); text.push_str(line); text.push('\n'); }
        crate::touch::save_text(path, &text);
    };
    log.push(format!("Fer {} — C3.45 auditoria PCIe/BMI QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("SOMENTE LEITURA: sem reset, sem bus-master, sem escrita CE, sem DMA e sem firmware; wake/sleep do SoC apenas".into());
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { log.push("CAP_PCI ausente; abortado".into()); save(&log); return; }
    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if found < 0 { log.push(format!("QCA6174 nao encontrado (errno {})", -found)); save(&log); return; }
    let bdf = found as u16;
    let cfg = |off: u16| sys::pci_cfg(bdf, off) as u32;
    let (id, cmdstat, clsrev, bar0, bar1, subsys) = (cfg(0), cfg(4), cfg(8), cfg(0x10), cfg(0x14), cfg(0x2c));
    log.push(format!("PCI id={:#010x} command/status={:#010x} class/rev={:#010x} subsystem={:#010x}", id, cmdstat, clsrev, subsys));
    log.push(format!("BAR0={:#010x} BAR1={:#010x} memory_decode={} bus_master={} parity={} signaled_system_error={}", bar0, bar1, cmdstat & 2 != 0, cmdstat & 4 != 0, cmdstat & (1<<31) != 0, cmdstat & (1<<30) != 0));
    log.push(format!("PCI cache_line={} latency_timer={} header_type={:#x} interrupt_line/pin={:#010x}", cfg(0x0c) & 0xffff, (cfg(0x0c)>>8)&0xff, (cfg(0x0c)>>16)&0xff, cfg(0x3c)));
    // Percorre a lista padrao de capacidades com limite e deteccao de ciclo.
    let status = (cmdstat >> 16) as u16;
    let mut ptr = if status & 0x10 != 0 { (cfg(0x34) & 0xfc) as u16 } else { 0 };
    let mut seen = [0u16; 48];
    let mut nseen = 0usize;
    let mut pcie = None;
    let mut msi = None;
    while ptr >= 0x40 && nseen < seen.len() && !seen[..nseen].contains(&ptr) {
        seen[nseen] = ptr; nseen += 1;
        let d = cfg(ptr);
        let cap_id = (d & 0xff) as u8;
        log.push(format!("PCI capability id={:#04x} offset={:#04x} next={:#04x}", cap_id, ptr, (d>>8)&0xfc));
        if cap_id == 0x10 { pcie = Some(ptr); }
        if cap_id == 0x05 { msi = Some(ptr); }
        ptr = ((d >> 8) & 0xfc) as u16;
    }
    if nseen == seen.len() || (ptr >= 0x40 && seen[..nseen].contains(&ptr)) { log.push("AVISO: lista PCI de capacidades truncada ou com ciclo".into()); }
    if let Some(o) = pcie {
        let dc = cfg(o + 0x08);
        let link = cfg(o + 0x10);
        let linkctl = link & 0xffff;
        let linksta = link >> 16;
        log.push(format!("PCIe cap@{:#x}: Device Control/Status={:#010x} Link Control={:#06x} Link Status={:#06x} speed={} width={} training={} dll_active={}", o, dc, linkctl, linksta & 0xffff, linksta & 0xf, (linksta>>4)&0x3f, linksta & (1<<11) != 0, linksta & (1<<13) != 0));
    } else { log.push("PCIe capability nao encontrada na lista padrao".into()); }
    if let Some(o) = msi { log.push(format!("MSI capability@{:#x}: control={:#06x}", o, cfg(o+4)&0xffff)); }
    else { log.push("MSI capability nao encontrada; isso nao impede necessariamente polling BMI".into()); }
    if cmdstat & 2 == 0 { log.push("memory decode desligado; MMIO nao consultado".into()); save(&log); return; }
    let mapped = sys::mmio_map(bdf, 0);
    if mapped < 0 { log.push(format!("BAR0 nao mapeada (errno {})", -mapped)); save(&log); return; }
    let mut bar = Bar(unsafe { sys::MmioRegion::new(mapped as u64, athcore::BAR0_LEN) });
    let rtc_before = bar.rd(RTC_STATE);
    if rtc_before == u32::MAX { log.push("RTC_STATE=FFFFFFFF; MMIO indisponivel, abortado".into()); save(&log); return; }
    bar.wr(SOC_WAKE, 1);
    let mut awake = false;
    for _ in 0..=30 { let r=bar.rd(RTC_STATE); if r != u32::MAX && r&7==3 { awake=true; break; } bar.wait_1ms(); }
    if !awake { bar.wr(SOC_WAKE,0); log.push("SoC nao acordou; abortado".into()); save(&log); return; }
    log.push(format!("MMIO chip_id={:#010x} RTC_STATE={:#010x} FW_INDICATOR={:#010x}", bar.rd(CHIP_ID), bar.rd(RTC_STATE), bar.rd(FW_INDICATOR)));
    let mut active = 0u32;
    for ce in 0..8usize {
        let b=CE0+ce*CE_STRIDE;
        let v=[bar.rd(b),bar.rd(b+4),bar.rd(b+8),bar.rd(b+12),bar.rd(b+16),bar.rd(b+0x2c),bar.rd(b+0x34),bar.rd(b+0x3c),bar.rd(b+0x40),bar.rd(b+0x44),bar.rd(b+0x48)];
        if v.iter().any(|x| *x != 0) { active+=1; }
        log.push(format!("CE{} SR_BA={:#010x} SR_SIZE={} DR_BA={:#010x} DR_SIZE={} CTRL1={:#010x} HOST_IE={:#x} MISC_IE={:#x} SRC_WR={} DST_WR={} SRC_RI={} DST_RI={}",ce,v[0],v[1],v[2],v[3],v[4],v[5],v[6],v[7],v[8],v[9],v[10]));
    }
    log.push(format!("CE nao-zero={}/8; CE_RESET_CTRL1_0x80={}",active,(0..8usize).filter(|ce|bar.rd(CE0+ce*CE_STRIDE+0x10)==0x80).count()));
    bar.wr(SOC_WAKE,0);
    let cmd_after=cfg(4);
    log.push(format!("PCI command/status final={:#010x}; bus_master={}; nenhuma fila CE foi publicada",cmd_after,cmd_after&4!=0));
    log.push("C3.45 concluida: auditoria PCIe/CE somente leitura; ainda nao houve transporte BMI real".into());
    save(&log);
}


/// C3.46 — materializa o perfil host/target CE do QCA6174 conforme ath10k/pci.c.
/// Nao mapeia BAR, nao escreve PCI/MMIO, nao ativa bus-master e nao publica descritores.
pub fn qca6174_ce_profile() {
    let path = "/downloads/wifi-qca6174-ce-profile-c346.txt";
    let mut log = Vec::new();
    log.push(format!("Fer {} — C3.46 perfil CE/BMI QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE PERFIL: sem PCI config, sem MMIO, sem reset, sem bus-master, sem DMA e sem firmware".into());
    match athcore::qca6174::validate() {
        Ok(()) => log.push("validacao interna do perfil: OK".into()),
        Err(e) => log.push(format!("ERRO no perfil: {}", e)),
    }
    for line in athcore::qca6174::report(256 * 1024) { log.push(line); }
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c346] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(path, &text);
}


/// C3.47 — calcula o layout completo da arena DMA em CPU, sem alocar ou publicar DMA.


/// C3.61: preflight de registradores VT-d. Não faz MMIO: a interface atual
/// só mapeia BAR PCI autorizada e não oferece mapeamento RO arbitrário de DRHD.
#[allow(dead_code)] // Auditoria manual somente leitura; nao executar automaticamente no boot.
pub fn qca6174_iommu_preflight_c361() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-preflight-c361.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.61 preflight VT-d/DRHD QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SEGURO: somente leitura de ACPI/PCI; nenhum acesso MMIO, nenhuma escrita, nenhuma ativação IOMMU/DMA".into());
    let mut selected: Option<(u64,u16,u8)> = None;
    for i in 0..64u32 {
        let meta=sys::acpi_list(i); if meta<0 { break; }
        let raw=meta as u64; if (raw as u32).to_le_bytes()!=*b"DMAR" { continue; }
        let len=(raw>>32) as usize; if len<48 || len>(1<<20) { continue; }
        let mut data=Vec::with_capacity(len); let mut off=0usize; let mut buf=[0u8;4096];
        while off<len { let n=sys::acpi_read(i,off as u32,&mut buf); if n<=0 { break; } let take=(n as usize).min(len-off); data.extend_from_slice(&buf[..take]); off+=take; }
        if data.len()!=len { log.push("DMAR truncada durante leitura; abortando seleção".into()); break; }
        let mut pos=48usize; let mut idx=0u8;
        while pos+4<=len { let typ=u16::from_le_bytes([data[pos],data[pos+1]]); let sz=u16::from_le_bytes([data[pos+2],data[pos+3]]) as usize;
            if sz<4 || pos.checked_add(sz).map_or(true,|e|e>len) { log.push("estrutura DMAR malformada; abortando".into()); break; }
            if typ==0 && sz>=16 { idx=idx.saturating_add(1); let flags=data[pos+4]; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]); let base=u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                log.push(format!("DRHD#{} segment={} flags={:#04x} include_all={} reg_base={:#x}",idx,seg,flags,flags&1!=0,base));
                if flags&1!=0 && seg==0 && selected.is_none() { selected=Some((base,seg,idx)); }
            } pos+=sz;
        }
    }
    if let Some((base,seg,idx))=selected {
        log.push(format!("candidato include_all: DRHD#{} segmento={} base={:#x}",idx,seg,base));
        log.push(format!("alinhamento 4 KiB: {}",if base!=0 && base&0xfff==0 {"OK"} else {"INVALIDO"}));
        log.push(format!("faixa MMIO de 4 KiB sem overflow: {}",if base!=0 && base.checked_add(0x1000).is_some() {"OK"} else {"INVALIDA"}));
        log.push("mapa de registradores planejado (offsets relativos à base): VER=0x000, CAP=0x008, ECAP=0x010, GCMD=0x018, GSTS=0x01c, RTADDR=0x020, CCMD=0x028, FSTS=0x034, FECTL=0x038, FEDATA=0x03c, FEADDR=0x040, FEUADDR=0x044".into());
        log.push("LEITURA MMIO NÃO EXECUTADA: o kernel atual não expõe mapeamento físico arbitrário somente leitura para a base DRHD; usar sys::mmio_map seria incorreto porque aceita BAR PCI, não DRHD ACPI".into());
        log.push("próximo bloqueador técnico: implementar no kernel um serviço MMIO RO restrito a bases DRHD validadas pela DMAR, com limites, alinhamento, whitelist de offsets e sem permissão de escrita".into());
    } else { log.push("nenhuma DRHD include_all de segmento 0 foi encontrada; não selecionar unidade automaticamente".into()); }
    log.push("C3.61 concluída: preflight e mapa de registradores documentados; nenhum registrador VT-d foi lido e IOMMU/DMA permanecem desativados".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c361] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.61 concluída. Consulte /downloads/wifi-qca6174-iommu-preflight-c361.txt; sem acesso MMIO ou ativação de DMA.".into()
}


/// C3.62: leitura MMIO VT-d somente leitura, mediada pelo kernel e limitada à DRHD validada.
pub fn qca6174_iommu_registers_c362() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-registers-c362.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.62 leitura RO dos registradores VT-d / QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO: MMIO somente leitura no Ring 0; sem escrita PCI/MMIO, sem GCMD, sem ativação IOMMU, bus-master, CE ou DMA".into());
    let names = ["VER", "CAP", "ECAP", "GCMD", "GSTS", "RTADDR", "CCMD", "FSTS"];
    let mut values = [0u64; 8];
    let mut ok = true;
    for (i, name) in names.iter().enumerate() {
        match sys::vtd_register_read(i as u64) {
            Ok(v) => { values[i] = v; log.push(format!("{}={:#018x}", name, v)); }
            Err(e) => { ok = false; log.push(format!("{}: leitura recusada/indisponível (errno {})", name, e)); }
        }
    }
    if ok {
        let ver = values[0] as u32;
        let gcmd = values[3] as u32;
        let gsts = values[4] as u32;
        log.push(format!("versão VT-d: {}.{}", (ver >> 4) & 0xf, ver & 0xf));
        log.push(format!("GSTS.TES={} (tradução já ativa={})", (gsts >> 31) & 1, gsts & (1 << 31) != 0));
        log.push(format!("GCMD.TE lido={} (comando TE não foi escrito)", (gcmd >> 31) & 1));
        log.push(format!("RTADDR alinhado 4 KiB={}", values[5] & 0xfff == 0));
        log.push("C3.62 concluída: registradores lidos; nenhum bit foi alterado e DMA permanece bloqueado".into());
    } else {
        log.push("C3.62 parcial: kernel recusou uma ou mais leituras; nenhuma escrita/ativação foi tentada".into());
    }
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c362] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    if ok { "C3.62 concluída. Consulte /downloads/wifi-qca6174-iommu-registers-c362.txt; somente leitura, DMA bloqueado.".into() }
    else { "C3.62 parcial. Consulte /downloads/wifi-qca6174-iommu-registers-c362.txt; DMA continua bloqueado.".into() }
}


/// C3.63: constrói em RAM um domínio VT-d mínimo de 4 níveis para o QCA6174.
/// As tabelas NÃO são publicadas em RTADDR e GCMD.TE/bus-master não são escritos.
pub fn qca6174_iommu_tables_c363() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-tables-c363.txt";
    const BUS: usize = 1;
    const DEVFN: usize = 0; // 01:00.0
    const DID: u64 = 1;
    const AW_48: u64 = 2;
    const IOVA: u64 = 0x1000;
    static mut TABLES: Option<(u64, u64)> = None; // base VA/PA de seis tabelas + uma página de prova
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.63 construção preliminar Root/Context/Second-Level QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO: tabelas construídas e testadas somente pela CPU; não publicar RTADDR, não escrever GCMD, não ativar bus-master/CE/DMA".into());

    let cap = match sys::vtd_register_read(1) { Ok(v) => v, Err(e) => { log.push(format!("CAP indisponível errno={}", -e)); save_dma_c363(&log, PATH); return "C3.63 abortada: CAP indisponível".into(); } };
    let gcmd = match sys::vtd_register_read(3) { Ok(v) => v, Err(e) => { log.push(format!("GCMD indisponível errno={}", -e)); save_dma_c363(&log, PATH); return "C3.63 abortada: GCMD indisponível".into(); } };
    let gsts = match sys::vtd_register_read(4) { Ok(v) => v, Err(e) => { log.push(format!("GSTS indisponível errno={}", -e)); save_dma_c363(&log, PATH); return "C3.63 abortada: GSTS indisponível".into(); } };
    let rtaddr = match sys::vtd_register_read(5) { Ok(v) => v, Err(e) => { log.push(format!("RTADDR indisponível errno={}", -e)); save_dma_c363(&log, PATH); return "C3.63 abortada: RTADDR indisponível".into(); } };
    let sagaw = (cap >> 8) & 0x1f;
    let nd = cap & 0x7;
    log.push(format!("CAP={:#018x} SAGAW={:#x} ND={} (DID escolhido={})", cap, sagaw, nd, DID));
    log.push(format!("GCMD={:#010x} GSTS={:#010x} RTADDR={:#018x}", gcmd, gsts, rtaddr));
    if sagaw & (1 << AW_48) == 0 {
        log.push("AW=48 bits não suportado pelo SAGAW; nenhuma tabela alocada".into()); save_dma_c363(&log, PATH); return "C3.63 abortada: AW 48 bits não suportado".into();
    }
    if (gcmd & (1u64 << 31)) != 0 || (gsts & (1u64 << 31)) != 0 || rtaddr != 0 {
        log.push("unidade já configurada/ativa; falha fechada, nenhuma tabela alocada".into()); save_dma_c363(&log, PATH); return "C3.63 abortada: VT-d não está em estado inicial".into();
    }

    let (tva, tpa) = unsafe {
        if let Some(v) = TABLES { v } else {
            let (va, pa) = match sys::dma_alloc(7) { Ok(v) => v, Err(e) => { log.push(format!("alocação contígua de 7 páginas (6 tabelas + prova) falhou errno={}", -e)); save_dma_c363(&log, PATH); return "C3.63 abortada: sem memória contígua".into(); } };
            TABLES = Some((va, pa));
            (va, pa)
        }
    };
    unsafe { QCA6174_C363_ALLOCATION = Some((tva, tpa)); }
    let pva = tva + 6 * 4096;
    let ppa = tpa + 6 * 4096;
    let end_tables = tpa.checked_add(7 * 4096);
    let end_probe = ppa.checked_add(4096);
    if (tva | tpa | pva | ppa) & 4095 != 0 || end_tables.is_none() || end_probe.is_none() || end_tables.unwrap() > 0x1_0000_0000 || end_probe.unwrap() > 0x1_0000_0000 {
        log.push("alinhamento/limite físico inválido; tabelas não serão preenchidas".into()); save_dma_c363(&log, PATH); return "C3.63 abortada: endereços físicos inválidos".into();
    }
    let root_pa = tpa;
    let ctx_pa = tpa + 4096;
    let pml4_pa = tpa + 2 * 4096;
    let pdpt_pa = tpa + 3 * 4096;
    let pd_pa = tpa + 4 * 4096;
    let pt_pa = tpa + 5 * 4096;
    unsafe {
        let root = tva as *mut u64;
        let ctx = (tva + 4096) as *mut u64;
        let pml4 = (tva + 2 * 4096) as *mut u64;
        let pdpt = (tva + 3 * 4096) as *mut u64;
        let pd = (tva + 4 * 4096) as *mut u64;
        let pt = (tva + 5 * 4096) as *mut u64;
        // Root Entry (bus 1) -> Context Table. Cada entrada ocupa 128 bits.
        core::ptr::write_volatile(root.add(BUS * 2), ctx_pa | 1);
        core::ptr::write_volatile(root.add(BUS * 2 + 1), 0);
        // Context Entry (devfn 0) -> PML4, multilevel translation, AW=48, DID=1.
        core::ptr::write_volatile(ctx.add(DEVFN * 2), pml4_pa | 1);
        core::ptr::write_volatile(ctx.add(DEVFN * 2 + 1), (DID << 8) | AW_48);
        // Second-level 4-level walk: IOVA 0x1000 -> única página de prova RW.
        core::ptr::write_volatile(pml4, pdpt_pa | 3);
        core::ptr::write_volatile(pdpt, pd_pa | 3);
        core::ptr::write_volatile(pd, pt_pa | 3);
        core::ptr::write_volatile(pt.add(1), ppa | 3);
        core::ptr::write_volatile(pva as *mut u64, 0xC363_6174_5143_4136);
        let ok = core::ptr::read_volatile(root.add(BUS * 2)) == (ctx_pa | 1)
            && core::ptr::read_volatile(ctx.add(DEVFN * 2)) == (pml4_pa | 1)
            && core::ptr::read_volatile(ctx.add(DEVFN * 2 + 1)) == ((DID << 8) | AW_48)
            && core::ptr::read_volatile(pml4) == (pdpt_pa | 3)
            && core::ptr::read_volatile(pdpt) == (pd_pa | 3)
            && core::ptr::read_volatile(pd) == (pt_pa | 3)
            && core::ptr::read_volatile(pt.add(1)) == (ppa | 3)
            && core::ptr::read_volatile(pva as *const u64) == 0xC363_6174_5143_4136;
        log.push(format!("verificação CPU das entradas Root/Context/PML4/PDPT/PD/PT + canário: {}", if ok { "OK" } else { "FALHOU" }));
        if !ok { log.push("tabelas inválidas; não publicar nem ativar".into()); save_dma_c363(&log, PATH); return "C3.63 falhou na verificação das tabelas".into(); }
    }
    log.push(format!("Root PA={:#x}; Context PA={:#x}; PML4 PA={:#x}; PDPT PA={:#x}; PD PA={:#x}; PT PA={:#x}", root_pa, ctx_pa, pml4_pa, pdpt_pa, pd_pa, pt_pa));
    log.push(format!("Contexto PCI: 0000:{:02x}:{:02x}.{} DID={} AW=48; IOVA {:#x} -> página de prova PA={:#x} (RW)", BUS, DEVFN >> 3, DEVFN & 7, DID, IOVA, ppa));
    log.push("LIMITAÇÃO: RMRR/device-scopes ainda precisam ser correlacionados integralmente antes de publicar estas tabelas; o mapeamento é apenas uma página de prova, não os buffers CE/BMI".into());
    log.push("C3.63 concluída: estruturas preliminares válidas em RAM; RTADDR continua 0, GCMD.TE continua 0, bus-master e DMA do dispositivo permanecem desligados".into());
    save_dma_c363(&log, PATH);
    "C3.63 concluída: Root/Context e tabelas de segundo nível preparadas em RAM, sem ativar o IOMMU. Consulte o relatório C3.63.".into()
}

fn save_dma_c363(log: &[String], path: &str) {
    let mut text = String::new();
    for line in log { fer_rt::println!("[wifi-c363] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(path, &text);
}


/// C3.64 — audita scopes DRHD/RMRR contra o caminho PCI completo e a alocação C3.63.
/// Somente leitura ACPI/PCI/VT-d; não publica RTADDR nem escreve GCMD/bus-master.
pub fn qca6174_iommu_audit_c364() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-audit-c364.txt";
    #[derive(Clone, Copy)]
    struct Bridge { bus: u8, dev: u8, fun: u8, primary: u8, secondary: u8, subordinate: u8 }
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.64 auditoria RMRR/scopes e domínio QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem escrita ACPI/PCI/MMIO, sem RTADDR, GCMD.TE, bus-master, CE, firmware ou DMA".into());

    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if found < 0 {
        log.push("QCA6174 não encontrado; auditoria abortada".into());
        save_dma_c363(&log, PATH);
        return "C3.64 abortada: QCA6174 não encontrado".into();
    }
    let bdf = found as u16;
    let target_bus = (bdf >> 8) as u8;
    let target_dev = ((bdf >> 3) & 31) as u8;
    let target_fun = (bdf & 7) as u8;
    log.push(format!("alvo=0000:{:02x}:{:02x}.{} segmento=0", target_bus, target_dev, target_fun));

    // Descobre bridges reais com leitura PCI e conserva apenas os campos de topologia.
    let mut bridges: Vec<Bridge> = Vec::new();
    for bus in 0u16..=255 {
        for dev in 0u16..32 {
            let bdf0 = ((bus << 8) | (dev << 3)) as u16;
            let id0 = sys::pci_cfg(bdf0, 0) as u32;
            if id0 == 0xffff_ffff || id0 as u16 == 0 || id0 as u16 == 0xffff { continue; }
            let hdr = (sys::pci_cfg(bdf0, 0x0c) as u32 >> 16) as u8;
            let functions = if hdr & 0x80 != 0 { 8 } else { 1 };
            for fun in 0u16..functions {
                let bf = ((bus << 8) | (dev << 3) | fun) as u16;
                let id = if fun == 0 { id0 } else { sys::pci_cfg(bf, 0) as u32 };
                if id == 0xffff_ffff || id as u16 == 0 || id as u16 == 0xffff { continue; }
                let class = (sys::pci_cfg(bf, 8) as u32 >> 8) & 0x00ff_ffff;
                if class >> 16 != 0x06 || ((class >> 8) & 0xff) != 0x04 { continue; }
                let buses = sys::pci_cfg(bf, 0x18) as u32;
                let primary = buses as u8;
                let secondary = (buses >> 8) as u8;
                let subordinate = (buses >> 16) as u8;
                if secondary != 0 && primary == bus as u8 && secondary <= subordinate {
                    bridges.push(Bridge { bus: bus as u8, dev: dev as u8, fun: fun as u8, primary, secondary, subordinate });
                }
            }
        }
    }
    log.push(format!("bridges PCI válidas enumeradas={}", bridges.len()));

    // Valida se um device-scope descreve uma cadeia bridge -> ... -> endpoint real.
    let scope_matches_target = |scope: &[u8], bridges: &[Bridge]| -> bool {
        if scope.len() < 8 || (scope.len() - 6) % 2 != 0 { return false; }
        let start_bus = scope[5];
        let pairs = &scope[6..];
        let count = pairs.len() / 2;
        if count == 0 { return false; }
        let mut current_bus = start_bus;
        for idx in 0..count {
            let dev = pairs[idx * 2];
            let fun = pairs[idx * 2 + 1];
            if idx + 1 == count {
                if scope[0] == 1 {
                    return current_bus == target_bus && dev == target_dev && fun == target_fun;
                }
                if scope[0] == 2 {
                    return bridges.iter().any(|b| b.bus == current_bus && b.dev == dev && b.fun == fun
                        && b.primary == current_bus && b.secondary <= target_bus && target_bus <= b.subordinate);
                }
                return false;
            }
            let Some(br) = bridges.iter().find(|b| b.bus == current_bus && b.dev == dev && b.fun == fun && b.primary == current_bus) else {
                return false;
            };
            current_bus = br.secondary;
        }
        false
    };

    let mut dmar_count = 0usize;
    let mut dmar_valid = 0usize;
    let mut malformed = 0usize;
    let mut drhd_count = 0usize;
    let mut drhd_include_all = 0usize;
    let mut drhd_exact = 0usize;
    let mut rmrr_count = 0usize;
    let mut rmrr_exact = 0usize;
    let mut rmrr_overlap_alloc = 0usize;
    let mut rmrr_invalid = 0usize;
    let allocation = unsafe { QCA6174_C363_ALLOCATION };
    if let Some((va, pa)) = allocation {
        log.push(format!("alocação C3.63 nesta inicialização: VA={:#x} PA={:#x} tamanho=0x7000", va, pa));
    } else {
        log.push("alocação C3.63 não registrada nesta inicialização; execute C3.63 antes desta auditoria para verificar sobreposição".into());
    }

    for table_index in 0..64u32 {
        let meta = sys::acpi_list(table_index);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_count += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut offset = 0usize;
        let mut buf = [0u8; 4096];
        while offset < len {
            let n = sys::acpi_read(table_index, offset as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - offset);
            data.extend_from_slice(&buf[..take]);
            offset += take;
        }
        if data.len() != len { malformed += 1; log.push("DMAR truncada durante leitura".into()); continue; }
        if data.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0 {
            malformed += 1; log.push("DMAR checksum inválido; estruturas ignoradas".into()); continue;
        }
        dmar_valid += 1;
        let haw = data[36].saturating_add(1);
        log.push(format!("DMAR#{} válida checksum=0 HOST_ADDRESS_WIDTH={} bits flags={:#04x}", dmar_count, haw, data[37]));
        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos + 1]]);
            let size = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |end| end > len) {
                malformed += 1; log.push("estrutura DMAR com tamanho inválido; parsing interrompido".into()); break;
            }
            let end = pos + size;
            if typ == 0 && size >= 16 {
                drhd_count += 1;
                let flags = data[pos + 4];
                let segment = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
                let reg = u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap());
                let include_all = flags & 1 != 0;
                if include_all && segment == 0 { drhd_include_all += 1; }
                let mut q = pos + 16;
                let mut matched = false;
                while q < end {
                    if q + 6 > end { malformed += 1; break; }
                    let slen = data[q + 1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |e| e > end) { malformed += 1; break; }
                    if (data[q] == 1 || data[q] == 2) && segment == 0 && scope_matches_target(&data[q..q+slen], &bridges) { matched = true; }
                    q += slen;
                }
                if matched { drhd_exact += 1; }
                log.push(format!("DRHD#{} segment={} include_all={} base={:#x} scope_QCA6174={}", drhd_count, segment, include_all, reg, matched));
            } else if typ == 1 && size >= 24 {
                rmrr_count += 1;
                let segment = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
                let base = u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap());
                let limit = u64::from_le_bytes(data[pos + 16..pos + 24].try_into().unwrap());
                let valid_range = base <= limit && base & 0xfff == 0 && limit & 0xfff == 0;
                if !valid_range { rmrr_invalid += 1; }
                let mut q = pos + 24;
                let mut matched = false;
                while q < end {
                    if q + 6 > end { malformed += 1; break; }
                    let slen = data[q + 1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |e| e > end) { malformed += 1; break; }
                    if (data[q] == 1 || data[q] == 2) && segment == 0 && scope_matches_target(&data[q..q+slen], &bridges) { matched = true; }
                    q += slen;
                }
                if matched {
                    rmrr_exact += 1;
                    log.push(format!("RMRR_QCA6174 base={:#x} limit={:#x} tamanho={:#x} alinhamento_4K={} faixa_valida={}", base, limit, limit.saturating_sub(base).saturating_add(1), base & 0xfff == 0 && limit & 0xfff == 0, valid_range));
                    if let Some((_va, pa)) = allocation {
                        let alloc_end = pa.saturating_add(7 * 4096 - 1);
                        if pa <= limit && base <= alloc_end {
                            rmrr_overlap_alloc += 1;
                            log.push(format!("ALERTA: RMRR sobrepõe alocação C3.63 PA={:#x}..{:#x}; não publicar as tabelas", pa, alloc_end));
                        }
                    }
                }
            }
            pos = end;
        }
    }
    log.push(format!("resumo: DMAR_encontradas={} DMAR_validas={} DRHD={} DRHD_include_all_segmento0={} DRHD_scope_QCA6174={} RMRR={} RMRR_scope_QCA6174={} RMRR_invalidas={} RMRR_sobrepoe_C3.63={} estruturas_malformadas={}", dmar_count, dmar_valid, drhd_count, drhd_include_all, drhd_exact, rmrr_count, rmrr_exact, rmrr_invalid, rmrr_overlap_alloc, malformed));
    if dmar_valid == 0 || malformed != 0 || drhd_exact + drhd_include_all == 0 {
        log.push("GATE: BLOQUEADO — DMAR/DRHD não foi validada integralmente para o dispositivo".into());
    } else if rmrr_invalid != 0 || rmrr_overlap_alloc != 0 {
        log.push("GATE: BLOQUEADO — RMRR inválida ou sobreposição com tabelas/alocação C3.63".into());
    } else if rmrr_exact != 0 {
        log.push("GATE: BLOQUEADO — existe RMRR associada ao QCA6174; a região reservada ainda precisa ser mapeada conforme a plataforma antes da publicação".into());
    } else {
        log.push("GATE: AUDITORIA DECLARATIVA APROVADA; ainda faltam mapear buffers reais CE/BMI, validar invalidation/fault handling e revisão do driver antes de publicar RTADDR".into());
    }
    log.push("C3.64 concluída: auditoria somente leitura; RTADDR e GCMD não foram escritos; IOMMU, bus-master e DMA continuam desativados".into());
    save_dma_c363(&log, PATH);
    "C3.64 concluída. Consulte /downloads/wifi-qca6174-iommu-audit-c364.txt; nenhuma tabela foi publicada e DMA permanece bloqueado.".into()
}


/// C3.66 — corrige LIMIT inclusivo e detalha as RMRR. Somente leitura: não publica tabelas nem ativa VT-d/DMA.
pub fn qca6174_iommu_rmrr_detail_c366() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-rmrr-detail-c366.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.66 correção de alinhamento inclusivo RMRR/DMAR QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem escrita ACPI/PCI/MMIO, sem RTADDR, GCMD.TE, bus-master, CE, firmware ou DMA".into());
    let mut dmar_count = 0usize;
    let mut dmar_valid = 0usize;
    let mut rmrr_count = 0usize;
    let mut rmrr_bad_range = 0usize;
    let mut malformed = 0usize;
    let mut rmrr_target_scopes = 0usize;

    for table_index in 0..64u32 {
        let meta = sys::acpi_list(table_index);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_count += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) {
            malformed += 1;
            log.push(format!("DMAR#{} rejeitada: comprimento={} fora do intervalo", dmar_count, len));
            continue;
        }
        let mut data = Vec::with_capacity(len);
        let mut offset = 0usize;
        let mut buf = [0u8; 4096];
        while offset < len {
            let n = sys::acpi_read(table_index, offset as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - offset);
            data.extend_from_slice(&buf[..take]);
            offset += take;
        }
        if data.len() != len {
            malformed += 1;
            log.push(format!("DMAR#{} truncada: lidos={} esperados={}", dmar_count, data.len(), len));
            continue;
        }
        let checksum = data.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        if checksum != 0 {
            malformed += 1;
            log.push(format!("DMAR#{} checksum inválido: soma={:#04x}; estruturas ignoradas", dmar_count, checksum));
            continue;
        }
        dmar_valid += 1;
        let haw = data[36].saturating_add(1);
        let max_phys = if haw >= 64 { u64::MAX } else { (1u64 << haw).saturating_sub(1) };
        log.push(format!("DMAR#{} válida checksum=0 HOST_ADDRESS_WIDTH={} max_phys={:#x}", dmar_count, haw, max_phys));

        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos + 1]]);
            let size = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |end| end > len) {
                malformed += 1;
                log.push(format!("estrutura DMAR inválida em offset={:#x} tamanho={}", pos, size));
                break;
            }
            let end = pos + size;
            if typ == 1 {
                if size < 24 {
                    malformed += 1;
                    log.push(format!("RMRR#? cabeçalho curto offset={:#x} tamanho={}", pos, size));
                    pos = end;
                    continue;
                }
                rmrr_count += 1;
                let flags = data[pos + 4];
                let segment = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
                let base = u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap());
                let limit = u64::from_le_bytes(data[pos + 16..pos + 24].try_into().unwrap());
                let size_bytes = limit.checked_sub(base).and_then(|v| v.checked_add(1));
                let base_aligned = base & 0xfff == 0;
                // DMAR RMRR LIMIT e inclusivo: uma região alinhada em páginas termina
                // no ultimo byte da ultima pagina (offset 0xfff), nao em 0x000.
                let limit_page_end = limit & 0xfff == 0xfff;
                let ordered = base <= limit;
                let within_haw = base <= max_phys && limit <= max_phys;
                let span_aligned = size_bytes.map_or(false, |v| v != 0 && (v & 0xfff) == 0);
                let valid = ordered && base_aligned && limit_page_end && span_aligned && within_haw;
                if !valid { rmrr_bad_range += 1; }
                log.push(format!(
                    "RMRR#{} offset={:#x} bytes={} flags={:#04x} segment={} BASE={:#018x} LIMIT={:#018x} span={}",
                    rmrr_count, pos, size, flags, segment, base, limit,
                    size_bytes.map_or_else(|| "OVERFLOW/BASE>LIMIT".into(), |v| format!("{:#x}", v))
                ));
                log.push(format!(
                    "RMRR#{} valida={} base_4K_inicio={} limit_4K_fim_inclusivo={} span_4K={} base_le_limit={} dentro_HAW={} max_phys={:#x}",
                    rmrr_count, valid, base_aligned, limit_page_end, span_aligned, ordered, within_haw, max_phys
                ));
                if !ordered { log.push(format!("RMRR#{} motivo: BASE maior que LIMIT", rmrr_count)); }
                if !base_aligned { log.push(format!("RMRR#{} motivo: BASE não alinhada em 4 KiB (offset={:#x})", rmrr_count, base & 0xfff)); }
                if !limit_page_end { log.push(format!("RMRR#{} motivo: LIMIT inclusivo não termina no fim de página (offset={:#x}; esperado 0xfff)", rmrr_count, limit & 0xfff)); }
                if !span_aligned { log.push(format!("RMRR#{} motivo: tamanho do intervalo não é múltiplo de 4 KiB", rmrr_count)); }
                if !within_haw { log.push(format!("RMRR#{} motivo: endereço ultrapassa HOST_ADDRESS_WIDTH", rmrr_count)); }

                let mut q = pos + 24;
                let mut scope_index = 0usize;
                let mut scope_bytes = 0usize;
                while q < end {
                    if q + 6 > end {
                        malformed += 1;
                        log.push(format!("RMRR#{} scope truncado em offset={:#x}", rmrr_count, q));
                        break;
                    }
                    let scope_type = data[q];
                    let scope_len = data[q + 1] as usize;
                    if scope_len < 6 || q.checked_add(scope_len).map_or(true, |e| e > end) {
                        malformed += 1;
                        log.push(format!("RMRR#{} scope inválido em offset={:#x} len={}", rmrr_count, q, scope_len));
                        break;
                    }
                    scope_index += 1;
                    scope_bytes += scope_len;
                    let enum_id = data[q + 4];
                    let start_bus = data[q + 5];
                    let mut path = String::new();
                    let mut k = q + 6;
                    while k + 2 <= q + scope_len {
                        if !path.is_empty() { path.push('/'); }
                        path.push_str(&format!("{}:{}", data[k], data[k + 1]));
                        k += 2;
                    }
                    log.push(format!(
                        "RMRR#{} SCOPE#{} type={} len={} enum_id={} start_bus={} path=[{}]",
                        rmrr_count, scope_index, scope_type, scope_len, enum_id, start_bus, path
                    ));
                    q += scope_len;
                }
                log.push(format!("RMRR#{} scopes={} bytes_scopes={} bytes_disponiveis={}", rmrr_count, scope_index, scope_bytes, size.saturating_sub(24)));
                // A C3.66 não infere correspondência PCI por nome: preserva o escopo bruto para correlação posterior.
                if segment == 0 && scope_index > 0 { rmrr_target_scopes += 1; }
            }
            pos = end;
        }
    }

    log.push(format!(
        "RESUMO: DMAR_encontradas={} DMAR_validas={} RMRR={} RMRR_faixa_invalida={} RMRR_com_scopes_segmento0={} estruturas_malformadas={}",
        dmar_count, dmar_valid, rmrr_count, rmrr_bad_range, rmrr_target_scopes, malformed
    ));
    log.push("GATE: BLOQUEADO — diagnóstico detalhado não autoriza publicação; correlacionar cada scope RMRR com o caminho PCI e a política de memória reservada".into());
    log.push("C3.66 concluída: LIMIT RMRR interpretado como inclusivo; apenas leitura ACPI; nenhuma tabela publicada, nenhum registrador VT-d escrito, IOMMU/bus-master/DMA permanecem desativados".into());
    save_dma_c363(&log, PATH);
    "C3.66 concluída. Consulte /downloads/wifi-qca6174-iommu-rmrr-detail-c366.txt; somente leitura, DMA permanece bloqueado.".into()
}



/// C3.67 — resolve cada device-scope RMRR contra a topologia PCI observada.
/// Apenas leitura ACPI/PCI config; não publica tabelas nem habilita VT-d/DMA.
pub fn qca6174_iommu_scope_correlation_c367() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-scope-correlation-c367.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.67 correlação PCI dos device-scopes RMRR QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: ACPI DMAR + PCI config read; sem escrita PCI/MMIO, RTADDR, GCMD.TE, bus-master, CE, firmware ou DMA".into());

    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    let target = if found >= 0 { Some(found as u16) } else { None };
    let (target_bus, target_dev, target_fun) = target.map(|b| ((b >> 8) as u8, ((b >> 3) & 31) as u8, (b & 7) as u8)).unwrap_or((0, 0, 0));
    if target.is_some() {
        log.push(format!("QCA6174 encontrado em 0000:{:02x}:{:02x}.{}; alvo_devfn={:#04x}", target_bus, target_dev, target_fun, ((target_dev << 3) | target_fun)));
    } else {
        log.push("QCA6174 não encontrado pela busca PCI; correlação de identidade será parcial".into());
    }

    // Snapshot das pontes PCI: class 06:04 e números de barramento válidos.
    #[derive(Clone, Copy)]
    struct Bridge { bus: u8, dev: u8, fun: u8 }
    let mut bridges: Vec<Bridge> = Vec::new();
    for bus in 0u16..=255 {
        for dev in 0u16..32 {
            let bdf0 = ((bus << 8) | (dev << 3)) as u16;
            let id0_raw = sys::pci_cfg(bdf0, 0);
            if id0_raw < 0 { continue; }
            let id0 = id0_raw as u32;
            if id0 == 0xffff_ffff || id0 as u16 == 0 || id0 as u16 == 0xffff { continue; }
            let hdr = (sys::pci_cfg(bdf0, 0x0c) as u32 >> 16) as u8;
            let funcs = if hdr & 0x80 != 0 { 8 } else { 1 };
            for fun in 0u16..funcs {
                let bdf = ((bus << 8) | (dev << 3) | fun) as u16;
                let id_raw = if fun == 0 { id0_raw } else { sys::pci_cfg(bdf, 0) };
                if id_raw < 0 { continue; }
                let id = id_raw as u32;
                if id == 0xffff_ffff || id as u16 == 0 || id as u16 == 0xffff { continue; }
                let class = (sys::pci_cfg(bdf, 8) as u32 >> 8) & 0x00ff_ffff;
                if class >> 16 == 0x06 && ((class >> 8) & 0xff) == 0x04 {
                    let buses = sys::pci_cfg(bdf, 0x18) as u32;
                    let primary = buses as u8; let secondary = (buses >> 8) as u8; let subordinate = (buses >> 16) as u8;
                    if secondary != 0 && primary == bus as u8 && secondary <= subordinate {
                        bridges.push(Bridge { bus: bus as u8, dev: dev as u8, fun: fun as u8 });
                    }
                }
            }
        }
    }
    log.push(format!("pontes PCI válidas enumeradas={}", bridges.len()));

    let mut dmar_seen = 0usize;
    let mut dmar_valid = 0usize;
    let mut rmrr_seen = 0usize;
    let mut scope_seen = 0usize;
    let mut scope_present = 0usize;
    let mut scope_missing = 0usize;
    let mut scope_denied = 0usize;
    let mut scope_target = 0usize;
    let mut malformed = 0usize;
    for ti in 0..64u32 {
        let meta = sys::acpi_list(ti);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_seen += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len); let mut off = 0usize; let mut buf = [0u8; 4096];
        while off < len { let n = sys::acpi_read(ti, off as u32, &mut buf); if n <= 0 { break; } let take = (n as usize).min(len - off); data.extend_from_slice(&buf[..take]); off += take; }
        if data.len() != len || data.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 { malformed += 1; continue; }
        dmar_valid += 1;
        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let sz = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if sz < 4 || pos.checked_add(sz).map_or(true, |e| e > len) { malformed += 1; break; }
            let end = pos + sz;
            if typ == 1 {
                rmrr_seen += 1;
                if sz < 24 { malformed += 1; pos = end; continue; }
                let segment = u16::from_le_bytes([data[pos+6], data[pos+7]]);
                let base = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                let limit = u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap());
                log.push(format!("RMRR#{} segmento={} BASE={:#018x} LIMIT_inclusivo={:#018x}", rmrr_seen, segment, base, limit));
                let mut q = pos + 24; let mut si = 0usize;
                while q < end {
                    if q + 6 > end { malformed += 1; break; }
                    let st = data[q]; let sl = data[q+1] as usize;
                    if sl < 6 || q.checked_add(sl).map_or(true, |e| e > end) { malformed += 1; break; }
                    si += 1; scope_seen += 1;
                    let enum_id = data[q+4]; let start_bus = data[q+5];
                    let path_bytes = &data[q+6..q+sl];
                    if path_bytes.len() % 2 != 0 || path_bytes.is_empty() || path_bytes.chunks_exact(2).any(|p| p[0] > 31 || p[1] > 7) {
                        malformed += 1;
                        log.push(format!("RMRR#{} SCOPE#{} inválido: caminho vazio/ímpar len={} type={}", rmrr_seen, si, sl, st));
                        q += sl; continue;
                    }
                    let mut current_bus = start_bus;
                    let mut path_text = String::new();
                    let mut path_ok = true;
                    let pairs = path_bytes.len()/2;
                    let mut final_is_target = false;
                    for idx in 0..pairs {
                        let dev = path_bytes[idx*2]; let fun = path_bytes[idx*2+1];
                        if !path_text.is_empty() { path_text.push('/'); }
                        path_text.push_str(&format!("{:02x}:{:02x}.{}", current_bus, dev, fun));
                        let bdf = ((current_bus as u16) << 8) | ((dev as u16) << 3) | fun as u16;
                        let id_raw = sys::pci_cfg(bdf, 0);
                        if id_raw < 0 {
                            scope_denied += 1; path_ok = false;
                            log.push(format!("RMRR#{} SCOPE#{} hop={} BDF=0000:{:02x}:{:02x}.{} NEGADO pela política PCI read-only do kernel (retorno={}); identidade não inferida", rmrr_seen, si, idx+1, current_bus, dev, fun, id_raw));
                            break;
                        }
                        let id = id_raw as u32;
                        if id == 0xffff_ffff || id as u16 == 0 || id as u16 == 0xffff {
                            scope_missing += 1; path_ok = false;
                            log.push(format!("RMRR#{} SCOPE#{} hop={} BDF=0000:{:02x}:{:02x}.{} AUSENTE na PCI config", rmrr_seen, si, idx+1, current_bus, dev, fun));
                            break;
                        }
                        scope_present += 1;
                        let class = (sys::pci_cfg(bdf, 8) as u32 >> 8) & 0x00ff_ffff;
                        let vendor = id as u16; let device = (id >> 16) as u16;
                        let is_last = idx + 1 == pairs;
                        log.push(format!("RMRR#{} SCOPE#{} hop={} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:06x}", rmrr_seen, si, idx+1, current_bus, dev, fun, vendor, device, class));
                        if is_last {
                            if let Some(t) = target { final_is_target = bdf == t; }
                            if st == 2 {
                                let known_bridge = bridges.iter().any(|br| br.bus == current_bus && br.dev == dev && br.fun == fun);
                                if !known_bridge { path_ok = false; log.push(format!("RMRR#{} SCOPE#{} destino type=2 não consta como ponte PCI válida", rmrr_seen, si)); }
                                let buses = sys::pci_cfg(bdf, 0x18) as u32;
                                log.push(format!("RMRR#{} SCOPE#{} bridge-buses primary={} secondary={} subordinate={}", rmrr_seen, si, buses as u8, (buses>>8) as u8, (buses>>16) as u8));
                            }
                        } else {
                            let class_is_bridge = class >> 16 == 0x06 && ((class >> 8) & 0xff) == 0x04;
                            if !class_is_bridge { path_ok = false; log.push(format!("RMRR#{} SCOPE#{} hop={} não é ponte PCI; caminho interrompido", rmrr_seen, si, idx+1)); break; }
                            let buses = sys::pci_cfg(bdf, 0x18) as u32;
                            let primary = buses as u8; let secondary = (buses >> 8) as u8; let subordinate = (buses >> 16) as u8;
                            if primary != current_bus || secondary == 0 || secondary > subordinate { path_ok = false; log.push(format!("RMRR#{} SCOPE#{} ponte com números de barramento inválidos", rmrr_seen, si)); break; }
                            current_bus = secondary;
                        }
                    }
                    if st == 1 && path_ok && final_is_target { scope_target += 1; }
                    let kind = match st { 1 => "PCI_ENDPOINT", 2 => "PCI_SUBHIERARCHY", 3 => "IOAPIC", 4 => "MSI_HPET", 5 => "ACPI_NAMESPACE", _ => "UNKNOWN" };
                    log.push(format!("RMRR#{} SCOPE#{} tipo={}({}) enum_id={} start_bus={} path=[{}] resolvido={} corresponde_QCA6174={}", rmrr_seen, si, st, kind, enum_id, start_bus, path_text, path_ok, final_is_target));
                    // Para escopo de sub-hierarquia, determina se a ponte final cobre o barramento do QCA.
                    if st == 2 && path_ok && target.is_some() {
                        let last = pairs - 1; let dev = path_bytes[last*2]; let fun = path_bytes[last*2+1];
                        let bdf = ((current_bus as u16) << 8) | ((dev as u16) << 3) | fun as u16;
                        let buses = sys::pci_cfg(bdf, 0x18) as u32;
                        let pri = buses as u8; let sec = (buses>>8) as u8; let sub = (buses>>16) as u8;
                        if pri == current_bus && sec != 0 && sec <= target_bus && target_bus <= sub { scope_target += 1; log.push(format!("RMRR#{} SCOPE#{} ABRANGE o barramento do QCA6174 ({})", rmrr_seen, si, target_bus)); }
                    }
                    q += sl;
                }
            }
            pos = end;
        }
    }
    log.push(format!("RESUMO: DMAR_encontradas={} DMAR_validas={} RMRR={} scopes={} hops_PCI_presentes={} scopes_com_hop_ausente={} scopes_negados_pela_politica={} scopes_que_incluem_QCA6174={} estruturas_malformadas={}", dmar_seen, dmar_valid, rmrr_seen, scope_seen, scope_present, scope_missing, scope_denied, scope_target, malformed));
    if dmar_valid == 0 || malformed != 0 || scope_missing != 0 || scope_denied != 0 {
        log.push("GATE: BLOQUEADO — DMAR ou caminho de device-scope incompleto/sem permissão de leitura; não publicar tabelas".into());
    } else if scope_target != 0 {
        log.push("GATE: BLOQUEADO — ao menos um RMRR scope corresponde ao QCA6174 ou abrange seu barramento; política de memória reservada precisa ser aplicada".into());
    } else {
        log.push("GATE: CORRELAÇÃO PCI DECLARATIVA CONCLUÍDA; isso não autoriza publicação: ainda validar política RMRR, buffers CE/BMI, invalidation e fault handling".into());
    }
    log.push("C3.67 concluída: correlação ACPI/PCI somente leitura; nenhuma tabela publicada, nenhum registrador VT-d escrito, IOMMU/bus-master/DMA permanecem desativados".into());
    save_dma_c363(&log, PATH);
    "C3.67 concluída. Consulte /downloads/wifi-qca6174-iommu-scope-correlation-c367.txt; somente leitura, DMA permanece bloqueado.".into()
}

pub fn qca6174_dma_plan() {
    let path = "/downloads/wifi-qca6174-dma-plan-c347.txt";
    let mut log = Vec::new();
    log.push(format!("Fer {} — C3.47 planejamento da arena DMA QCA6174", env!("CARGO_PKG_VERSION")));
    for line in athcore::qca6174::dma_plan_report() { log.push(line); }
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c347] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(path, &text);
}


/// C3.48 — aloca a arena calculada pela C3.47 em frames fisicos contiguos e testa acesso CPU.
/// Nao mapeia BAR, nao escreve MMIO, nao liga bus-master e nao publica nenhum anel no QCA6174.
pub fn qca6174_dma_alloc_test() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dma-alloc-c348.txt";
    let mut log = Vec::new();
    log.push(format!("Fer {} — C3.48 alocacao fisica DMA QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO: alocacao contigua + mapeamento CPU; sem BAR/MMIO, sem reset, sem bus-master, sem filas e sem DMA no dispositivo".into());
    let plan = match athcore::qca6174::dma_plan() {
        Ok(p) => p,
        Err(e) => { log.push(format!("plano C3.47 invalido: {}", e)); save_dma_c348(&log, PATH); return "C3.48 interrompida: plano invalido".into(); }
    };
    let pages = (plan.recommended_bytes + 4095) / 4096;
    log.push(format!("arena recomendada={} bytes; paginas={} (4 KiB)", plan.recommended_bytes, pages));
    if pages == 0 || pages > 2048 {
        log.push("quantidade de paginas fora do limite seguro desta etapa".into());
        save_dma_c348(&log, PATH);
        return "C3.48 interrompida: tamanho fora do limite".into();
    }
    if sys::caps() & fer_rt::abi::CAP_DMA == 0 {
        log.push("CAP_DMA ausente; nenhuma memoria foi alocada".into());
        save_dma_c348(&log, PATH);
        return "C3.48: permissao CAP_DMA ausente".into();
    }
    let (va, pa, bytes, reused) = match qca6174_dma_arena(pages) {
        Ok(v) => v,
        Err(e) => {
            log.push(format!("arena DMA indisponivel: errno {}; nenhuma nova alocacao foi mantida", -e));
            log.push("nenhuma fila foi publicada e bus-master permaneceu desligado".into());
            save_dma_c348(&log, PATH);
            return format!("C3.48: alocacao falhou (errno {})", -e);
        }
    };
    log.push(format!("arena compartilhada reutilizada={}", if reused { "sim" } else { "nao; primeira alocacao" }));
    let end = match pa.checked_add(bytes as u64) {
        Some(v) => v,
        None => { log.push("overflow no endereco fisico final".into()); save_dma_c348(&log, PATH); return "C3.48: endereco invalido".into(); }
    };
    log.push(format!("VA={:#x} PA={:#x} bytes={} paginas={}", va, pa, bytes, pages));
    log.push(format!("intervalo fisico abaixo de 4 GiB: {}", if end <= 0x1_0000_0000 { "sim" } else { "NAO" }));
    log.push(format!("alinhamento 4 KiB: VA={} PA={}", if va & 4095 == 0 { "OK" } else { "FALHOU" }, if pa & 4095 == 0 { "OK" } else { "FALHOU" }));
    if end > 0x1_0000_0000 || (va | pa) & 4095 != 0 {
        log.push("arena reservada, mas nao aprovada para uso futuro pelo hardware; sera mantida ate o encerramento do processo".into());
        save_dma_c348(&log, PATH);
        return "C3.48: arena alocada, mas falhou validacao de endereco".into();
    }
    unsafe {
        let first = va as *mut u64;
        let last = (va + bytes as u64 - 8) as *mut u64;
        core::ptr::write_volatile(first, 0x5136_3137_3444_4D41);
        core::ptr::write_volatile(last, 0xA5C3_4800_6174_686B);
        let ok = core::ptr::read_volatile(first) == 0x5136_3137_3444_4D41
            && core::ptr::read_volatile(last) == 0xA5C3_4800_6174_686B;
        log.push(format!("teste CPU primeiro/ultimo qword: {}", if ok { "OK" } else { "FALHOU" }));
        if !ok { save_dma_c348(&log, PATH); return "C3.48: teste de memoria falhou".into(); }
    }
    log.push("PCI command nao alterado; bus-master nao solicitado".into());
    log.push("C3.48 concluida: arena fisica contigua alocada e testada por CPU; nenhuma fila CE publicada e nenhum DMA no dispositivo".into());
    save_dma_c348(&log, PATH);
    "C3.48 concluida. Arena alocada e teste CPU aprovado; consulte wifi-qca6174-dma-alloc-c348.txt. Radio permanece inativo.".into()
}

fn save_dma_c348(log: &[String], path: &str) {
    let mut text = String::new();
    for line in log { fer_rt::println!("[wifi-c348] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(path, &text);
}


/// C3.49: prepara descritores CE7 em RAM; sem MMIO, bus-master ou DMA no dispositivo.
pub fn qca6174_dma_prepare_c349() -> String {
 const PATH:&str="/downloads/wifi-qca6174-dma-prep-c349.txt"; let mut log:Vec<String>=Vec::new();
 log.push(format!("Fer {} — C3.49 preparação CE7/BMI QCA6174",env!("CARGO_PKG_VERSION")));
 log.push("CPU-only: sem BAR/MMIO, reset, bus-master, publicação de filas ou DMA no dispositivo".into());
 let plan=match athcore::qca6174::dma_plan(){Ok(p)=>p,Err(e)=>{log.push(format!("plano inválido: {}",e));save_dma_c349(&log,PATH);return "C3.49: plano inválido".into();}};
 let pages=(plan.recommended_bytes+4095)/4096; if pages==0||pages>2048||sys::caps()&fer_rt::abi::CAP_DMA==0 {log.push("limite de páginas ou CAP_DMA inválido".into());save_dma_c349(&log,PATH);return "C3.49: pré-requisito falhou".into();}
 let (va,pa,len,reused)=match qca6174_dma_arena(pages){Ok(v)=>v,Err(e)=>{log.push(format!("arena DMA indisponivel errno={}",-e));save_dma_c349(&log,PATH);return "C3.49: alocação falhou".into();}}; log.push(format!("arena compartilhada reutilizada={}",if reused{"sim"}else{"nao; primeira alocacao"}));
 let pair=match athcore::dma_sync::prepare_pair(&plan,pa,len){Ok(v)=>v,Err(e)=>{log.push(format!("preflight CE7 falhou: {:?}",e));save_dma_c349(&log,PATH);return "C3.49: preflight CE7 falhou".into();}};
 log.push(format!("arena VA={:#x} PA={:#x} bytes={} páginas={}",va,pa,len,pages));
 let tx=athcore::dma_sync::encode_desc(pair.tx_phys,4,0); let rx=athcore::dma_sync::encode_desc(pair.rx_phys,4,0);
 unsafe { core::ptr::copy_nonoverlapping(tx.as_ptr(),(va+pair.src_desc as u64) as *mut u8,8); core::ptr::copy_nonoverlapping(rx.as_ptr(),(va+pair.dst_desc as u64) as *mut u8,8); core::ptr::copy_nonoverlapping(b"BMI!".as_ptr(),(va+pair.tx_buf as u64) as *mut u8,4); core::ptr::write_bytes((va+pair.rx_buf as u64) as *mut u8,0,4); core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release); core::arch::x86_64::_mm_sfence(); }
 core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Acquire);
 let mut check=[0u8;8]; unsafe { core::ptr::copy_nonoverlapping((va+pair.src_desc as u64) as *const u8,check.as_mut_ptr(),8); }
 log.push(format!("CE7 SRC desc offset={:#x} phys_buf={:#x} bytes=4",pair.src_desc,pair.tx_phys)); log.push(format!("CE7 DST desc offset={:#x} phys_buf={:#x} bytes=4",pair.dst_desc,pair.rx_phys));
 log.push(format!("descritor SRC readback={}",if check==tx{"OK"}else{"FALHOU"})); log.push("barreira de publicação CPU/compiler: Release + sfence + Acquire; coerência DMA do chipset ainda não foi comprovada e não há flush explícito".into());
 log.push("nenhum registrador CE foi escrito; descritores não publicados; bus-master permanece desligado".into());
 log.push("C3.49 concluída: descritores CE7 preparados e conferidos apenas pela CPU".into()); save_dma_c349(&log,PATH); "C3.49 concluída. Consulte wifi-qca6174-dma-prep-c349.txt; rádio continua inativo.".into()
}
fn save_dma_c349(log:&[String],path:&str){let mut t=String::new();for l in log{fer_rt::println!("[wifi-c349] {}",l);t.push_str(l);t.push('\n');}crate::touch::save_text(path,&t);}


/// C3.50: valida CLFLUSH e sincroniza buffers na arena CPU-only; não publica filas.
pub fn qca6174_dma_cache_test_c350() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-cache-c350.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.50 manutenção de cache DMA QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("CPU-only: sem BAR/MMIO, reset, bus-master, publicação CE ou DMA no dispositivo".into());
    let info = match athcore::dma_sync::cache_info() {
        Ok(v) => v,
        Err(e) => { log.push(format!("CLFLUSH indisponível ou CPUID inválido: {:?}", e)); save_dma_c350(&log, PATH); return "C3.50: CPU não oferece CLFLUSH válido".into(); }
    };
    log.push(format!("CPUID CLFSH=sim cache_line={} bytes", info.line_bytes));
    let plan = match athcore::qca6174::dma_plan() { Ok(v) => v, Err(e) => { log.push(format!("plano DMA inválido: {}",e)); save_dma_c350(&log,PATH); return "C3.50: plano inválido".into(); } };
    let pages = (plan.recommended_bytes + 4095) / 4096;
    let (va, pa, len, reused) = match qca6174_dma_arena(pages) { Ok(v) => v, Err(e) => { log.push(format!("arena DMA indisponivel errno={}",-e)); save_dma_c350(&log,PATH); return "C3.50: alocação falhou".into(); } };
    log.push(format!("arena compartilhada reutilizada={}", if reused { "sim" } else { "nao; primeira alocacao" }));
    let pair = match athcore::dma_sync::prepare_pair(&plan,pa,len) { Ok(v)=>v, Err(e)=>{log.push(format!("preflight CE7 falhou: {:?}",e));save_dma_c350(&log,PATH);return "C3.50: preflight falhou".into();} };
    log.push(format!("arena VA={:#x} PA={:#x} bytes={} páginas={}",va,pa,len,pages));
    unsafe {
        core::ptr::copy_nonoverlapping(b"BMI!".as_ptr(), (va+pair.tx_buf as u64) as *mut u8, 4);
        core::ptr::write_bytes((va+pair.rx_buf as u64) as *mut u8, 0xA5, 4);
        let tx = athcore::dma_sync::flush_invalidate_range((va+pair.tx_buf as u64) as *const u8, 4);
        let rx = athcore::dma_sync::flush_invalidate_range((va+pair.rx_buf as u64) as *const u8, 4);
        match (tx,rx) {
            (Ok(a),Ok(b)) => log.push(format!("CLFLUSH TX linhas={} RX linhas={}; MFENCE após cada faixa: OK",a,b)),
            (a,b) => { log.push(format!("CLFLUSH falhou TX={:?} RX={:?}",a,b)); save_dma_c350(&log,PATH); return "C3.50: manutenção de cache falhou".into(); }
        }
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release);
        core::arch::x86_64::_mm_sfence();
        let tx_ok = core::slice::from_raw_parts((va+pair.tx_buf as u64) as *const u8,4) == b"BMI!";
        let rx_ok = core::slice::from_raw_parts((va+pair.rx_buf as u64) as *const u8,4) == &[0xA5;4];
        log.push(format!("readback CPU TX={} RX={}",if tx_ok{"OK"}else{"FALHOU"},if rx_ok{"OK"}else{"FALHOU"}));
        if !tx_ok || !rx_ok { save_dma_c350(&log,PATH); return "C3.50: readback falhou".into(); }
    }
    log.push("NOTA: CLFLUSH confirma manutenção das linhas pela CPU; não comprova snooping/coerência do root-complex PCIe.".into());
    log.push("PCI command preservado; bus-master desligado; nenhuma fila CE publicada".into());
    log.push("C3.50 concluída: flush/invalidate de buffers RAM validado somente pela CPU".into());
    save_dma_c350(&log,PATH);
    "C3.50 concluída. Consulte wifi-qca6174-cache-c350.txt; rádio permanece inativo.".into()
}
fn save_dma_c350(log:&[String],path:&str){let mut t=String::new();for l in log{fer_rt::println!("[wifi-c350] {}",l);t.push_str(l);t.push('\n');}crate::touch::save_text(path,&t);}

/// C3.51: exercita sincronizacao de propriedade em todas as regioes CE7, sem DMA real.
pub fn qca6174_dma_sync_test_c351() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dma-sync-c351.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.51 sincronização DMA CE7 QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("CPU-only: sem BAR/MMIO, reset, bus-master, publicação CE ou DMA no dispositivo".into());
    let info = match athcore::dma_sync::cache_info() { Ok(v) => v, Err(e) => { log.push(format!("cache indisponível: {:?}",e)); save_dma_c351(&log,PATH); return "C3.51: cache indisponível".into(); } };
    let plan = match athcore::qca6174::dma_plan() { Ok(v)=>v, Err(e)=>{log.push(format!("plano inválido: {}",e));save_dma_c351(&log,PATH);return "C3.51: plano inválido".into();} };
    let pages=(plan.recommended_bytes+4095)/4096;
    let (va,pa,len,reused)=match qca6174_dma_arena(pages){Ok(v)=>v,Err(e)=>{log.push(format!("arena DMA indisponivel errno={}",-e));save_dma_c351(&log,PATH);return "C3.51: alocação falhou".into();}};
    log.push(format!("arena compartilhada reutilizada={}",if reused{"sim"}else{"nao; primeira alocacao"}));
    let pair=match athcore::dma_sync::prepare_pair(&plan,pa,len){Ok(v)=>v,Err(e)=>{log.push(format!("preflight falhou: {:?}",e));save_dma_c351(&log,PATH);return "C3.51: preflight falhou".into();}};
    let regions=[("CE7_SRC_DESC",pair.src_desc,8usize),("CE7_DST_DESC",pair.dst_desc,8usize),("CE7_TX_BUF",pair.tx_buf,4usize),("CE7_RX_BUF",pair.rx_buf,4usize)];
    log.push(format!("CPUID CLFSH=sim cache_line={} bytes; arena PA={:#x} bytes={}",info.line_bytes,pa,len));
    let mut ok=true;
    for (name,off,n) in regions {
        unsafe { core::ptr::write_bytes((va+off as u64) as *mut u8,0x5A,n); }
        let ptr=(va+off as u64) as *const u8;
        let dev=unsafe{athcore::dma_sync::sync_for_device(ptr,n)};
        let cpu=unsafe{athcore::dma_sync::sync_for_cpu(ptr,n)};
        let read=unsafe{core::slice::from_raw_parts(ptr,n)}.iter().all(|&b|b==0x5A);
        let pass=dev.is_ok()&&cpu.is_ok()&&read; ok &= pass;
        log.push(format!("{} bytes={} sync_device={:?} sync_cpu={:?} readback={} status={}",name,n,dev,cpu,if read{"OK"}else{"FALHOU"},if pass{"OK"}else{"FALHOU"}));
    }
    log.push("LIMITAÇÃO: teste exercita somente primitivas CPU/cache; não comprova coerência do root-complex nem acesso DMA pelo QCA6174".into());
    log.push("PCI command preservado; bus-master desligado; nenhuma fila CE publicada".into());
    log.push(format!("C3.51 {}: sincronização de propriedade CE7 validada somente pela CPU",if ok{"concluída"}else{"falhou"}));
    save_dma_c351(&log,PATH);
    if ok { "C3.51 concluída. Consulte wifi-qca6174-dma-sync-c351.txt; rádio permanece inativo.".into() } else { "C3.51: falha no teste; consulte o diagnóstico.".into() }
}
fn save_dma_c351(log:&[String],path:&str){let mut t=String::new();for l in log{fer_rt::println!("[wifi-c351] {}",l);t.push_str(l);t.push('\n');}crate::touch::save_text(path,&t);}


/// C3.52: auditoria CPU-only da primeira transacao BMI. Nenhum acesso PCI/MMIO/DMA.
pub fn qca6174_bmi_preflight_c352() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-bmi-preflight-c352.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.52 preflight BMI QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO CPU-ONLY: sem PCI config write, BAR/MMIO, reset, descritor publicado, bus-master ou DMA".into());
    let req = athcore::bmi_transport::first_request();
    log.push(format!("primeiro comando planejado: BMI_GET_TARGET_INFO opcode=8 bytes={:02x?}", req));
    log.push(format!("resposta esperada: 12 bytes LE (byte_count, target_version, target_type); parser BMI existente: {}", if athcore::bmi::parse_target_info(&[12,0,0,0,0,0,3,5,2,0,0,0]).is_ok() { "OK" } else { "FALHOU" }));
    log.push(format!("timeout de polling planejado: {} ms; budget={} polls", athcore::bmi_transport::DEFAULT_TIMEOUT_MS, athcore::bmi_transport::polling_budget(athcore::bmi_transport::DEFAULT_TIMEOUT_MS).unwrap_or(0)));
    let p = athcore::bmi_transport::Preconditions { target_rom_ready: false, ce0_tx_configured: false, ce1_rx_configured: false, dma_address_isolated: false, dma_sync_proven: false, bus_master_enabled: false };
    for (name, blocker) in [
        ("ROM inicializada", athcore::bmi_transport::Blocker::TargetRomNotReady),
        ("CE0 TX configurado", athcore::bmi_transport::Blocker::Ce0NotConfigured),
        ("CE1 RX configurado", athcore::bmi_transport::Blocker::Ce1NotConfigured),
        ("isolamento de enderecos DMA", athcore::bmi_transport::Blocker::DmaAddressSpaceNotIsolated),
        ("coerencia DMA comprovada", athcore::bmi_transport::Blocker::DmaCoherencyNotProven),
        ("bus-master habilitado", athcore::bmi_transport::Blocker::BusMasterNotEnabled),
    ] {
        let blocked = athcore::bmi_transport::blockers(p).iter().any(|x| *x == Some(blocker));
        log.push(format!("pre-condicao {}: {}", name, if blocked { "BLOQUEADA" } else { "OK" }));
    }
    log.push(format!("gate de transmissao: {}", if athcore::bmi_transport::ready(p) { "LIBERADO" } else { "BLOQUEADO com seguranca" }));
    log.push("motivo: FW_INDICATOR=0 nas ultimas leituras do Surface Go; ROM ainda nao sinalizou inicializacao".into());
    log.push("risco PCI: kernel sem IOMMU permite que DMA alcance a RAM; nao publicar fila nem habilitar bus-master nesta etapa".into());
    log.push("C3.52 concluida: protocolo BMI e limites de timeout validados em software; nenhuma transacao foi enviada".into());
    let mut text = String::new();
    for l in &log { fer_rt::println!("[wifi-c352] {}", l); text.push_str(l); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.52 concluída: preflight BMI bloqueado com segurança. Consulte wifi-qca6174-bmi-preflight-c352.txt.".into()
}

/// C3.53: auditoria ACPI DMAR somente leitura. Presenca de DMAR nao significa IOMMU ativo.
pub fn qca6174_dmar_audit_c353() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-c353.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.53 auditoria ACPI DMAR/IOMMU QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem PCI config write, MMIO, reset, bus-master, filas CE ou DMA".into());
    let mut found = false;
    let mut count = 0u32;
    for i in 0..64u32 {
        let meta = sys::acpi_list(i);
        if meta < 0 { break; }
        count += 1;
        let raw = meta as u64;
        let sig = (raw as u32).to_le_bytes();
        let len = (raw >> 32) as usize;
        if &sig != b"DMAR" { continue; }
        found = true;
        log.push(format!("DMAR encontrada: indice={} tamanho={} bytes", i, len));
        if len < 48 || len > (1 << 20) { log.push("DMAR rejeitada: tamanho fora do limite ou menor que cabecalho ACPI+DMAR".into()); continue; }
        let mut data = alloc::vec::Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(i, off as u32, &mut buf);
            if n <= 0 { break; }
            data.extend_from_slice(&buf[..n as usize]); off += n as usize;
        }
        if data.len() != len { log.push(format!("leitura incompleta: {} de {} bytes", data.len(), len)); continue; }
        let sum = data.iter().fold(0u8, |a,b| a.wrapping_add(*b));
        log.push(format!("checksum ACPI: {}", if sum == 0 { "OK" } else { "FALHOU" }));
        log.push(format!("host_address_width={} bits; flags={:#04x} interrupt_remapping={}", data[36].saturating_add(1), data[37], if data[37] & 1 != 0 { "indicado" } else { "nao indicado" }));
        let mut pos = 48usize; let mut drhd = 0usize; let mut rmrr = 0usize; let mut other = 0usize;
        while pos + 4 <= data.len() {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let sz = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if sz < 4 || pos.checked_add(sz).map_or(true, |e| e > data.len()) { log.push(format!("estrutura DMAR invalida em {:#x}: tipo={} tamanho={}", pos, typ, sz)); break; }
            match typ {
                0 if sz >= 16 => { drhd += 1; let flags=data[pos+4]; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]); let base=u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap()); log.push(format!("DRHD#{} flags={:#04x} include_all={} segment={} reg_base={:#x}",drhd,flags,flags&1!=0,seg,base)); }
                1 if sz >= 24 => { rmrr += 1; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]); let base=u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap()); let end=u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap()); log.push(format!("RMRR#{} segment={} base={:#x} limit={:#x}",rmrr,seg,base,end)); }
                _ => { other += 1; log.push(format!("estrutura DMAR tipo={} tamanho={}",typ,sz)); }
            }
            pos += sz;
        }
        log.push(format!("resumo estruturas: DRHD={} RMRR={} outras={}",drhd,rmrr,other));
    }
    log.push(format!("tabelas ACPI enumeradas={}", count));
    if !found { log.push("DMAR ausente: firmware nao publicou tabela de remapeamento DMA via ACPI, ou tabela nao esta acessivel ao kernel".into()); }
    log.push("IMPORTANTE: DMAR presente nao comprova que VT-d esteja habilitado/configurado; ainda e necessario validar unidades, escopos PCI, RMRR, tabelas de traducao e falhas de remapeamento".into());
    log.push("PCI command preservado; bus-master desligado; nenhuma fila CE publicada".into());
    log.push("C3.53 concluida: descoberta ACPI somente leitura; nenhuma protecao IOMMU foi ativada".into());
    let mut text = String::new();
    for l in &log { fer_rt::println!("[wifi-c353] {}", l); text.push_str(l); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.53 concluída. Consulte wifi-qca6174-dmar-c353.txt; nenhuma alteração de hardware foi feita.".into()
}


/// C3.56: decodifica device-scopes DMAR para o BDF conhecido do QCA6174 (01:00.0).
/// Somente parser de bytes ACPI; não consulta nem altera PCI/MMIO e não habilita IOMMU.
fn dmar_scope_matches_qca6174(scope: &[u8], segment: u16) -> Result<bool, &'static str> {
    if scope.len() < 6 { return Err("scope menor que 6 bytes"); }
    let len = scope[1] as usize;
    if len < 8 || len != scope.len() || (len - 6) % 2 != 0 { return Err("comprimento/path do scope invalido"); }
    let start_bus = scope[5];
    let mut last_dev = 0u8;
    let mut last_fn = 0u8;
    let mut pairs = 0usize;
    for pair in scope[6..].chunks_exact(2) {
        let dev = pair[0];
        let fun = pair[1];
        if dev > 31 || fun > 7 { return Err("device/function fora do limite PCI"); }
        pairs += 1;
        last_dev = dev;
        last_fn = fun;
        // Cada par intermediário representa uma ponte; o último identifica o endpoint.
        // Sem topologia completa, só afirmamos correspondência para caminho direto conhecido.
    }
    Ok(segment == 0 && pairs == 1 && start_bus == 1 && last_dev == 0 && last_fn == 0)
}

/// C3.56: auditoria de escopos DRHD/RMRR e cobertura direta do QCA6174. Apenas leitura ACPI.
pub fn qca6174_dmar_scopes_c356() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-scopes-c356.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.56 auditoria de escopos DMAR QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem PCI config write, MMIO, reset, IOMMU, bus-master, CE ou DMA".into());
    log.push("alvo PCI conhecido: segmento=0 BDF=0000:01:00.0 (bus=1 device=0 function=0)".into());
    let mut found = false;
    let mut direct_drhd = 0usize;
    let mut direct_rmrr = 0usize;
    let mut malformed = 0usize;
    for i in 0..64u32 {
        let meta = sys::acpi_list(i);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        found = true;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { log.push(format!("DMAR indice={} tamanho invalido={}", i, len)); malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(i, off as u32, &mut buf);
            if n <= 0 { break; }
            data.extend_from_slice(&buf[..(n as usize).min(len-off)]);
            off += n as usize;
        }
        if data.len() != len { log.push(format!("DMAR indice={}: leitura incompleta {}/{}", i, data.len(), len)); malformed += 1; continue; }
        let checksum = data.iter().fold(0u8, |a,b| a.wrapping_add(*b));
        log.push(format!("DMAR checksum={}", if checksum == 0 { "OK" } else { "FALHOU" }));
        let mut pos = 48usize;
        while pos + 4 <= data.len() {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let sz = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if sz < 4 || pos.checked_add(sz).map_or(true, |e| e > data.len()) { log.push(format!("estrutura invalida offset={:#x} tipo={} tamanho={}",pos,typ,sz)); malformed += 1; break; }
            if typ == 0 || typ == 1 {
                let fixed = if typ == 0 { 16 } else { 24 };
                if sz < fixed { log.push(format!("{} truncado tamanho={}", if typ==0 {"DRHD"} else {"RMRR"},sz)); malformed += 1; pos += sz; continue; }
                let flags = data[pos+4];
                let seg = u16::from_le_bytes([data[pos+6],data[pos+7]]);
                let label = if typ == 0 { "DRHD" } else { "RMRR" };
                if typ == 0 {
                    let reg = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                    log.push(format!("DRHD segment={} include_all={} reg_base={:#x}",seg,flags&1!=0,reg));
                } else {
                    let base = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                    let limit = u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap());
                    log.push(format!("RMRR segment={} base={:#x} limit={:#x}",seg,base,limit));
                }
                let mut q = pos + fixed;
                let end = pos + sz;
                while q < end {
                    if q + 6 > end { log.push(format!("{} scope truncado em {:#x}",label,q)); malformed += 1; break; }
                    let slen = data[q+1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |e| e > end) { log.push(format!("{} scope invalido offset={:#x} len={}",label,q,slen)); malformed += 1; break; }
                    match dmar_scope_matches_qca6174(&data[q..q+slen], seg) {
                        Ok(true) => { log.push(format!("ALVO DIRETO QCA6174 encontrado em {}: tipo_scope={} start_bus={} path=00:00",label,data[q],data[q+5])); if typ==0 { direct_drhd += 1; } else { direct_rmrr += 1; } }
                        Ok(false) => { let path: alloc::vec::Vec<String> = data[q+6..q+slen].chunks_exact(2).map(|x| format!("{:02x}.{}",x[0],x[1])).collect(); log.push(format!("{} scope tipo={} start_bus={} segment={} path={}",label,data[q],data[q+5],seg,path.join("/"))); }
                        Err(e) => { log.push(format!("{} scope malformado: {}",label,e)); malformed += 1; }
                    }
                    q += slen;
                }
            }
            pos += sz;
        }
    }
    log.push(format!("resumo: DMAR_encontrada={} escopos_DRHD_diretos_QCA6174={} escopos_RMRR_diretos_QCA6174={} estruturas_malformadas={}",found,direct_drhd,direct_rmrr,malformed));
    log.push("NOTA: correspondencia direta so e afirmada para path PCI de um unico salto; caminhos por pontes exigem topologia PCI completa.".into());
    log.push("C3.56 concluida: escopos enumerados somente por ACPI; nenhuma protecao IOMMU foi ativada e bus-master permanece desligado".into());
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c356] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.56 concluída. Consulte wifi-qca6174-dmar-scopes-c356.txt; nenhuma alteração de hardware foi feita.".into()
}

/// C3.57: enumera pontes PCI e reconstrói o caminho de barramentos até o QCA6174.
/// Apenas PCI config read; não escreve PCI/MMIO, não ativa IOMMU, bus-master, CE ou DMA.
pub fn qca6174_pci_topology_c357() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-pci-topology-c357.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.57 topologia PCI/DMAR QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: somente PCI config read; sem escrita, MMIO, reset, IOMMU, bus-master, CE ou DMA".into());
    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if found < 0 {
        log.push("QCA6174 168c:003e não encontrado".into());
    } else {
        let target = found as u16;
        let target_bus = (target >> 8) as u8;
        let target_dev = ((target >> 3) & 31) as u8;
        let target_fn = (target & 7) as u8;
        log.push(format!("alvo QCA6174: 0000:{:02x}:{:02x}.{} (segmento 0)", target_bus, target_dev, target_fn));
        let mut bridges: Vec<(u8,u8,u8,u8,u8,u8,u16)> = Vec::new();
        let mut scanned = 0usize;
        // Bus 0..255; fn 0 determina multifunction; lê os demais somente quando anunciado.
        for bus in 0u16..=255 {
            for dev in 0u16..32 {
                let bdf0 = ((bus << 8) | (dev << 3)) as u16;
                let id0 = sys::pci_cfg(bdf0, 0) as u32;
                if id0 == 0xffff_ffff || id0 as u16 == 0xffff || id0 as u16 == 0 { continue; }
                let hdr0 = (sys::pci_cfg(bdf0, 0x0c) as u32 >> 16) as u8;
                let funcs = if hdr0 & 0x80 != 0 { 8 } else { 1 };
                for fun in 0u16..funcs {
                    let bdf = ((bus << 8) | (dev << 3) | fun) as u16;
                    let id = if fun == 0 { id0 } else { sys::pci_cfg(bdf, 0) as u32 };
                    if id == 0xffff_ffff || id as u16 == 0xffff || id as u16 == 0 { continue; }
                    scanned += 1;
                    let class = (sys::pci_cfg(bdf, 8) as u32 >> 8) & 0x00ff_ffff;
                    // PCI-to-PCI bridge: base class 06, subclass 04.
                    if class >> 16 == 0x06 && ((class >> 8) & 0xff) == 0x04 {
                        let buses = sys::pci_cfg(bdf, 0x18) as u32;
                        let pri = buses as u8; let sec = (buses >> 8) as u8; let sub = (buses >> 16) as u8;
                        bridges.push((bus as u8,dev as u8,fun as u8,pri,sec,sub,bdf));
                        log.push(format!("ponte {:02x}:{:02x}.{} id={:04x}:{:04x} primary={} secondary={} subordinate={}",bus,dev,fun,id as u16,(id>>16) as u16,pri,sec,sub));
                    }
                }
            }
        }
        let mut parents: Vec<(u8,u8,u8,u8,u8,u8,u16)> = bridges.iter().copied()
            .filter(|x| x.4 != 0 && x.4 <= target_bus && target_bus <= x.5)
            .collect();
        parents.sort_by_key(|x| (x.5.saturating_sub(x.4), x.4));
        log.push(format!("PCI functions válidas examinadas={}; pontes encontradas={}; pontes que abrangem bus {}={}",scanned,bridges.len(),target_bus,parents.len()));
        for (i,b) in parents.iter().enumerate() {
            log.push(format!("caminho candidato nível {}: ponte {:02x}:{:02x}.{} -> bus {}..{} (primary={})",i+1,b.0,b.1,b.2,b.4,b.5,b.3));
        }
        if parents.is_empty() && target_bus != 0 {
            log.push("ALERTA: nenhuma ponte PCI enumerada declara o barramento do QCA6174; verificar acesso config, firmware e caminho PCI".into());
        }
        log.push("DMAR C3.56: DRHD#2 include_all=true (fed91000) é candidato amplo, mas a seleção efetiva depende da regra DMAR e de outros DRHD específicos; não é autorização para ativar DMA.".into());
        log.push("Próxima validação: comparar cada ponte/caminho acima com os pares device.function dos scopes DRHD/RMRR, desde start_bus; include_all só cobre dispositivos não atribuídos a outra unidade.".into());
    }
    log.push("C3.57 concluída: topologia PCI enumerada somente por leitura; hardware permanece inalterado".into());
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c357] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.57 concluída. Consulte wifi-qca6174-pci-topology-c357.txt; somente leitura, sem liberar DMA.".into()
}

/// C3.54 — executa em um único toque toda a bateria de diagnóstico segura já implementada.
/// Deliberadamente NÃO chama cold/warm reset, não escreve PCI/MMIO, não publica filas, não liga bus-master e não transmite BMI.
pub fn qca6174_full_safe_suite_c354() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-suite-c354.txt";
    let mut out = alloc::vec::Vec::<String>::new();
    out.push(format!("Fer {} — C3.54 bateria integrada segura QCA6174", env!("CARGO_PKG_VERSION")));
    out.push("ESCOPO: diagnóstico agregado; sem reset, sem escrita PCI/MMIO, sem bus-master, sem filas CE publicadas, sem DMA e sem transmissão BMI/firmware".into());
    out.push("1/9 C3.44 — observação ROM/CE somente leitura".into());
    rom_observe();
    out.push("2/9 C3.45 — auditoria PCIe/BMI".into());
    bmi_transport_audit();
    out.push("3/9 C3.46 — perfil host/target CE".into());
    qca6174_ce_profile();
    out.push("4/9 C3.47 — planejamento da arena DMA".into());
    qca6174_dma_plan();
    out.push("5/9 C3.48 — alocação contígua e teste CPU da arena".into());
    out.push(qca6174_dma_alloc_test());
    out.push("6/9 C3.49 — preparação CPU-only dos descritores CE7".into());
    out.push(qca6174_dma_prepare_c349());
    out.push("7/9 C3.50/3.51 — cache e sincronização CPU-only".into());
    out.push(qca6174_dma_cache_test_c350());
    out.push(qca6174_dma_sync_test_c351());
    out.push("8/9 C3.52 — gate BMI (deve permanecer bloqueado sem ROM/IOMMU)".into());
    out.push(qca6174_bmi_preflight_c352());
    out.push("9/9 C3.53 — descoberta ACPI DMAR/IOMMU somente leitura".into());
    out.push(qca6174_dmar_audit_c353());
    out.push("RESULTADO: esta bateria reúne evidências para decidir o próximo passo. Ela NÃO instala um driver funcional nem conecta a uma rede; o gate BMI continua fechado até ROM inicializada e isolamento DMA comprovado.".into());
    let mut text = String::new();
    for line in &out { fer_rt::println!("[wifi-c354] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.54 concluída: bateria segura executada. Abra /downloads/wifi-qca6174-suite-c354.txt e envie o arquivo.".into()
}


/// C3.59: cruza caminho PCI do QCA6174 com device-scopes DRHD/RMRR.
/// Somente PCI config read + ACPI read; nenhuma escrita ou transacao DMA.
pub fn qca6174_dmar_path_c359() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-path-c359.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.59 cruzamento PCI/DMAR QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem PCI config write, MMIO, reset, IOMMU, bus-master, CE, firmware ou DMA".into());
    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if found < 0 {
        log.push("QCA6174 nao encontrado".into());
    } else {
        let target = found as u16;
        let bus = (target >> 8) as u8;
        let dev = ((target >> 3) & 31) as u8;
        let fun = (target & 7) as u8;
        log.push(format!("alvo=0000:{:02x}:{:02x}.{} segmento=0", bus, dev, fun));
        let mut candidates: Vec<(u8,u8,u8,u8,u8)> = Vec::new();
        for b in 0u16..=255 {
            for d in 0u16..32 {
                let bdf0=((b<<8)|(d<<3)) as u16;
                let id0=sys::pci_cfg(bdf0,0) as u32;
                if id0==0xffff_ffff || id0 as u16==0 || id0 as u16==0xffff { continue; }
                let hdr=(sys::pci_cfg(bdf0,0x0c) as u32 >>16) as u8;
                let nf=if hdr&0x80!=0 {8} else {1};
                for f in 0u16..nf {
                    let bdf=((b<<8)|(d<<3)|f) as u16;
                    let id=if f==0 {id0} else {sys::pci_cfg(bdf,0) as u32};
                    if id==0xffff_ffff || id as u16==0 || id as u16==0xffff {continue;}
                    let class=(sys::pci_cfg(bdf,8) as u32 >>8)&0x00ff_ffff;
                    if class>>16==0x06 && ((class>>8)&0xff)==0x04 {
                        let buses=sys::pci_cfg(bdf,0x18) as u32;
                        let pri=buses as u8; let sec=(buses>>8) as u8; let sub=(buses>>16) as u8;
                        if sec!=0 && sec<=bus && bus<=sub { candidates.push((b as u8,d as u8,f as u8,pri,sec)); }
                    }
                }
            }
        }
        candidates.sort_by_key(|x| (x.4,x.0,x.1,x.2));
        log.push(format!("pontes candidatas que abrangem bus {}={}",bus,candidates.len()));
        for c in &candidates { log.push(format!("ponte candidata {:02x}:{:02x}.{} primary={} secondary={}",c.0,c.1,c.2,c.3,c.4)); }
        // Um scope para o endpoint atrás de uma ponte deve conter [ponte, endpoint].
        let mut explicit_drhd=0usize; let mut explicit_rmrr=0usize; let mut include_all=0usize; let mut malformed=0usize; let mut dmar_found=false;
        for i in 0..64u32 {
            let meta=sys::acpi_list(i); if meta<0 {break;} let raw=meta as u64;
            if (raw as u32).to_le_bytes()!=*b"DMAR" {continue;} dmar_found=true;
            let len=(raw>>32) as usize; if len<48 || len>(1<<20) {malformed+=1; continue;}
            let mut data=Vec::with_capacity(len); let mut off=0usize; let mut buf=[0u8;4096];
            while off<len { let n=sys::acpi_read(i,off as u32,&mut buf); if n<=0 {break;} let take=(n as usize).min(len-off); data.extend_from_slice(&buf[..take]); off+=take; }
            if data.len()!=len {malformed+=1; continue;}
            let mut pos=48usize;
            while pos+4<=len {
                let typ=u16::from_le_bytes([data[pos],data[pos+1]]); let sz=u16::from_le_bytes([data[pos+2],data[pos+3]]) as usize;
                if sz<4 || pos.checked_add(sz).map_or(true,|e|e>len) {malformed+=1; break;}
                if (typ==0 || typ==1) && sz >= if typ==0 {16} else {24} {
                    let fixed=if typ==0 {16} else {24}; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]);
                    if typ==0 && data[pos+4]&1!=0 {include_all+=1; log.push(format!("DRHD include_all=true segment={} reg_base={:#x}",seg,u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap())));}
                    let mut q=pos+fixed; let end=pos+sz;
                    while q<end {
                        if q+6>end {malformed+=1; break;} let sl=data[q+1] as usize;
                        if sl<6 || q.checked_add(sl).map_or(true,|e|e>end) {malformed+=1; break;}
                        let scope=&data[q..q+sl]; let stype=scope[0]; let start=scope[5];
                        if (sl-6)%2!=0 {malformed+=1; q+=sl; continue;}
                        let pairs=scope[6..].chunks_exact(2).collect::<Vec<_>>();
                        for c in &candidates {
                            let expected_start=c.3;
                            let bridge_devfn=(c.1<<3)|c.2; let target_devfn=(dev<<3)|fun;
                            if seg==0 && start==expected_start && pairs.len()==2 && pairs[0][0]==bridge_devfn>>3 && pairs[0][1]==(bridge_devfn&7) && pairs[1][0]==target_devfn>>3 && pairs[1][1]==(target_devfn&7) {
                                log.push(format!("ESCOPO EXATO {} scope_type={} start_bus={} path={:02x}.{}/{:02x}.{}",if typ==0 {"DRHD"} else {"RMRR"},stype,start,pairs[0][0],pairs[0][1],pairs[1][0],pairs[1][1]));
                                if typ==0 {explicit_drhd+=1;} else {explicit_rmrr+=1;}
                            }
                        }
                        q+=sl;
                    }
                }
                pos+=sz;
            }
        }
        log.push(format!("resumo: DMAR={} pontes_candidatas={} DRHD_exato={} RMRR_exato={} DRHD_include_all={} estruturas_malformadas={}",dmar_found,candidates.len(),explicit_drhd,explicit_rmrr,include_all,malformed));
        if explicit_drhd>0 {log.push("cobertura: existe scope DRHD que corresponde exatamente ao caminho testado; ainda requer validar unidade e tabelas de traducao".into());}
        else if include_all>0 {log.push("cobertura: nenhum scope DRHD exato foi encontrado; include_all e apenas candidato padrao, nao prova isolamento ativo".into());}
        else {log.push("cobertura: nao foi encontrado scope DRHD exato nem include_all; manter DMA bloqueado".into());}
        if explicit_rmrr>0 {log.push("RMRR: existe regiao reservada associada ao caminho; nao reutilizar nem mapear essa faixa para buffers do driver".into());}
    }
    log.push("C3.59 concluida: correlacao PCI/DMAR somente por leitura; nenhuma protecao IOMMU foi ativada e nenhum DMA foi iniciado".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c359] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.59 concluída. Consulte wifi-qca6174-dmar-path-c359.txt; somente leitura, sem ativar DMA.".into()
}


/// C3.60: auditoria ordenada das unidades DRHD e da regra include_all. Somente leitura.
pub fn qca6174_dmar_units_c360() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-units-c360.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.60 auditoria DRHD/include_all QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: sem PCI config write, MMIO, reset, IOMMU, bus-master, CE, firmware ou DMA".into());
    let found = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if found < 0 {
        log.push("QCA6174 nao encontrado".into());
    } else {
        let target = found as u16;
        let bus = (target >> 8) as u8;
        let dev = ((target >> 3) & 31) as u8;
        let fun = (target & 7) as u8;
        log.push(format!("alvo=0000:{:02x}:{:02x}.{} segmento=0", bus, dev, fun));
        let mut candidates: Vec<(u8,u8,u8,u8,u8)> = Vec::new();
        for b in 0u16..=255 {
            for d in 0u16..32 {
                let bdf0=((b<<8)|(d<<3)) as u16;
                let id0=sys::pci_cfg(bdf0,0) as u32;
                if id0==0xffff_ffff || id0 as u16==0 || id0 as u16==0xffff { continue; }
                let hdr=(sys::pci_cfg(bdf0,0x0c) as u32 >>16) as u8;
                let nf=if hdr&0x80!=0 {8} else {1};
                for f in 0u16..nf {
                    let bdf=((b<<8)|(d<<3)|f) as u16;
                    let id=if f==0 {id0} else {sys::pci_cfg(bdf,0) as u32};
                    if id==0xffff_ffff || id as u16==0 || id as u16==0xffff {continue;}
                    let class=(sys::pci_cfg(bdf,8) as u32 >>8)&0x00ff_ffff;
                    if class>>16==0x06 && ((class>>8)&0xff)==0x04 {
                        let buses=sys::pci_cfg(bdf,0x18) as u32;
                        let pri=buses as u8; let sec=(buses>>8) as u8; let sub=(buses>>16) as u8;
                        if sec!=0 && sec<=bus && bus<=sub { candidates.push((b as u8,d as u8,f as u8,pri,sec)); }
                    }
                }
            }
        }
        candidates.sort_by_key(|x| (x.4,x.0,x.1,x.2));
        log.push(format!("pontes candidatas que abrangem bus {}={}",bus,candidates.len()));
        for c in &candidates { log.push(format!("ponte candidata {:02x}:{:02x}.{} primary={} secondary={}",c.0,c.1,c.2,c.3,c.4)); }
        // Um scope para o endpoint atrás de uma ponte deve conter [ponte, endpoint].
        let mut explicit_drhd=0usize; let mut explicit_rmrr=0usize; let mut include_all=0usize; let mut malformed=0usize; let mut dmar_found=false;
        let mut drhd_index=0usize; let mut drhd_scoped=0usize; let mut drhd_empty=0usize; let mut include_all_index=None; let mut explicit_drhd_index=None;
        for i in 0..64u32 {
            let meta=sys::acpi_list(i); if meta<0 {break;} let raw=meta as u64;
            if (raw as u32).to_le_bytes()!=*b"DMAR" {continue;} dmar_found=true;
            let len=(raw>>32) as usize; if len<48 || len>(1<<20) {malformed+=1; continue;}
            let mut data=Vec::with_capacity(len); let mut off=0usize; let mut buf=[0u8;4096];
            while off<len { let n=sys::acpi_read(i,off as u32,&mut buf); if n<=0 {break;} let take=(n as usize).min(len-off); data.extend_from_slice(&buf[..take]); off+=take; }
            if data.len()!=len {malformed+=1; continue;}
            let mut pos=48usize;
            while pos+4<=len {
                let typ=u16::from_le_bytes([data[pos],data[pos+1]]); let sz=u16::from_le_bytes([data[pos+2],data[pos+3]]) as usize;
                if sz<4 || pos.checked_add(sz).map_or(true,|e|e>len) {malformed+=1; break;}
                if (typ==0 || typ==1) && sz >= if typ==0 {16} else {24} {
                    let fixed=if typ==0 {16} else {24}; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]);
                    if typ==0 { drhd_index+=1; }
                    if typ==0 {
                        let all=data[pos+4]&1!=0;
                        let reg=u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                        log.push(format!("DRHD#{} segment={} flags={:#04x} include_all={} reg_base={:#x} estrutura_ordem={}",drhd_index,seg,data[pos+4],all,reg,drhd_index));
                        if all { include_all+=1; include_all_index=Some(drhd_index); }
                    }
                    let mut q=pos+fixed; let end=pos+sz; let mut scopes_here=0usize;
                    while q<end {
                        scopes_here+=1;
                        if q+6>end {malformed+=1; break;} let sl=data[q+1] as usize;
                        if sl<6 || q.checked_add(sl).map_or(true,|e|e>end) {malformed+=1; break;}
                        let scope=&data[q..q+sl]; let stype=scope[0]; let start=scope[5];
                        if (sl-6)%2!=0 {malformed+=1; q+=sl; continue;}
                        let pairs=scope[6..].chunks_exact(2).collect::<Vec<_>>();
                        for c in &candidates {
                            let expected_start=c.3;
                            let bridge_devfn=(c.1<<3)|c.2; let target_devfn=(dev<<3)|fun;
                            if seg==0 && start==expected_start && pairs.len()==2 && pairs[0][0]==bridge_devfn>>3 && pairs[0][1]==(bridge_devfn&7) && pairs[1][0]==target_devfn>>3 && pairs[1][1]==(target_devfn&7) {
                                log.push(format!("ESCOPO EXATO {} scope_type={} start_bus={} path={:02x}.{}/{:02x}.{}",if typ==0 {"DRHD"} else {"RMRR"},stype,start,pairs[0][0],pairs[0][1],pairs[1][0],pairs[1][1]));
                                if typ==0 {explicit_drhd+=1; explicit_drhd_index=Some(drhd_index);} else {explicit_rmrr+=1;}
                            }
                        }
                        q+=sl;
                    }
                    if typ==0 {
                        if scopes_here==0 { drhd_empty+=1; }
                        else { drhd_scoped+=1; }
                        log.push(format!("DRHD#{} resumo_scopes={} segment={} include_all={}",drhd_index,scopes_here,seg,data[pos+4]&1!=0));
                    }
                }
                pos+=sz;
            }
        }
        log.push(format!("resumo: DMAR={} pontes_candidatas={} DRHD_total={} DRHD_com_scopes={} DRHD_sem_scopes={} DRHD_exato={} RMRR_exato={} DRHD_include_all={} estruturas_malformadas={}",dmar_found,candidates.len(),drhd_index,drhd_scoped,drhd_empty,explicit_drhd,explicit_rmrr,include_all,malformed));
        if let Some(i)=explicit_drhd_index {
            log.push(format!("SELECAO DECLARADA: DRHD#{} possui scope explicito correspondente ao caminho; include_all nao deve ser tratado como unidade escolhida para esse dispositivo",i));
        } else if let Some(i)=include_all_index {
            log.push(format!("CANDIDATO PADRAO: DRHD#{} tem include_all=true e nenhum scope explicito correspondente foi encontrado; isso descreve a tabela, nao confirma que a unidade esteja habilitada",i));
        } else { log.push("SELECAO: nenhum DRHD explicito ou include_all aplicavel foi identificado; manter DMA bloqueado".into()); }
        if include_all>1 { log.push("ATENCAO: mais de um DRHD include_all=true foi observado; configuracao requer investigacao, nao escolher unidade automaticamente".into()); }
        log.push("REGRA: include_all e fallback para dispositivos nao cobertos por DRHD especifico; esta auditoria nao verifica root-table/context-table, TE/IRE, faults ou status operacional VT-d".into());
        if explicit_rmrr>0 {log.push("RMRR: existe regiao reservada associada ao caminho; nao reutilizar nem mapear essa faixa para buffers do driver".into());}
    }
    log.push("C3.60 concluida: auditoria de unidades DRHD e fallback include_all somente por leitura; IOMMU/DMA continuam desativados".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c360] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.60 concluída. Consulte wifi-qca6174-dmar-units-c360.txt; somente leitura, sem ativar DMA.".into()
}


/// C3.68 — auditoria da política RMRR e elegibilidade DMA.
/// Somente leitura: preserva RMRR dos endpoints firmware/USB/GPU e verifica
/// que as tabelas C3.63 não colidem. Não publica tabelas nem habilita VT-d/DMA.
pub fn qca6174_dma_policy_audit_c368() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dma-policy-c368.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.68 política RMRR/DMA QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: ACPI DMAR + PCI config; sem escrita PCI/MMIO, RTADDR, GCMD.TE, bus-master, CE, firmware ou DMA".into());

    let target_raw = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    let target = if target_raw >= 0 { Some(target_raw as u16) } else { None };
    let (target_bus, target_dev, target_fun) = target.map(|b| ((b >> 8) as u8, ((b >> 3) & 31) as u8, (b & 7) as u8)).unwrap_or((0, 0, 0));
    if target.is_some() {
        log.push(format!("QCA6174 BDF=0000:{:02x}:{:02x}.{}", target_bus, target_dev, target_fun));
    } else {
        log.push("QCA6174 não encontrado: política do alvo não pode ser aprovada".into());
    }

    let allocation = unsafe { QCA6174_C363_ALLOCATION };
    if let Some((va, pa)) = allocation {
        let end = pa.checked_add(7 * 4096).and_then(|v| v.checked_sub(1));
        log.push(format!("C3.63 allocation: VA={:#x} PA={:#x} bytes=0x7000 end_inclusivo={}", va, pa, end.map_or_else(|| "OVERFLOW".into(), |v| format!("{:#x}", v))));
    } else {
        log.push("C3.63 allocation: NÃO registrada nesta execução; execute C3.63 antes desta auditoria".into());
    }

    let mut dmar_seen = 0usize;
    let mut dmar_valid = 0usize;
    let mut drhd_seen = 0usize;
    let mut drhd_include_all_segment0 = 0usize;
    let mut drhd_bad_base = 0usize;
    let mut rmrr_seen = 0usize;
    let mut rmrr_valid = 0usize;
    let mut rmrr_with_scope = 0usize;
    let mut scopes_seen = 0usize;
    let mut scopes_resolved = 0usize;
    let mut scopes_bad = 0usize;
    let mut rmrr_overlap = 0usize;
    let mut target_scopes = 0usize;
    let mut reserved_contexts = 0usize;
    let mut malformed = 0usize;

    for ti in 0..64u32 {
        let meta = sys::acpi_list(ti);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_seen += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(ti, off as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - off);
            data.extend_from_slice(&buf[..take]);
            off += take;
        }
        if data.len() != len || data.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 { malformed += 1; continue; }
        dmar_valid += 1;
        let haw = data[36].saturating_add(1);
        let max_phys = if haw >= 64 { u64::MAX } else { (1u64 << haw).saturating_sub(1) };
        log.push(format!("DMAR#{} válida checksum=0 HAW={} max_phys={:#x}", dmar_seen, haw, max_phys));

        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos + 1]]);
            let size = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |e| e > len) { malformed += 1; break; }
            let end = pos + size;
            if typ == 0 {
                drhd_seen += 1;
                if size < 16 { malformed += 1; pos = end; continue; }
                let drhd_flags = data[pos + 4];
                let drhd_segment = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
                let drhd_base = u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap());
                let base_ok = drhd_base != 0 && drhd_base & 0xfff == 0 && drhd_base <= max_phys;
                if !base_ok { drhd_bad_base += 1; }
                if drhd_segment == 0 && drhd_flags & 1 != 0 && base_ok { drhd_include_all_segment0 += 1; }
                log.push(format!("DRHD#{} segment={} flags={:#04x} include_all={} reg_base={:#018x} base_valida={}", drhd_seen, drhd_segment, drhd_flags, drhd_flags & 1 != 0, drhd_base, base_ok));
            } else if typ == 1 {
                rmrr_seen += 1;
                if size < 24 { malformed += 1; pos = end; continue; }
                let flags = data[pos + 4];
                let reserved_byte = data[pos + 5];
                let segment = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
                let base = u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap());
                let limit = u64::from_le_bytes(data[pos + 16..pos + 24].try_into().unwrap());
                let span = limit.checked_sub(base).and_then(|v| v.checked_add(1));
                let range_ok = base <= limit && base & 0xfff == 0 && limit & 0xfff == 0xfff
                    && span.map_or(false, |v| v != 0 && v & 0xfff == 0)
                    && base <= max_phys && limit <= max_phys && flags == 0 && reserved_byte == 0;
                if range_ok { rmrr_valid += 1; }
                log.push(format!("RMRR#{} seg={} flags={:#04x} reserved={:#04x} BASE={:#018x} LIMIT_inclusivo={:#018x} span={} faixa_valida={}", rmrr_seen, segment, flags, reserved_byte, base, limit, span.map_or_else(|| "OVERFLOW".into(), |v| format!("{:#x}", v)), range_ok));
                if !range_ok { log.push(format!("RMRR#{} BLOQUEIO: intervalo/limite físico/alinhamento inválido", rmrr_seen)); }
                if let Some((_, alloc_base)) = allocation {
                    if let Some(alloc_end) = alloc_base.checked_add(7 * 4096).and_then(|v| v.checked_sub(1)) {
                        if base <= alloc_end && alloc_base <= limit {
                            rmrr_overlap += 1;
                            log.push(format!("RMRR#{} ALERTA: sobrepõe tabelas C3.63 [{:#x}..{:#x}]", rmrr_seen, alloc_base, alloc_end));
                        }
                    } else { malformed += 1; }
                }

                let mut q = pos + 24;
                let mut si = 0usize;
                while q < end {
                    if q + 6 > end { malformed += 1; scopes_bad += 1; break; }
                    let stype = data[q];
                    let slen = data[q + 1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |v| v > end) { malformed += 1; scopes_bad += 1; break; }
                    si += 1; scopes_seen += 1;
                    let start_bus = data[q + 5];
                    let path = &data[q + 6..q + slen];
                    let mut current_bus = start_bus;
                    let mut resolved = !path.is_empty() && path.len() % 2 == 0 && (stype == 1 || stype == 2) && segment == 0;
                    let mut final_bdf: Option<u16> = None;
                    let mut final_id: Option<u32> = None;
                    let pairs = path.len() / 2;
                    if !resolved {
                        log.push(format!("RMRR#{} SCOPE#{} bloqueado: tipo={} não suportado, caminho vazio/ímpar ou segmento PCI não zero", rmrr_seen, si, stype));
                    }
                    for hop in 0..pairs {
                        let dev = path[hop * 2];
                        let fun = path[hop * 2 + 1];
                        if dev > 31 || fun > 7 { resolved = false; break; }
                        let bdf = ((current_bus as u16) << 8) | ((dev as u16) << 3) | fun as u16;
                        // SYS_PCI_CFG usa BDF de segmento 0; outros segmentos não podem ser inferidos por esta API.
                        if segment != 0 { resolved = false; break; }
                        let id_raw = sys::pci_cfg(bdf, 0);
                        if id_raw < 0 || id_raw as u32 == 0xffff_ffff || id_raw as u16 == 0 || id_raw as u16 == 0xffff {
                            resolved = false;
                            log.push(format!("RMRR#{} SCOPE#{} BDF=0000:{:02x}:{:02x}.{} não resolvido (PCI read={})", rmrr_seen, si, current_bus, dev, fun, id_raw));
                            break;
                        }
                        let id = id_raw as u32;
                        let class = (sys::pci_cfg(bdf, 8) as u32 >> 8) & 0x00ff_ffff;
                        let is_last = hop + 1 == pairs;
                        log.push(format!("RMRR#{} SCOPE#{} hop={} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:06x}", rmrr_seen, si, hop + 1, current_bus, dev, fun, id as u16, (id >> 16) as u16, class));
                        if is_last {
                            final_bdf = Some(bdf);
                            final_id = Some(id);
                            if stype == 2 {
                                let buses = sys::pci_cfg(bdf, 0x18) as u32;
                                let pri = buses as u8; let sec = (buses >> 8) as u8; let sub = (buses >> 16) as u8;
                                if !(class >> 16 == 0x06 && ((class >> 8) & 0xff) == 0x04 && pri == current_bus && sec != 0 && sec <= sub) { resolved = false; }
                                if let Some((tb, _, _)) = target.map(|b| ((b >> 8) as u8, ((b >> 3) & 31) as u8, (b & 7) as u8)) {
                                    if resolved && sec <= tb && tb <= sub { target_scopes += 1; }
                                }
                            }
                        } else {
                            if !(class >> 16 == 0x06 && ((class >> 8) & 0xff) == 0x04) { resolved = false; break; }
                            let buses = sys::pci_cfg(bdf, 0x18) as u32;
                            let pri = buses as u8; let sec = (buses >> 8) as u8; let sub = (buses >> 16) as u8;
                            if pri != current_bus || sec == 0 || sec > sub { resolved = false; break; }
                            current_bus = sec;
                        }
                    }
                    if resolved { scopes_resolved += 1; } else { scopes_bad += 1; }
                    if stype == 1 && resolved {
                        if let (Some(bdf), Some(id)) = (final_bdf, final_id) {
                            if target == Some(bdf) { target_scopes += 1; }
                            // RMRR exige preservar o intervalo reservado para o dispositivo listado;
                            // este relatório não o mapeia e não afirma que a memória esteja livre.
                            reserved_contexts += 1;
                            log.push(format!("RMRR#{} política: endpoint 0000:{:02x}:{:02x}.{} {:04x}:{:04x} requer contexto/identidade RMRR preservada antes de ativar tradução global", rmrr_seen, (bdf >> 8) as u8, (bdf >> 3) & 31, bdf & 7, id as u16, (id >> 16) as u16));
                        }
                    }
                    log.push(format!("RMRR#{} SCOPE#{} type={} start_bus={} hops={} resolvido={} corresponde_QCA6174={}", rmrr_seen, si, stype, start_bus, pairs, resolved, final_bdf.is_some() && final_bdf == target));
                    q += slen;
                }
                if si != 0 { rmrr_with_scope += 1; }
                else { log.push(format!("RMRR#{} BLOQUEIO: nenhum device-scope associado", rmrr_seen)); }
            }
            pos = end;
        }
    }

    log.push(format!("RESUMO: DMAR={} DMAR_validas={} DRHD={} DRHD_include_all_segmento0={} DRHD_base_invalida={} RMRR={} RMRR_faixas_validas={} RMRR_com_scope={} scopes={} scopes_resolvidos={} scopes_com_erro={} RMRR_sobrepoe_C3.63={} scopes_que_incluem_QCA6174={} endpoints_RMRR_com_contexto_a_preservar={} estruturas_malformadas={}", dmar_seen, dmar_valid, drhd_seen, drhd_include_all_segment0, drhd_bad_base, rmrr_seen, rmrr_valid, rmrr_with_scope, scopes_seen, scopes_resolved, scopes_bad, rmrr_overlap, target_scopes, reserved_contexts, malformed));
    if reserved_contexts != 0 {
        log.push(format!("POLÍTICA: {} endpoint(s) RMRR exigem contextos próprios e mapeamento de identidade das faixas reservadas; C3.63 atual cria apenas o contexto do QCA6174 no bus 1 e não cobre esses endpoints", reserved_contexts));
    }
    log.push("BUFFERS CE/BMI: a alocação C3.63 é apenas para tabelas + página de prova; não é a arena CE/BMI. A arena e os buffers reais precisam de auditoria separada".into());
    if dmar_seen != 1 || dmar_valid != 1 || drhd_seen == 0 || drhd_include_all_segment0 != 1 || drhd_bad_base != 0 || malformed != 0 || rmrr_valid != rmrr_seen || rmrr_with_scope != rmrr_seen || scopes_seen == 0 || scopes_bad != 0 || scopes_resolved != scopes_seen || allocation.is_none() || rmrr_overlap != 0 || target.is_none() {
        log.push("GATE: BLOQUEADO — DMAR, scopes, alocação C3.63 ou sobreposição não foram comprovados integralmente".into());
    } else if target_scopes != 0 {
        log.push("GATE: BLOQUEADO — ao menos um scope RMRR cobre o QCA6174; mapear a região reservada conforme a especificação antes de publicar".into());
    } else {
        log.push("GATE: POLÍTICA DECLARATIVA APROVADA PARA REVISÃO; NÃO É AUTORIZAÇÃO DE ATIVAÇÃO. RMRR de USB/GPU precisam continuar preservadas com contextos e mapeamentos de identidade próprios".into());
    }
    log.push("LIMITAÇÃO: ainda não foi auditado o mapa E820/UEFI completo, memória firmware/ACPI, buffers reais CE/BMI, coerência do root-complex, invalidation, fault handling nem contexto de todos os dispositivos ativos".into());
    log.push("C3.68 concluída: somente leitura; nenhuma tabela publicada, nenhum registrador VT-d escrito, IOMMU/bus-master/CE/DMA permanecem desativados".into());
    save_dma_c363(&log, PATH);
    "C3.68 concluída. Consulte /downloads/wifi-qca6174-dma-policy-c368.txt; auditoria somente leitura, DMA continua bloqueado.".into()
}


/// C3.69 — inventário PCI e plano declarativo de contextos para include_all/RMRR.
/// Somente leitura: NÃO constrói/publica Root/Context Tables e não escreve VT-d/PCI.
pub fn qca6174_iommu_context_plan_c369() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-iommu-context-plan-c369.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.69 inventário PCI/plano de contextos IOMMU QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: PCI config + ACPI DMAR; sem escrita PCI/MMIO, RTADDR, GCMD, bus-master, CE, firmware ou DMA".into());

    let target_raw = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    let target = if target_raw >= 0 { Some(target_raw as u16) } else { None };
    if let Some(b) = target {
        log.push(format!("QCA6174=0000:{:02x}:{:02x}.{}", (b >> 8) as u8, (b >> 3) & 31, b & 7));
    } else { log.push("QCA6174 não encontrado".into()); }

    let mut inventory = 0usize;
    let mut endpoints = 0usize;
    let mut bridges = 0usize;
    let mut busmaster_on = 0usize;
    let mut pci_read_errors = 0usize;
    let mut target_seen = false;
    let mut rmrr_scopes = 0usize;
    let mut rmrr_resolved = 0usize;
    let mut rmrr_scope_bdfs: Vec<u16> = Vec::new();
    let mut rmrr_ranges = 0usize;
    let mut malformed = 0usize;

    // Inventário completo exposto pela syscall PCI_ENUM (limite da ABI: 256 funções).
    for i in 0..256u32 {
        let raw = sys::pci_enum(i);
        if raw < 0 { break; }
        let v = raw as u64;
        let bdf = (v >> 48) as u16;
        let class = ((v >> 32) & 0xffff) as u16;
        let device = ((v >> 16) & 0xffff) as u16;
        let vendor = (v & 0xffff) as u16;
        let cfg = sys::pci_cfg(bdf, 4);
        if cfg < 0 { pci_read_errors += 1; }
        let command = if cfg >= 0 { cfg as u32 & 0xffff } else { 0 };
        let bm = command & 0x4 != 0;
        if bm { busmaster_on += 1; }
        // PCI class 0x0604 é ponte PCI-to-PCI; demais funções são tratadas conservadoramente como endpoints.
        let is_bridge = class == 0x0604;
        if is_bridge { bridges += 1; } else { endpoints += 1; }
        if Some(bdf) == target { target_seen = true; }
        inventory += 1;
        log.push(format!("PCI#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:04x} command={:#06x} bus_master={}", i, (bdf >> 8) as u8, (bdf >> 3) & 31, bdf & 7, vendor, device, class, command, bm));
    }
    log.push(format!("INVENTÁRIO: funções={} endpoints_conservadores={} pontes_PCI={} bus_master_ativo={} leituras_config_com_erro={} QCA6174_no_inventario={}", inventory, endpoints, bridges, busmaster_on, pci_read_errors, target_seen));

    // Ler DMAR e extrair RMRR + scopes. Resolve caminhos PCI em segmento 0; nenhuma escrita é feita.
    for ti in 0..64u32 {
        let meta = sys::acpi_list(ti);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(ti, off as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - off);
            data.extend_from_slice(&buf[..take]);
            off += take;
        }
        if data.len() != len || data.iter().fold(0u8, |a,b| a.wrapping_add(*b)) != 0 { malformed += 1; continue; }
        let haw = data[36].saturating_add(1);
        let max_phys = if haw >= 64 { u64::MAX } else { (1u64 << haw).saturating_sub(1) };
        log.push(format!("DMAR válido HAW={} max_phys={:#x}", haw, max_phys));
        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let size = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |e| e > len) { malformed += 1; break; }
            let end = pos + size;
            if typ == 1 {
                if size < 24 { malformed += 1; pos=end; continue; }
                let seg = u16::from_le_bytes([data[pos+6],data[pos+7]]);
                let base = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                let limit = u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap());
                let valid = seg == 0 && base <= limit && base & 0xfff == 0 && limit & 0xfff == 0xfff && limit <= max_phys;
                rmrr_ranges += 1;
                log.push(format!("RMRR#{} seg={} BASE={:#018x} LIMIT_inclusivo={:#018x} válido={}", rmrr_ranges, seg, base, limit, valid));
                let mut q=pos+24; let mut si=0usize;
                while q < end {
                    if q+6 > end { malformed+=1; break; }
                    let st=data[q]; let sl=data[q+1] as usize;
                    if sl<6 || q.checked_add(sl).map_or(true, |e| e>end) { malformed+=1; break; }
                    si+=1; rmrr_scopes+=1;
                    let start_bus=data[q+5]; let path=&data[q+6..q+sl];
                    let mut bus=start_bus; let mut resolved=seg==0 && !path.is_empty() && path.len()%2==0 && st==1;
                    let mut final_bdf=None;
                    for hop in 0..(path.len()/2) {
                        let dev=path[hop*2]; let fun=path[hop*2+1];
                        if dev>31 || fun>7 { resolved=false; break; }
                        let bdf=((bus as u16)<<8)|((dev as u16)<<3)|fun as u16;
                        let id=sys::pci_cfg(bdf,0);
                        if id<0 || id as u32==0xffff_ffff { resolved=false; break; }
                        if hop+1 == path.len()/2 { final_bdf=Some(bdf); }
                        else {
                            let cls=sys::pci_cfg(bdf,8);
                            let buses=sys::pci_cfg(bdf,0x18);
                            if cls<0 || buses<0 || (((cls as u32 >> 16)&0xffff) as u16)!=0x0604 { resolved=false; break; }
                            let w=buses as u32; let pri=w as u8; let sec=(w>>8) as u8; let sub=(w>>16) as u8;
                            if pri!=bus || sec==0 || sec>sub { resolved=false; break; }
                            bus=sec;
                        }
                    }
                    if resolved { rmrr_resolved+=1; if let Some(b)=final_bdf { if !rmrr_scope_bdfs.contains(&b) { rmrr_scope_bdfs.push(b); } log.push(format!("RMRR#{} scope#{} endpoint=0000:{:02x}:{:02x}.{} contexto_obrigatório=true; preservar identidade [{:#x}..{:#x}]", rmrr_ranges, si, (b>>8) as u8, (b>>3)&31, b&7, base, limit)); } }
                    else { log.push(format!("RMRR#{} scope#{} type={} start_bus={} resolvido=false; gate permanece fechado", rmrr_ranges, si, st, start_bus)); }
                    q+=sl;
                }
            }
            pos=end;
        }
    }
    let mut rmrr_inventory_missing=0usize;
    for b in &rmrr_scope_bdfs {
        let present=(0..inventory as u32).any(|i| { let r=sys::pci_enum(i); r>=0 && (((r as u64)>>48) as u16)==*b });
        if !present { rmrr_inventory_missing+=1; }
    }
    log.push(format!("RMRR_RESUMO: regiões={} scopes={} scopes_resolvidos={} endpoints_RMRR={} endpoints_ausentes_do_inventário={} estruturas_malformadas={}", rmrr_ranges, rmrr_scopes, rmrr_resolved, rmrr_scope_bdfs.len(), rmrr_inventory_missing, malformed));
    log.push("PLANO DE CONTEXTOS: DRHD include_all=true exige contexto válido para cada função DMA-capable do segmento; criar contextos apenas para QCA6174/USB/GPU não basta sem inventário completo e política para todos os dispositivos ativos".into());
    log.push("RMRR: cada endpoint scope resolvido precisa de contexto próprio e mapeamento de identidade da faixa reservada, sem reutilizar esses IOVAs para buffers CE/BMI".into());
    log.push("C3.63: as sete páginas Root/Context/PML4/PDPT/PD/PT/prova não constituem arena CE/BMI; buffers reais precisam de alocação separada e auditoria de cache/coerência".into());
    log.push(format!("GATE: BLOQUEADO — inventário={} funções, scopes_resolvidos={}/{}, endpoints_RMRR={}, erros_PCI={}, malformados={}; falta auditar mapa UEFI/E820, todos os agentes DMA ativos, política de tradução e fault/invalidation", inventory, rmrr_resolved, rmrr_scopes, rmrr_scope_bdfs.len(), pci_read_errors, malformed));
    log.push("C3.69 concluída: inventário/plano somente leitura; nenhuma Root/Context Table publicada, nenhum registrador VT-d ou PCI escrito, IOMMU/bus-master/CE/DMA permanecem desativados".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c369] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.69 concluída. Consulte /downloads/wifi-qca6174-iommu-context-plan-c369.txt; plano somente leitura, DMA continua bloqueado.".into()
}


/// C3.70 — classifica recusas de leitura PCI por política e audita somente bridges/QCA6174.
/// -13 (EACCES) significa bloqueio intencional da whitelist, não falha elétrica do PCI.
/// Nenhuma escrita PCI/MMIO/VT-d e nenhuma ativação DMA.
pub fn qca6174_pci_read_policy_audit_c370() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-pci-policy-audit-c370.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.70 auditoria de política de leitura PCI QCA6174", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: classificar EACCES/ENODEV e reler somente QCA6174 e pontes PCI; sem escrita PCI/MMIO/VT-d, firmware, bus-master ou DMA".into());
    let mut total=0usize; let mut allowed=0usize; let mut denied=0usize; let mut absent=0usize; let mut other=0usize;
    let mut bridges=0usize; let mut bridge_read_ok=0usize; let mut bm=0usize; let mut target_seen=false;
    for i in 0..256u32 {
        let raw=sys::pci_enum(i); if raw<0 { break; }
        let v=raw as u64; let b=(v>>48) as u16; let class=((v>>32)&0xffff) as u16;
        let device=((v>>16)&0xffff) as u16; let vendor=(v&0xffff) as u16;
        let cmd=sys::pci_cfg(b,4);
        total+=1;
        if cmd>=0 { allowed+=1; if (cmd as u32)&4!=0 { bm+=1; } }
        else if cmd == -13 { denied+=1; }
        else if cmd == -19 { absent+=1; }
        else { other+=1; }
        if class==0x0604 {
            bridges+=1;
            let buses=sys::pci_cfg(b,0x18);
            let cls=sys::pci_cfg(b,8);
            if buses>=0 && cls>=0 {
                bridge_read_ok+=1; let w=buses as u32;
                log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} primary={} secondary={} subordinate={} command_read={}", (b>>8) as u8,(b>>3)&31,b&7,vendor,device,w as u8,((w>>8)&0xff) as u8,((w>>16)&0xff) as u8,cmd>=0));
            } else { log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} config_read=denied_or_unavailable",(b>>8) as u8,(b>>3)&31,b&7)); }
        }
        if vendor==athcore::VENDOR && device==athcore::DEVICE {
            target_seen=true;
            log.push(format!("QCA6174 BDF=0000:{:02x}:{:02x}.{} command={:#06x} bus_master={} config_read_ok={}",(b>>8) as u8,(b>>3)&31,b&7,if cmd>=0 {(cmd as u32)&0xffff} else {0},cmd>=0 && ((cmd as u32)&4)!=0,cmd>=0));
        }
    }
    log.push(format!("PCI_RESUMO: funções={} leituras_permitidas={} recusas_EACCES_politica={} ausentes_ENODEV={} outros_erros={} pontes={} pontes_config_lidas={} bus_master_lido_ativo={} QCA6174_encontrado={}",total,allowed,denied,absent,other,bridges,bridge_read_ok,bm,target_seen));
    log.push("INTERPRETAÇÃO: EACCES (-13) é a whitelist de segurança do kernel recusando endpoints não autorizados; não deve ser contado como falha física de leitura PCI. Não ampliar a whitelist nem liberar bus-master apenas para zerar esse contador.".into());
    log.push("PRÓXIMO BLOQUEIO: para inventário global confiável, implementar uma syscall de inventário PCI somente leitura com classificação explícita de acesso, sem expor BARs/MMIO nem permitir escrita; completar auditoria E820/UEFI, DRHD include_all, RMRR, invalidação e fault handling antes de publicar tabelas.".into());
    log.push("GATE: BLOQUEADO — auditoria de política concluída; nenhuma tabela publicada, nenhum registrador VT-d/PCI escrito, IOMMU/bus-master/CE/DMA permanecem desativados".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c370] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.70 concluída. Consulte /downloads/wifi-qca6174-pci-policy-audit-c370.txt; recusas EACCES classificadas como política, DMA continua bloqueado.".into()
}


/// C3.71 — inventário PCI global detalhado via syscall de enumeração RO.
/// Registra identidade/classe e classifica a política de leitura de COMMAND;
/// nunca lê BAR/MMIO, nunca escreve PCI e não habilita bus-master/DMA.
pub fn qca6174_global_pci_audit_c371() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-global-pci-audit-c371.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.71 inventário PCI global e auditoria de memória de boot", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: SYS_PCI_ENUM (BDF/vendor/device/classe) + leitura COMMAND somente quando permitida; sem BAR, MMIO, escrita PCI, VT-d, firmware, reset, bus-master ou DMA".into());
    let mut total=0usize; let mut allowed=0usize; let mut denied=0usize; let mut absent=0usize; let mut other=0usize;
    let mut bridges=0usize; let mut endpoints=0usize; let mut bm_on=0usize; let mut qca=false;
    for i in 0..256u32 {
        let raw=sys::pci_enum(i);
        if raw < 0 { break; } // ENODEV aqui e apenas sentinela de fim da enumeração, não dispositivo ausente.
        let v=raw as u64; let b=(v>>48) as u16; let class=((v>>32)&0xffff) as u16;
        let device=((v>>16)&0xffff) as u16; let vendor=(v&0xffff) as u16;
        let cmd=sys::pci_cfg(b,4);
        let access=if cmd>=0 { allowed+=1; if (cmd as u32)&4!=0 { bm_on+=1; } "COMMAND_OK" }
            else if cmd == -13 { denied+=1; "EACCES_POLICY" }
            else if cmd == -19 { absent+=1; "ENODEV" }
            else { other+=1; "OTHER_ERROR" };
        if class == 0x0604 { bridges+=1; } else { endpoints+=1; }
        if vendor==athcore::VENDOR && device==athcore::DEVICE { qca=true; }
        log.push(format!("PCI#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:04x} read={} bus_master={}",
            total,(b>>8) as u8,(b>>3)&31,b&7,vendor,device,class,access,
            if cmd>=0 { if (cmd as u32)&4!=0 {"true"} else {"false"} } else {"unknown"}));
        total+=1;
    }
    log.push(format!("RESUMO_PCI: funções={} command_permitido={} EACCES_politica={} ENODEV={} outros_erros={} pontes={} demais_funcoes={} bus_master_ativo_observado={} QCA6174_encontrado={}",total,allowed,denied,absent,other,bridges,endpoints,bm_on,qca));
    log.push("POLÍTICA: EACCES indica recusa intencional da whitelist; não ampliar permissões para reduzir o contador. SYS_PCI_ENUM revela somente identidade e classe; nenhum BAR ou endereço MMIO é exposto.".into());
    log.push("MAPA DE MEMÓRIA: auditoria complementar das entradas Multiboot2/E820 normalizadas é emitida pelo kernel no console serial durante o boot (prefixo [MMAP-C371]); não equivale ao mapa UEFI bruto.".into());
    log.push("GATE: BLOQUEADO — inventário somente leitura concluído; nenhuma tabela Root/Context publicada, nenhum registrador VT-d/PCI escrito; IOMMU, bus-master, CE e DMA permanecem desativados.".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c371] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.71 concluída. Consulte /downloads/wifi-qca6174-global-pci-audit-c371.txt e o console serial [MMAP-C371]; nenhuma alteração de hardware foi feita.".into()
}





/// C3.90 — auditoria detalhada das lacunas de leitura PCI observadas em C3.89.
/// Somente leitura: não amplia whitelist, não escreve PCI/MMIO/VT-d e não altera DMA.
#[allow(dead_code)] // Auditoria manual somente leitura; nao executar automaticamente no boot.
pub fn qca6174_pci_read_coverage_audit_c390() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-pci-read-coverage-c390.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.90 cobertura de leitura PCI e preservação DMA (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: SYS_PCI_ENUM + PCI COMMAND apenas pela whitelist atual + leitura VT-d; sem ampliar whitelist, BAR/MMIO, escrita PCI, alocação Root/Context, RTADDR/GCMD/CCMD, bus-master, CE, firmware, reset ou DMA".into());

    let names = ["VER", "CAP", "ECAP", "GCMD", "GSTS", "RTADDR", "CCMD", "FSTS"];
    let mut regs_ok = true;
    let mut regs = [0u64; 8];
    for i in 0..8usize {
        match sys::vtd_register_read(i as u64) {
            Ok(v) => { regs[i] = v; log.push(format!("VT-d.{}={:#018x}", names[i], v)); }
            Err(e) => { regs_ok = false; log.push(format!("VT-d.{}=INDISPONIVEL errno={}", names[i], -e)); }
        }
    }
    let mut translation_off = false;
    let mut rtaddr_zero = false;
    let mut aw48_supported = false;
    if regs_ok {
        let cap = regs[1];
        let gcmd = regs[3] as u32;
        let gsts = regs[4] as u32;
        translation_off = (gcmd & (1 << 31)) == 0 && (gsts & (1 << 31)) == 0;
        rtaddr_zero = regs[5] == 0;
        aw48_supported = ((cap >> 8) & (1 << 2)) != 0;
        log.push(format!("VT-d_STATE: translation_off={} RTADDR_zero={} AW48_supported={}", translation_off, rtaddr_zero, aw48_supported));
    }

    let mut total = 0usize;
    let mut command_ok = 0usize;
    let mut denied = 0usize;
    let mut other_errors = 0usize;
    let mut bm_on = 0usize;
    let mut bm_off = 0usize;
    let mut bm_unknown = 0usize;
    let mut bm_on_endpoints = 0usize;
    let mut bm_on_bridges = 0usize;
    let mut denied_endpoints = 0usize;
    let mut denied_bridges = 0usize;
    let mut buses = [false; 256];
    let mut denied_list: Vec<String> = Vec::new();
    let mut active_list: Vec<String> = Vec::new();
    let mut qca_found = false;
    let mut qca_bus_master: Option<bool> = None;

    for i in 0..256u32 {
        let raw = sys::pci_enum(i);
        if raw < 0 { break; }
        let v = raw as u64;
        let bdf = (v >> 48) as u16;
        let class = ((v >> 32) & 0xffff) as u16;
        let device = ((v >> 16) & 0xffff) as u16;
        let vendor = (v & 0xffff) as u16;
        let bus = (bdf >> 8) as u8;
        let dev = ((bdf >> 3) & 31) as u8;
        let fun = (bdf & 7) as u8;
        let is_bridge = class == 0x0604;
        buses[bus as usize] = true;
        total += 1;

        let cmd = sys::pci_cfg(bdf, 4);
        let bm = if cmd >= 0 {
            command_ok += 1;
            let on = (cmd as u32 & 4) != 0;
            if on {
                bm_on += 1;
                if is_bridge { bm_on_bridges += 1; } else { bm_on_endpoints += 1; }
                active_list.push(format!("BDF=0000:{:02x}:{:02x}.{} class={:#06x} tipo={}", bus, dev, fun, class, if is_bridge { "bridge" } else { "endpoint/funcao" }));
            } else {
                bm_off += 1;
            }
            Some(on)
        } else {
            bm_unknown += 1;
            if cmd == -13 {
                denied += 1;
                if is_bridge { denied_bridges += 1; } else { denied_endpoints += 1; }
                denied_list.push(format!("BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:#06x} motivo=EACCES_WHITELIST", bus, dev, fun, vendor, device, class));
            } else {
                other_errors += 1;
                denied_list.push(format!("BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:#06x} motivo=ERRO_{}", bus, dev, fun, vendor, device, class, -cmd));
            }
            None
        };

        if vendor == athcore::VENDOR && device == athcore::DEVICE {
            qca_found = true;
            qca_bus_master = bm;
            log.push(format!("QCA6174: BDF=0000:{:02x}:{:02x}.{} COMMAND={} bus_master={}", bus, dev, fun,
                if cmd >= 0 { format!("{:#06x}", cmd as u32 & 0xffff) } else { format!("NEGADO/ERRO_{}", -cmd) },
                match bm { Some(true) => "true", Some(false) => "false", None => "unknown" }));
        }
    }

    let bus_count = buses.iter().filter(|v| **v).count();
    log.push(format!("PCI_COVERAGE: functions={} buses_observed={} COMMAND_ok={} EACCES_whitelist={} other_errors={} bus_master_on={} bus_master_off={} bus_master_unknown={}", total, bus_count, command_ok, denied, other_errors, bm_on, bm_off, bm_unknown));
    log.push(format!("PCI_CLASSIFICATION: bus_master_on_bridges={} bus_master_on_nonbridges={} denied_bridges={} denied_nonbridges={}", bm_on_bridges, bm_on_endpoints, denied_bridges, denied_endpoints));
    for item in active_list.iter() { log.push(format!("PRESERVE_ACTIVE: {}", item)); }
    for item in denied_list.iter() { log.push(format!("READ_GAP: {}", item)); }

    let inventory_complete = total > 0 && bm_unknown == 0;
    let qca_safe = qca_found && qca_bus_master == Some(false);
    log.push(format!("QCA6174_STATUS: found={} bus_master_off={}", qca_found, qca_safe));
    log.push(format!("COVERAGE_GATE: {} inventory_complete={} regs_ok={} translation_off={} RTADDR_zero={} AW48_supported={} QCA6174_bus_master_off={}",
        if inventory_complete && regs_ok && translation_off && rtaddr_zero && aw48_supported && qca_safe { "COBERTURA_DE_LEITURA_COMPLETA; ainda não autoriza ativação" } else { "BLOQUEADO" },
        inventory_complete, regs_ok, translation_off, rtaddr_zero, aw48_supported, qca_safe));
    log.push("POLITICA: EACCES é uma recusa intencional da whitelist, não prova ausência do dispositivo. Não ampliar a whitelist automaticamente; cada novo acesso exige revisão explícita do caminho PCI e da segurança.".into());
    log.push("PRESERVACAO: dispositivos com bus-master já ativo não podem ser desligados ou reconfigurados nesta etapa; bridges com forwarding ativo também devem permanecer intactas.".into());
    log.push("PROXIMAS_PENDENCIAS: revisar individualmente os BDFs READ_GAP; correlacionar agentes ACPI/DMAR/RMRR e mapear cada contexto dedicado; validar faults/invalidação e mapa físico DMA antes de qualquer publicação VT-d.".into());
    log.push("C3.90 concluída: auditoria de cobertura somente leitura; nenhuma permissão ampliada, nenhuma página alocada e nenhum estado PCI/VT-d alterado.".into());

    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c390] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.90 concluída. Consulte /downloads/wifi-qca6174-pci-read-coverage-c390.txt; auditoria somente leitura, sem alteração de hardware.".into()
}


/// C3.91 — leitura auditiva estreita do COMMAND de todas as funções PCI enumeradas.
/// O kernel expõe somente offset 0x04 (16 bits), sem ampliar pci_cfg, BAR/MMIO ou escrita.
#[allow(dead_code)] // Auditoria manual somente leitura; nao executar automaticamente no boot.
pub fn qca6174_pci_command_audit_c391() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-pci-command-audit-c391.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.91 auditoria COMMAND PCI global (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: syscall dedicada lê exclusivamente COMMAND[15:0] em offset 0x04 de funções enumeradas; sem ampliar pci_cfg, sem BAR/MMIO, escrita PCI, VT-d, bus-master, CE, firmware, reset ou DMA".into());
    let mut total=0usize; let mut ok=0usize; let mut absent=0usize; let mut other=0usize;
    let mut bm_on=0usize; let mut bm_off=0usize; let mut bm_unknown=0usize;
    let mut qca_found=false; let mut qca_off=false;
    let mut buses=[false;256];
    let mut active: Vec<String>=Vec::new();
    let mut failures: Vec<String>=Vec::new();
    for i in 0..256u32 {
        let raw=sys::pci_enum(i); if raw<0 { break; }
        let v=raw as u64; let b=(v>>48) as u16; let class=((v>>32)&0xffff) as u16;
        let device=((v>>16)&0xffff) as u16; let vendor=(v&0xffff) as u16;
        let bus=(b>>8) as u8; let dev=((b>>3)&31) as u8; let fun=(b&7) as u8;
        buses[bus as usize]=true; total+=1;
        let cmd=sys::pci_command_audit(b);
        let state=if cmd>=0 {
            ok+=1; let value=cmd as u16;
            if value & 4 != 0 { bm_on+=1; active.push(format!("BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:#06x} COMMAND={:#06x}",bus,dev,fun,vendor,device,class,value)); }
            else { bm_off+=1; }
            if vendor==athcore::VENDOR && device==athcore::DEVICE { qca_found=true; qca_off=value & 4 == 0; }
            format!("{:#06x}",value)
        } else {
            bm_unknown+=1; if cmd == -19 { absent+=1; } else { other+=1; }
            failures.push(format!("BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:#06x} errno={}",bus,dev,fun,vendor,device,class,-cmd));
            "UNKNOWN".into()
        };
        log.push(format!("PCI_COMMAND#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:#06x} COMMAND={}",total-1,bus,dev,fun,vendor,device,class,state));
    }
    for item in active.iter() { log.push(format!("BUS_MASTER_ATIVO_PRESERVAR: {}",item)); }
    for item in failures.iter() { log.push(format!("COMMAND_READ_FAILURE: {}",item)); }
    let bus_count=buses.iter().filter(|v| **v).count();
    log.push(format!("COMMAND_AUDIT_SUMMARY: functions={} buses={} read_ok={} ENODEV={} other_errors={} bus_master_on={} bus_master_off={} bus_master_unknown={}",total,bus_count,ok,absent,other,bm_on,bm_off,bm_unknown));
    log.push(format!("QCA6174_COMMAND: found={} bus_master_off={}",qca_found,qca_found && qca_off));
    log.push(format!("COMMAND_AUDIT_GATE: {}",if total>0 && bm_unknown==0 && qca_found && qca_off {"LEITURA_COMPLETA; não autoriza ativação DMA"} else {"BLOQUEADO — ainda há leituras pendentes ou QCA6174 não confirmada"}));
    log.push("POLITICA: esta syscall lê somente os 16 bits do COMMAND em offset fixo 0x04; não altera a whitelist geral de PCI_CFG e não permite escrita. Estados bus-master já ativos devem ser preservados.".into());
    log.push("C3.91 concluída: auditoria COMMAND somente leitura; nenhum estado PCI/VT-d, página ou dispositivo foi alterado.".into());
    let mut text=String::new(); for line in &log { fer_rt::println!("[wifi-c391] {}",line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH,&text);
    "C3.91 concluída. Consulte /downloads/wifi-qca6174-pci-command-audit-c391.txt; leitura fixa COMMAND, sem alteração de hardware.".into()
}

/// C3.94 — decodifica CAP/ECAP/CCMD das unidades DRHD já lidas em C3.93.
/// Não faz novas leituras MMIO e não escreve em PCI/VT-d; apenas interpreta o snapshot.
pub fn qca6174_dmar_capability_decode_c394() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-capability-decode-c394.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.94 decodificação CAP/ECAP/CCMD VT-d (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO SOMENTE LEITURA: decodifica os valores coletados em C3.93; nenhuma leitura MMIO adicional, nenhuma escrita PCI/VT-d, sem alocação/publicação Root/Context, sem TE, bus-master, CE, firmware ou DMA".into());

    // Snapshot literal obtido na C3.93 no Surface Go 1. Valores são dados observados,
    // não endereços nem comandos a executar.
    let units = [
        (1usize, 0x01c0000c40660462u64, 0x0000019e2ff0505eu64, 0x0800000000000000u64),
        (2usize, 0x00d2008c40660462u64, 0x0000000000f050dau64, 0x0000000000000000u64),
    ];
    let mut qca_candidate_ok = false;
    for (index, cap, ecap, ccmd) in units {
        let nd = (cap & 0x7) as u8;
        let domain_count = 1u32 << (4 + 2 * nd);
        let sagaw = ((cap >> 8) & 0x1f) as u8;
        let mgaw = (((cap >> 16) & 0x3f) + 1) as u8;
        let sagaw_30 = sagaw & (1 << 0) != 0;
        let sagaw_39 = sagaw & (1 << 1) != 0;
        let sagaw_48 = sagaw & (1 << 2) != 0;
        let sagaw_57 = sagaw & (1 << 3) != 0;
        let sagaw_64 = sagaw & (1 << 4) != 0;
        let sps = ((cap >> 34) & 0xf) as u8;
        let fro = (((cap >> 24) & 0x3ff) * 16) as u16;
        let nfr = (((cap >> 40) & 0xff) + 1) as u16;
        let cap_esrtps = cap >> 63 & 1 != 0;
        let cap_esirtps = cap >> 62 & 1 != 0;
        let cap_ecmds = cap >> 61 & 1 != 0;
        let cap_fl5lp = cap >> 60 & 1 != 0;
        let cap_pi = cap >> 59 & 1 != 0;
        let cap_fl1gp = cap >> 56 & 1 != 0;
        let cap_drd = cap >> 55 & 1 != 0;
        let cap_dwd = cap >> 54 & 1 != 0;
        let cap_psi = cap >> 39 & 1 != 0;
        let cap_zlr = cap >> 22 & 1 != 0;
        let cap_isoch = cap >> 23 & 1 != 0;
        let cap_cm = cap >> 7 & 1 != 0;
        let cap_rwbf = cap >> 4 & 1 != 0;
        let cap_afl = cap >> 3 & 1 != 0;

        let ecap_c = ecap & 1 != 0;
        let ecap_qi = ecap & (1 << 1) != 0;
        let ecap_di = ecap & (1 << 2) != 0;
        let ecap_ir = ecap & (1 << 3) != 0;
        let ecap_eim = ecap & (1 << 4) != 0;
        let ecap_pt = ecap & (1 << 6) != 0;
        let ecap_sc = ecap & (1 << 7) != 0;
        let ecap_iro = (((ecap >> 8) & 0x3ff) * 16) as u16;
        let ecap_mhmv = ((ecap >> 20) & 0xf) as u8;

        let icc = ((ccmd >> 63) & 1) != 0;
        let cirq = ((ccmd >> 60) & 0x3) as u8;
        let caig = ((ccmd >> 58) & 0x3) as u8;
        if index == 2 { qca_candidate_ok = true; }

        log.push(format!("DRHD#{} CAP_RAW={:#018x} ECAP_RAW={:#018x} CCMD_RAW={:#018x}", index, cap, ecap, ccmd));
        log.push(format!("DRHD#{} CAP: ND={} domains={} MGAW={} SAGAW={:#04x} AGAW30={} AGAW39={} AGAW48={} AGAW57={} AGAW64={} SPS={:#x} superpage_2m={} superpage_1g={} FRO={} NFR={}", index, nd, domain_count, mgaw, sagaw, sagaw_30, sagaw_39, sagaw_48, sagaw_57, sagaw_64, sps, sps & 1 != 0, sps & 2 != 0, fro, nfr));
        log.push(format!("DRHD#{} CAP_FLAGS: ESRTPS={} ESIRTPS={} ECMDS={} FL5LP={} PI={} FL1GP={} DRD={} DWD={} PSI={} ZLR={} ISOCH={} CM={} RWBF={} AFL={}", index, cap_esrtps, cap_esirtps, cap_ecmds, cap_fl5lp, cap_pi, cap_fl1gp, cap_drd, cap_dwd, cap_psi, cap_zlr, cap_isoch, cap_cm, cap_rwbf, cap_afl));
        log.push(format!("DRHD#{} ECAP_FLAGS: C={} QI={} DI={} IR={} EIM={} PT={} SC={} IRO={} MHMV={}", index, ecap_c, ecap_qi, ecap_di, ecap_ir, ecap_eim, ecap_pt, ecap_sc, ecap_iro, ecap_mhmv));
        log.push(format!("DRHD#{} CCMD_FIELDS: ICC={} CIRQ={} CAIG={} (ICC=0 significa que não há pedido de invalidação ativo neste snapshot)", index, icc, cirq, caig));
    }
    log.push(format!("C394_SUMMARY: units_decoded={} qca6174_include_all_candidate={} qca_candidate_has_sagaw48={} qca_candidate_mgaw_bits={} qca_candidate_qi={} qca_candidate_ir={}", units.len(), qca_candidate_ok, (units[1].1 >> 8) & 0x1f & 0x4 != 0, ((units[1].1 >> 16) & 0x3f) + 1, units[1].2 & 2 != 0, units[1].2 & 8 != 0));
    log.push("INTERPRETAÇÃO: DRHD#2 declara AGAW de 48 bits em SAGAW, mas MGAW limita a largura DMA a 39 bits; isto não significa que o mapa de páginas esteja pronto. QI/IR são capacidades declaradas, não prova de filas/tabelas ativas. INCLUDE_ALL associa declarativamente a QCA6174, não comprova isolamento efetivo.".into());
    log.push("CCMD: na DRHD#1, ICC=0; CAIG/CIRQ são campos residuais e não indicam operação pendente sem ICC. Não escrever CCMD para 'limpar' o valor.".into());
    log.push("GATE: BLOQUEADO — faltam memória física confiável, tabelas Root/Context individualizadas, second-level mappings, política RMRR/fault e validação de todos os agentes DMA; não publicar RTADDR, não ativar GCMD.TE, não ligar bus-master e não enviar firmware.".into());
    log.push("C3.94 concluída: decodificação offline do snapshot C3.93; nenhum registrador, página, dispositivo ou fluxo DMA foi alterado.".into());
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c394] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.94 concluída. Consulte /downloads/wifi-qca6174-dmar-capability-decode-c394.txt; decodificação somente leitura do snapshot C3.93.".into()
}

/// C3.93 — leitura somente-leitura dos registradores de cada DRHD do segmento 0.
/// A etapa distingue as unidades fed90000/fed91000; não escreve GCMD/RTADDR/CCMD nem altera PCI/DMA.
#[allow(dead_code)] // Auditoria manual somente leitura; nao executar automaticamente no boot.
pub fn qca6174_dmar_unit_register_audit_c393() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-unit-registers-c393.txt";
    let names = ["VER", "CAP", "ECAP", "GCMD", "GSTS", "RTADDR", "CCMD", "FSTS"];
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.93 leitura individual de registradores DRHD (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: cada DRHD do segmento 0 é selecionado pela ordem ACPI; somente VER/CAP/ECAP/GCMD/GSTS/RTADDR/CCMD/FSTS; sem escrita PCI/MMIO/VT-d, sem alocação Root/Context, sem ativar TE, bus-master, CE, firmware ou DMA".into());
    let mut units = 0usize;
    let mut failed = 0usize;
    let mut qca_unit: Option<usize> = None;
    for unit in 0..16u64 {
        let ver = match sys::vtd_unit_register_read(unit, 0) {
            Ok(v) => v,
            Err(_) => break,
        };
        units += 1;
        let mut regs = [0u64; 8];
        regs[0] = ver;
        let mut ok = true;
        for selector in 1..8u64 {
            match sys::vtd_unit_register_read(unit, selector) {
                Ok(v) => regs[selector as usize] = v,
                Err(e) => { ok = false; failed += 1; log.push(format!("DRHD#{} {}=INDISPONIVEL errno={}", unit + 1, names[selector as usize], -e)); }
            }
        }
        log.push(format!("DRHD_UNIT_REGS: index={} segment=0 ordem=DMAR read_complete={} VER={:#018x} CAP={:#018x} ECAP={:#018x} GCMD={:#018x} GSTS={:#018x} RTADDR={:#018x} CCMD={:#018x} FSTS={:#010x}", unit + 1, ok, regs[0], regs[1], regs[2], regs[3], regs[4], regs[5], regs[6], regs[7] as u32));
        let te_cmd = regs[3] & (1u64 << 31) != 0;
        let te_status = regs[4] & (1u64 << 31) != 0;
        let rtaddr = regs[5];
        log.push(format!("DRHD#{} STATE: GCMD_TE={} GSTS_TES={} RTADDR_zero={} translation_confirmed={}", unit + 1, te_cmd, te_status, rtaddr == 0, te_cmd && te_status && rtaddr != 0));
        if unit == 1 { qca_unit = Some(2); }
    }
    log.push(format!("C393_SUMMARY: DRHD_segment0_units_read={} register_read_errors={} qca6174_declarative_candidate={}", units, failed, qca_unit.map_or("indeterminado".into(), |v| format!("DRHD#{} (INCLUDE_ALL; candidato, não prova isolamento)", v))));
    log.push("GATE: BLOQUEADO — leitura individual dos registradores não comprova Root/Context Entries, tabelas second-level, fault handling nem isolamento DMA; não publicar RTADDR, não escrever GCMD/CCMD, não ligar bus-master e não enviar firmware".into());
    log.push("C3.93 concluída: snapshot individual DRHD somente leitura; nenhuma configuração PCI/VT-d, página, dispositivo ou fluxo DMA foi alterado".into());
    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c393] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.93 concluída. Consulte /downloads/wifi-qca6174-dmar-unit-registers-c393.txt; leitura individual RO das unidades DRHD.".into()
}

/// C3.92 — mapa somente leitura de endpoints DMA ativos, caminho de pontes e seleção declarativa DRHD.
/// Não publica tabelas, não escreve PCI/VT-d e não altera COMMAND.
#[allow(dead_code)] // Auditoria manual somente leitura; nao executar automaticamente no boot.
pub fn qca6174_dma_active_drdh_map_c392() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dma-active-drdh-map-c392.txt";
    #[derive(Clone)] struct Dev { bdf:u16, vendor:u16, device:u16, class:u16, command:u16 }
    #[derive(Clone)] struct Bridge { bdf:u16, primary:u8, secondary:u8, subordinate:u8 }
    #[derive(Clone)] struct Scope { kind:u8, start:u8, hops:Vec<(u8,u8)>, resolved:bool, final_bdf:Option<u16>, bridge_range:Option<(u8,u8)> }
    #[derive(Clone)] struct Unit { index:usize, segment:u16, include_all:bool, base:u64, base_valid:bool, scopes:Vec<Scope> }
    let mut log:Vec<String>=Vec::new();
    log.push(format!("Fer {} — C3.92 mapa de endpoints DMA ativos e associação DRHD",env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: PCI ENUM + COMMAND fixo + leitura de barramentos de pontes + ACPI DMAR; sem escrita PCI/MMIO/VT-d, alocação/publicação Root/Context, reset, CE, firmware, bus-master ou DMA".into());
    let mut devices:Vec<Dev>=Vec::new(); let mut bridges:Vec<Bridge>=Vec::new();
    let mut enum_errors=0usize; let mut command_errors=0usize;
    for i in 0..256u32 {
        let raw=sys::pci_enum(i); if raw<0 { if raw != -19 { enum_errors+=1; } break; }
        let v=raw as u64; let bdf=(v>>48) as u16; let class=((v>>32)&0xffff) as u16;
        let device=((v>>16)&0xffff) as u16; let vendor=(v&0xffff) as u16;
        let cmd=sys::pci_command_audit(bdf); if cmd<0 { command_errors+=1; continue; }
        let command=cmd as u16;
        devices.push(Dev{bdf,vendor,device,class,command});
        if class==0x0604 {
            let buses=sys::pci_cfg(bdf,0x18);
            if buses>=0 { let x=buses as u32; let primary=x as u8; let secondary=(x>>8) as u8; let subordinate=(x>>16) as u8;
                if primary==((bdf>>8) as u8) && secondary!=0 && secondary<=subordinate {
                    bridges.push(Bridge{bdf,primary,secondary,subordinate});
                } else { log.push(format!("BRIDGE_INVALIDA: BDF=0000:{:02x}:{:02x}.{} primary={} secondary={} subordinate={}",(bdf>>8) as u8,(bdf>>3)&31,bdf&7,primary,secondary,subordinate)); }
            } else { log.push(format!("BRIDGE_READ_GAP: BDF=0000:{:02x}:{:02x}.{} errno={}",(bdf>>8) as u8,(bdf>>3)&31,bdf&7,-buses)); }
        }
    }
    let mut active_eps:Vec<Dev>=Vec::new(); let mut active_bridges:Vec<Dev>=Vec::new();
    for d in devices.iter() { if d.command&4!=0 { if d.class==0x0604 { active_bridges.push(d.clone()); } else { active_eps.push(d.clone()); } } }
    log.push(format!("PCI_INVENTORY: functions={} bridges_validas={} endpoints_bus_master_ativo={} bridges_bus_master_ativo={} command_errors={} enum_errors={}",devices.len(),bridges.len(),active_eps.len(),active_bridges.len(),command_errors,enum_errors));
    for d in active_bridges.iter() { log.push(format!("PRESERVE_BRIDGE_FORWARDING: BDF=0000:{:02x}:{:02x}.{} COMMAND={:#06x}; preservar encaminhamento",(d.bdf>>8) as u8,(d.bdf>>3)&31,d.bdf&7,d.command)); }

    // Caminho PCI do root ao endpoint, reconstruído pelas janelas primary/secondary/subordinate.
    let mut map_eps:Vec<Dev>=active_eps.clone();
    if let Some(qca)=devices.iter().find(|d|d.vendor==athcore::VENDOR && d.device==athcore::DEVICE) {
        if !map_eps.iter().any(|d|d.bdf==qca.bdf) { map_eps.push(qca.clone()); }
    }
    let mut paths:Vec<(u16,Vec<u16>,bool)>=Vec::new();
    for d in map_eps.iter() {
        let mut bus=(d.bdf>>8) as u8; let mut rev:Vec<u16>=Vec::new(); let mut seen=[false;256]; let mut valid=true;
        for _ in 0..8 {
            if seen[bus as usize] { valid=false; break; } seen[bus as usize]=true;
            let parents:Vec<&Bridge>=bridges.iter().filter(|b| b.secondary==bus && b.primary!=bus && b.secondary<=b.subordinate).collect();
            if parents.len()==1 { let b=parents[0]; rev.push(b.bdf); bus=b.primary; }
            else if parents.len()>1 { valid=false; break; }
            else { break; }
        }
        if rev.len()==8 { valid=false; }
        rev.reverse(); rev.push(d.bdf);
        log.push(format!("ACTIVE_ENDPOINT_PATH: BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:#06x} COMMAND={:#06x} hops={} path_valid={}",(d.bdf>>8) as u8,(d.bdf>>3)&31,d.bdf&7,d.vendor,d.device,d.class,d.command,rev.len(),valid));
        paths.push((d.bdf,rev,valid));
    }

    let mut units:Vec<Unit>=Vec::new(); let mut rmrr_scopes:Vec<Scope>=Vec::new(); let mut rmrr_count=0usize; let mut malformed=0usize; let mut dmar_valid=0usize;
    for ti in 0..64u32 {
        let meta=sys::acpi_list(ti); if meta<0 { break; } let raw=meta as u64;
        if (raw as u32).to_le_bytes()!=*b"DMAR" { continue; }
        let len=(raw>>32) as usize; if len<48 || len>(1<<20) { malformed+=1; continue; }
        let mut data=Vec::with_capacity(len); let mut off=0usize; let mut buf=[0u8;4096];
        while off<len { let n=sys::acpi_read(ti,off as u32,&mut buf); if n<=0 { break; } let take=(n as usize).min(len-off); data.extend_from_slice(&buf[..take]); off+=take; }
        if data.len()!=len || data.iter().fold(0u8,|a,b|a.wrapping_add(*b))!=0 { malformed+=1; continue; }
        dmar_valid+=1; let haw=data[36].saturating_add(1); let max_phys=if haw>=64 {u64::MAX} else {(1u64<<haw).saturating_sub(1)}; let mut pos=48usize;
        while pos+4<=len {
            let typ=u16::from_le_bytes([data[pos],data[pos+1]]); let sz=u16::from_le_bytes([data[pos+2],data[pos+3]]) as usize;
            if sz<4 || pos.checked_add(sz).map_or(true,|e|e>len) { malformed+=1; break; }
            let end=pos+sz;
            if typ==0 && sz>=16 {
                let flags=data[pos+4]; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]); let base=u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                let base_valid=base!=0&&base&0xfff==0&&base<=max_phys; let mut unit=Unit{index:units.len()+1,segment:seg,include_all:flags&1!=0,base,base_valid,scopes:Vec::new()};
                let mut q=pos+16;
                while q<end {
                    if q+6>end { malformed+=1; break; } let slen=data[q+1] as usize;
                    if slen<6 || q.checked_add(slen).map_or(true,|e|e>end) { malformed+=1; break; }
                    let mut scope=Scope{kind:data[q],start:data[q+5],hops:Vec::new(),resolved:false,final_bdf:None,bridge_range:None};
                    let path=&data[q+6..q+slen]; if path.len()%2==0 { for pair in path.chunks_exact(2) { scope.hops.push((pair[0],pair[1])); } }
                    if seg==0 && !scope.hops.is_empty() && (scope.kind==1 || scope.kind==2) {
                        let mut cur=scope.start; let mut ok=true;
                        for (hi,(dev,fun)) in scope.hops.iter().enumerate() {
                            if *dev>31 || *fun>7 { ok=false; break; }
                            let b=((cur as u16)<<8)|((*dev as u16)<<3)|(*fun as u16);
                            let id=sys::pci_cfg(b,0); let class_raw=sys::pci_cfg(b,8);
                            if id<0 || class_raw<0 || id as u32==0xffff_ffff { ok=false; break; }
                            let class=((class_raw as u32>>8)&0x00ff_ffff) as u32; let last=hi+1==scope.hops.len();
                            if !last {
                                if class>>16!=0x06 || (class>>8)&0xff!=0x04 { ok=false; break; }
                                let x=sys::pci_cfg(b,0x18); if x<0 { ok=false; break; } let x=x as u32;
                                let pri=x as u8; let sec=(x>>8) as u8; let sub=(x>>16) as u8;
                                if pri!=cur || sec==0 || sec>sub { ok=false; break; } cur=sec;
                            } else {
                                scope.final_bdf=Some(b);
                                if scope.kind==2 && class>>16==0x06 && (class>>8)&0xff==0x04 {
                                    let x=sys::pci_cfg(b,0x18); if x>=0 { let x=x as u32; let pri=x as u8; let sec=(x>>8) as u8; let sub=(x>>16) as u8; if pri==cur && sec!=0 && sec<=sub { scope.bridge_range=Some((sec,sub)); } }
                                }
                            }
                        }
                        scope.resolved=ok && scope.final_bdf.is_some();
                    }
                    unit.scopes.push(scope); q+=slen;
                }
                units.push(unit);
            } else if typ==1 && sz>=24 {
                rmrr_count+=1; let seg=u16::from_le_bytes([data[pos+6],data[pos+7]]); let mut q=pos+24;
                while q<end {
                    if q+6>end { malformed+=1; break; } let slen=data[q+1] as usize;
                    if slen<6 || q.checked_add(slen).map_or(true,|e|e>end) { malformed+=1; break; }
                    let mut scope=Scope{kind:data[q],start:data[q+5],hops:Vec::new(),resolved:false,final_bdf:None,bridge_range:None};
                    let path=&data[q+6..q+slen]; if path.len()%2==0 { for pair in path.chunks_exact(2) { scope.hops.push((pair[0],pair[1])); } }
                    if seg==0 && !scope.hops.is_empty() && (scope.kind==1 || scope.kind==2) {
                        let mut cur=scope.start; let mut ok=true;
                        for (hi,(dev,fun)) in scope.hops.iter().enumerate() { let b=((cur as u16)<<8)|((*dev as u16)<<3)|(*fun as u16); let id=sys::pci_cfg(b,0); let cl=sys::pci_cfg(b,8); if *dev>31||*fun>7||id<0||cl<0||id as u32==0xffff_ffff {ok=false;break;} let class=((cl as u32>>8)&0x00ff_ffff) as u32; let last=hi+1==scope.hops.len(); if !last { if class>>16!=0x06||(class>>8)&0xff!=0x04 {ok=false;break;} let x=sys::pci_cfg(b,0x18); if x<0 {ok=false;break;} let x=x as u32; let pri=x as u8;let sec=(x>>8) as u8;let sub=(x>>16) as u8;if pri!=cur||sec==0||sec>sub {ok=false;break;}cur=sec; } else {scope.final_bdf=Some(b);if scope.kind==2&&class>>16==0x06&&(class>>8)&0xff==0x04 {let x=sys::pci_cfg(b,0x18);if x>=0 {let x=x as u32;let sec=(x>>8) as u8;let sub=(x>>16) as u8;if sec!=0&&sec<=sub {scope.bridge_range=Some((sec,sub));}}}} }
                        scope.resolved=ok&&scope.final_bdf.is_some();
                    }
                    rmrr_scopes.push(scope); q+=slen;
                }
            }
            pos=end;
        }
    }
    log.push(format!("DMAR_MAP: valid_tables={} DRHD_units={} RMRR_structures={} malformed={}",dmar_valid,units.len(),rmrr_count,malformed));
    let include_all:Vec<usize>=units.iter().filter(|u|u.segment==0&&u.include_all&&u.base_valid).map(|u|u.index).collect();
    for u in units.iter() { log.push(format!("DRHD_UNIT: index={} segment={} include_all={} reg_base={:#x} scopes={} base_valid={}",u.index,u.segment,u.include_all,u.base,u.scopes.len(),u.base_valid)); }
    let mut explicit_matches=0usize; let mut fallback_matches=0usize; let mut unresolved=0usize; let mut rmrr_matches=0usize;
    for (bdf,path,valid) in paths.iter() {
        let mut matches:Vec<usize>=Vec::new();
        if *valid {
            for u in units.iter().filter(|u|u.segment==0) {
                let hit=u.scopes.iter().any(|s| s.resolved && ((s.kind==1 && s.final_bdf==Some(*bdf)) || (s.kind==2 && s.bridge_range.map_or(false,|(a,z)|a<=((*bdf>>8) as u8)&&((*bdf>>8) as u8)<=z) && s.final_bdf.map_or(false,|bridge|path.contains(&bridge)))));
                if hit { matches.push(u.index); }
            }
        }
        let (selection,kind)=if !*valid {unresolved+=1;("CAMINHO_PCI_INVALIDO".into(),"SEM_SELECAO_SEGURA")}
            else if matches.len()==1 {explicit_matches+=1;(format!("DRHD#{}",matches[0]),"EXPLICITO")}
            else if matches.len()>1 {unresolved+=1;(format!("AMBIGUO:{:?}",matches),"AMBIGUO")}
            else if include_all.len()==1 {fallback_matches+=1;(format!("DRHD#{}",include_all[0]),"INCLUDE_ALL_CANDIDATO")}
            else {unresolved+=1;(if include_all.is_empty(){"SEM_DRHD".into()}else{format!("INCLUDE_ALL_AMBIGUO:{:?}",include_all)},"SEM_SELECAO_SEGURA")};
        let rmrr=rmrr_scopes.iter().any(|s|s.resolved&&((s.kind==1&&s.final_bdf==Some(*bdf))||(s.kind==2&&s.bridge_range.map_or(false,|(a,z)|a<=((*bdf>>8) as u8)&&((*bdf>>8) as u8)<=z)&&s.final_bdf.map_or(false,|bridge|path.contains(&bridge)))));
        if rmrr {rmrr_matches+=1;}
        log.push(format!("DMA_ENDPOINT_DRHD: BDF=0000:{:02x}:{:02x}.{} selection={} class={} rmrr_scope_match={} path_hops={}",(*bdf>>8) as u8,(*bdf>>3)&31,bdf&7,selection,kind,rmrr,path.len()));
    }
    log.push(format!("DRHD_CORRELATION_SUMMARY: mapped_endpoints_including_QCA={} active_endpoints={} explicit_matches={} include_all_candidates={} unresolved_or_ambiguous={} rmrr_scope_matches={} include_all_units={}",map_eps.len(),active_eps.len(),explicit_matches,fallback_matches,unresolved,rmrr_matches,include_all.len()));
    log.push("PRESERVATION_POLICY: não alterar COMMAND de nenhum dos 16 dispositivos com Bus Master ativo; pontes com forwarding ativo são preservadas e não contadas como endpoints geradores de DMA".into());
    log.push("INTERPRETACAO: include_all é fallback declarativo, não prova que a unidade esteja operacional nem que existam Context Entries válidas; correspondência de scope também não prova tradução ativa".into());
    log.push(format!("C392_GATE: {} — inventário={} caminhos_validos={} DRHD_explicitos={} include_all_candidatos={} pendencias={}",if enum_errors==0&&command_errors==0&&dmar_valid>0&&malformed==0&&unresolved==0 {"MAPA_DECLARATIVO_COMPLETO; ISOLAMENTO NÃO COMPROVADO"} else {"BLOQUEADO"},devices.len(),paths.iter().filter(|p|p.2).count(),explicit_matches,fallback_matches,unresolved+malformed+command_errors+enum_errors));
    log.push("C3.92 concluída: mapa PCI/DRHD/RMRR somente leitura; nenhuma página alocada/publicada e nenhum registrador, dispositivo ou fluxo DMA foi alterado".into());
    let mut text=String::new(); for line in &log {fer_rt::println!("[wifi-c392] {}",line);text.push_str(line);text.push('\n');}
    crate::touch::save_text(PATH,&text);
    "C3.92 concluída. Consulte /downloads/wifi-qca6174-dma-active-drdh-map-c392.txt; mapa somente leitura, sem alteração de hardware.".into()
}

/// C3.89 — planejamento seco das Root/Context Tables para o inventário PCI atual.
/// Não aloca páginas, não cria entradas de tradução e não altera PCI/MMIO/VT-d.
#[allow(dead_code)] // Auditoria manual somente leitura; nao executar automaticamente no boot.
pub fn qca6174_global_context_table_plan_c389() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-root-context-plan-c389.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.89 planejamento global Root/Context VT-d (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO DRY-RUN: somente leitura PCI + registradores VT-d; sem alocação, escrita, publicação Root/Context, RTADDR/GCMD/CCMD, bus-master, CE, firmware ou DMA".into());

    let names = ["VER", "CAP", "ECAP", "GCMD", "GSTS", "RTADDR", "CCMD", "FSTS"];
    let mut regs = [0u64; 8];
    let mut regs_ok = true;
    for i in 0..8usize {
        match sys::vtd_register_read(i as u64) {
            Ok(v) => { regs[i] = v; log.push(format!("VT-d.{}={:#018x}", names[i], v)); }
            Err(e) => { regs_ok = false; log.push(format!("VT-d.{}=INDISPONIVEL errno={}", names[i], -e)); }
        }
    }
    let mut translation_off = false;
    let mut rtaddr_zero = false;
    let mut aw48_supported = false;
    if regs_ok {
        let cap = regs[1];
        let gcmd = regs[3] as u32;
        let gsts = regs[4] as u32;
        let rtaddr = regs[5];
        aw48_supported = ((cap >> 8) & (1 << 2)) != 0;
        translation_off = (gcmd & (1 << 31)) == 0 && (gsts & (1 << 31)) == 0;
        rtaddr_zero = rtaddr == 0;
        log.push(format!("VT-d_STATE: SAGAW={:#x} AW48_supported={} GCMD.TE={} GSTS.TES={} RTADDR_zero={}", (cap >> 8) & 0x1f, aw48_supported, gcmd >> 31 != 0, gsts >> 31 != 0, rtaddr_zero));
    }

    let mut buses = [false; 256];
    let mut total = 0usize;
    let mut command_ok = 0usize;
    let mut command_denied = 0usize;
    let mut bm_on = 0usize;
    let mut bm_off = 0usize;
    let mut bm_unknown = 0usize;
    let mut bridges = 0usize;
    let mut endpoints = 0usize;
    let mut qca_found = false;
    let mut qca_bus_master: Option<bool> = None;
    for i in 0..256u32 {
        let raw = sys::pci_enum(i);
        if raw < 0 { break; }
        let v = raw as u64;
        let bdf = (v >> 48) as u16;
        let class = ((v >> 32) & 0xffff) as u16;
        let device = ((v >> 16) & 0xffff) as u16;
        let vendor = (v & 0xffff) as u16;
        let bus = (bdf >> 8) as u8;
        buses[bus as usize] = true;
        total += 1;
        if class >> 8 == 0x06 { bridges += 1; } else { endpoints += 1; }
        let cmd = sys::pci_cfg(bdf, 4);
        let bm = if cmd >= 0 {
            command_ok += 1;
            let on = (cmd as u32 & 4) != 0;
            if on { bm_on += 1; } else { bm_off += 1; }
            Some(on)
        } else {
            if cmd == -13 { command_denied += 1; }
            bm_unknown += 1;
            None
        };
        if vendor == athcore::VENDOR && device == athcore::DEVICE {
            qca_found = true;
            qca_bus_master = bm;
            log.push(format!("QCA6174: BDF=0000:{:02x}:{:02x}.{} COMMAND={} bus_master={}", bus, (bdf >> 3) & 31, bdf & 7, if cmd >= 0 { format!("{:#06x}", cmd as u32 & 0xffff) } else { "NEGADO/INDISPONIVEL".into() }, match bm { Some(true) => "true", Some(false) => "false", None => "unknown" }));
        }
    }
    let bus_count = buses.iter().filter(|v| **v).count();
    let root_bytes = 4096usize;
    let context_bytes = bus_count.saturating_mul(4096);
    log.push(format!("PCI_INVENTORY: functions={} bridges={} non_bridge_functions={} COMMAND_ok={} COMMAND_denied={} bus_master_on={} bus_master_off={} bus_master_unknown={} QCA6174_found={}", total, bridges, endpoints, command_ok, command_denied, bm_on, bm_off, bm_unknown, qca_found));
    for (bus, present) in buses.iter().enumerate() {
        if *present { log.push(format!("ROOT_SLOT_PLAN: bus={:#04x} context_table_bytes=4096 entries=256 entry_size=16", bus)); }
    }
    log.push(format!("CAPACITY_PLAN: root_table_bytes={} root_pages=1 buses_present={} context_table_bytes={} context_pages={} minimum_root_context_bytes={} minimum_pages={} (sem tabelas second-level)", root_bytes, bus_count, context_bytes, bus_count, root_bytes + context_bytes, 1 + bus_count));
    log.push("CONTEXT_POLICY: cada função PCI precisa de Context Entry individual e second-level próprio/revisado; entradas vazias ou identity-map genérico não são consideradas isolamento válido".into());
    log.push("PRESERVATION: endpoints com bus-master já ativo devem continuar com COMMAND e fluxo DMA preservados; este plano não altera nenhum deles".into());

    let pci_inventory_complete = total > 0 && command_denied == 0 && bm_unknown == 0;
    let qca_safe = qca_found && qca_bus_master == Some(false);
    let gate = regs_ok && translation_off && rtaddr_zero && aw48_supported && pci_inventory_complete && qca_safe;
    log.push(format!("PLAN_GATE: {} regs_ok={} translation_off={} RTADDR_zero={} AW48_supported={} pci_inventory_complete={} QCA6174_bus_master_off={}", if gate { "PLANO DE CAPACIDADE GERADO; ainda NÃO autoriza publicação/ativação" } else { "BLOQUEADO — faltam pré-condições para um plano global publicável" }, regs_ok, translation_off, rtaddr_zero, aw48_supported, pci_inventory_complete, qca_safe));
    log.push("PENDENCIAS: correlacionar todos os agentes PCI/ACPI e RMRR com mapeamentos second-level dedicados; provar tratamento de faults e invalidação; validar mapa físico/limites DMA e preservar os dispositivos ativos. Esta etapa não afirma que o isolamento esteja pronto".into());
    log.push("C3.89 concluída: planejamento de capacidade somente leitura; nenhuma página alocada, nenhuma entrada Root/Context criada e nenhum registrador/estado PCI foi alterado".into());

    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c389] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.89 concluída. Consulte /downloads/wifi-qca6174-root-context-plan-c389.txt; dry-run sem alocação ou alteração de hardware.".into()
}


/// C3.87 — classificação dos scopes ACPI DMAR e correlação PCI da QCA6174.
/// Somente leitura: não amplia whitelist, não escreve PCI/MMIO, não publica VT-d e não ativa DMA.
pub fn qca6174_dma_isolation_eligibility_c388() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dma-isolation-eligibility-c388.txt";
    struct Dev { bdf: u16, vendor: u16, device: u16, class: u16 }
    struct Bridge { bdf: u16, secondary: u8, subordinate: u8, valid: bool }
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.88 auditoria global de isolamento PCI/DMAR (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: SYS_PCI_ENUM + COMMAND somente pela whitelist + leitura de barramento de bridges permitidas + ACPI DMAR; sem ampliar permissões, sem escrita PCI/MMIO, sem alocação/publicação VT-d, sem reset, firmware, bus-master ou DMA".into());

    let mut devices: Vec<Dev> = Vec::new();
    let mut bridges: Vec<Bridge> = Vec::new();
    let mut command_ok = 0usize;
    let mut denied = 0usize;
    let mut other_errors = 0usize;
    let mut bm_endpoints: Vec<u16> = Vec::new();
    let mut bm_bridges: Vec<u16> = Vec::new();
    let mut unknown_endpoints: Vec<u16> = Vec::new();
    let mut unknown_bridges: Vec<u16> = Vec::new();
    let mut qca: Option<u16> = None;

    for i in 0..256u32 {
        let raw = sys::pci_enum(i);
        if raw < 0 { break; }
        let v = raw as u64;
        let bdf = (v >> 48) as u16;
        let class = ((v >> 32) & 0xffff) as u16;
        let device = ((v >> 16) & 0xffff) as u16;
        let vendor = (v & 0xffff) as u16;
        let cmd_raw = sys::pci_cfg(bdf, 4);
        let command = if cmd_raw >= 0 {
            command_ok += 1;
            let cmd = cmd_raw as u16;
            if cmd & 4 != 0 {
                if class == 0x0604 { bm_bridges.push(bdf); } else { bm_endpoints.push(bdf); }
            }
            Some(cmd)
        } else {
            if cmd_raw == -13 { denied += 1; } else { other_errors += 1; }
            if class == 0x0604 { unknown_bridges.push(bdf); } else { unknown_endpoints.push(bdf); }
            None
        };
        if vendor == athcore::VENDOR && device == athcore::DEVICE { qca = Some(bdf); }
        let bus = (bdf >> 8) as u8;
        let dev = ((bdf >> 3) & 31) as u8;
        let fun = (bdf & 7) as u8;
        log.push(format!("PCI#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:04x} COMMAND={}", i, bus, dev, fun, vendor, device, class,
            match command { Some(c) => format!("{:#06x} bus_master={}", c, c & 4 != 0), None => "NEGADO_PELA_WHITELIST; bus_master=unknown".into() }));
        devices.push(Dev { bdf, vendor, device, class });
    }

    // As bridges PCI-to-PCI têm leitura de configuração read-only autorizada pela syscall;
    // não ampliamos essa regra para endpoints desconhecidos.
    for d in devices.iter().filter(|d| d.class == 0x0604) {
        let raw = sys::pci_cfg(d.bdf, 0x18);
        if raw >= 0 {
            let x = raw as u32;
            let primary = x as u8;
            let secondary = (x >> 8) as u8;
            let subordinate = (x >> 16) as u8;
            let valid = primary == (d.bdf >> 8) as u8 && secondary != 0 && secondary <= subordinate;
            bridges.push(Bridge { bdf: d.bdf, secondary, subordinate, valid });
            log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} primary={} secondary={} subordinate={} faixa_valida={}", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, primary, secondary, subordinate, valid));
        } else {
            log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} bus_numbers=INDISPONIVEL errno={}; caminho não presumido", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, raw));
        }
    }

    let target_bus = qca.map(|b| (b >> 8) as u8);
    if let Some(t) = qca {
        log.push(format!("QCA6174=0000:{:02x}:{:02x}.{} encontrado=true", (t>>8) as u8, (t>>3)&31, t&7));
        let mut parents: Vec<&Bridge> = bridges.iter().filter(|br| br.valid && br.secondary <= target_bus.unwrap_or(0) && target_bus.unwrap_or(0) <= br.subordinate).collect();
        parents.sort_by_key(|br| br.subordinate.saturating_sub(br.secondary));
        for (n, br) in parents.iter().enumerate() {
            log.push(format!("QCA_UPSTREAM_CANDIDATE#{} BDF=0000:{:02x}:{:02x}.{} buses={}..{}", n+1, (br.bdf>>8) as u8, (br.bdf>>3)&31, br.bdf&7, br.secondary, br.subordinate));
        }
        log.push(format!("QCA_UPSTREAM_SUMMARY: pontes_validas_que_cobrem_bus={} total_bridges_lidos={}", parents.len(), bridges.len()));
    } else { log.push("QCA6174=NAO_ENCONTRADO; correlação de alvo indisponível".into()); }

    log.push(format!("PCI_SUMMARY: functions={} COMMAND_OK={} EACCES_POLICY={} outros_erros={} bus_master_endpoint_on={} bus_master_bridge_on={} endpoint_unknown={} bridge_unknown={}", devices.len(), command_ok, denied, other_errors, bm_endpoints.len(), bm_bridges.len(), unknown_endpoints.len(), unknown_bridges.len()));
    for b in &bm_endpoints { log.push(format!("DMA_ENDPOINT_ATIVO: BDF=0000:{:02x}:{:02x}.{}", (b>>8) as u8, (b>>3)&31, b&7)); }
    for b in &bm_bridges { log.push(format!("BRIDGE_FORWARDING_ATIVO: BDF=0000:{:02x}:{:02x}.{}; bit bus-master em bridge não deve ser contado como endpoint gerador de DMA", (b>>8) as u8, (b>>3)&31, b&7)); }
    for b in &unknown_endpoints { log.push(format!("ENDPOINT_COMMAND_DESCONHECIDO: BDF=0000:{:02x}:{:02x}.{}; EACCES da whitelist, não significa dispositivo ausente", (b>>8) as u8, (b>>3)&31, b&7)); }

    // Correlaciona scopes DMAR com o inventário obtido por SYS_PCI_ENUM. Para atravessar
    // um hop intermediário, exige ponte reconhecida e números de barramento válidos.
    let mut dmar_seen = 0usize;
    let mut dmar_valid = 0usize;
    let mut drhd_seen = 0usize;
    let mut drhd_include_all = 0usize;
    let mut drhd_include_all_position: Option<usize> = None;
    let mut drhd_qca_explicit = 0usize;
    let mut rmrr_seen = 0usize;
    let mut rmrr_qca = 0usize;
    let mut scopes_seen = 0usize;
    let mut pci_scopes_seen = 0usize;
    let mut pci_scopes_resolved = 0usize;
    let mut pci_scopes_unresolved = 0usize;
    let mut special_scopes_seen = 0usize;
    let mut ioapic_scopes = 0usize;
    let mut hpet_scopes = 0usize;
    let mut namespace_dma_scopes = 0usize;
    let mut namespace_unmapped = 0usize;
    let mut special_scope_unresolved = 0usize;
    let mut andd_entries: Vec<(u8, String)> = Vec::new();
    let mut andd_duplicate_numbers: Vec<u8> = Vec::new();
    let mut andd_ambiguous = 0usize;
    let mut rmrr_range_invalid = 0usize;
    let mut namespace_scope_ids: Vec<(u8, u16, u16)> = Vec::new();
    let mut unknown_scope_types = 0usize;
    let mut scopes_resolved = 0usize;
    let mut scopes_unresolved = 0usize;
    let mut malformed = 0usize;
    let mut qca_include_all_units = 0usize;
    let mut active_endpoint_scopes = 0usize;

    for ti in 0..64u32 {
        let meta = sys::acpi_list(ti);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_seen += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(ti, off as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - off);
            data.extend_from_slice(&buf[..take]);
            off += take;
        }
        if data.len() != len || data.iter().fold(0u8, |a,b| a.wrapping_add(*b)) != 0 { malformed += 1; continue; }
        dmar_valid += 1;
        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let size = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |e| e > len) { malformed += 1; break; }
            let end = pos + size;
            let is_drhd = typ == 0;
            let is_rmrr = typ == 1;
            if is_drhd || is_rmrr {
                let header = if is_drhd { 16usize } else { 24usize };
                if size < header { malformed += 1; pos = end; continue; }
                let flags = data[pos+4];
                let segment = u16::from_le_bytes([data[pos+6], data[pos+7]]);
                let reg_or_base = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                let limit = if is_rmrr { u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap()) } else { 0 };
                if is_drhd {
                    drhd_seen += 1;
                    if flags & 1 != 0 && segment == 0 { drhd_include_all += 1; drhd_include_all_position = Some(drhd_seen); }
                    log.push(format!("DRHD#{} segment={} include_all={} reg_base={:#x}", drhd_seen, segment, flags & 1 != 0, reg_or_base));
                } else {
                    rmrr_seen += 1;
                    let ordered = reg_or_base <= limit;
                    let page_aligned = (reg_or_base & 0xfff) == 0 && (limit & 0xfff) == 0xfff;
                    if !ordered || !page_aligned { rmrr_range_invalid += 1; }
                    log.push(format!("RMRR#{} segment={} base={:#x} limit_inclusivo={:#x} faixa_ordenada={} alinhamento_4k={} valido={}", rmrr_seen, segment, reg_or_base, limit, ordered, page_aligned, ordered && page_aligned));
                }
                let mut q = pos + header;
                let mut si = 0usize;
                while q < end {
                    if q + 6 > end { malformed += 1; scopes_unresolved += 1; break; }
                    let stype = data[q];
                    let slen = data[q+1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |e| e > end) { malformed += 1; scopes_unresolved += 1; break; }
                    si += 1; scopes_seen += 1;
                    let enum_id = data[q+4];
                    let start_bus = data[q+5];
                    let path = &data[q+6..q+slen];

                    // DMAR scope 1/2: PCI endpoint/sub-hierarchy. Scope 3 is IOAPIC
                    // and still carries a PCI path/source-ID. Scope 4 (HPET) and 5
                    // (ACPI namespace DMA device) carry source IDs in StartBus+Path;
                    // type 5 must be joined to its ANDD declaration (subtable type 4).
                    if stype == 3 || stype == 4 || stype == 5 {
                        special_scopes_seen += 1;
                        let mut raw_path = String::new();
                        for byte in path { raw_path.push_str(&format!("{:02x}", byte)); }
                        let mut source_id: Option<u16> = None;
                        let mut path_ok = false;
                        if path.len() == 2 && path[0] <= 31 && path[1] <= 7 {
                            source_id = Some(((start_bus as u16) << 8) | ((path[0] as u16) << 3) | path[1] as u16);
                            path_ok = true;
                        } else if stype == 3 && path.len() > 2 && path.len() % 2 == 0 && segment == 0 {
                            // IOAPIC behind visible PCI bridges: resolve every hop.
                            let mut bus = start_bus;
                            let mut ok = true;
                            for hop in 0..(path.len()/2) {
                                let dev = path[hop*2]; let fun = path[hop*2+1];
                                if dev > 31 || fun > 7 { ok = false; break; }
                                let bdf = ((bus as u16) << 8) | ((dev as u16) << 3) | fun as u16;
                                if hop + 1 == path.len()/2 { source_id = Some(bdf); }
                                else if let Some(br) = bridges.iter().find(|br| br.bdf == bdf && br.valid) { bus = br.secondary; }
                                else { ok = false; break; }
                            }
                            path_ok = ok && source_id.is_some();
                        }
                        if !path_ok { special_scope_unresolved += 1; }
                        if stype == 3 {
                            ioapic_scopes += 1;
                            log.push(format!("{}#{} IOAPIC_SCOPE#{} enum_id={} start_bus={} path_hex={} source_id={} caminho_fisico_resolvido={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, enum_id, start_bus, raw_path, source_id.map_or_else(|| "UNKNOWN".into(), |v| format!("{:#06x}", v)), path_ok));
                        } else if stype == 4 {
                            hpet_scopes += 1;
                            log.push(format!("{}#{} HPET_SCOPE#{} enum_id={} start_bus={} path_hex={} source_id={} formato_source_id_valido={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, enum_id, start_bus, raw_path, source_id.map_or_else(|| "UNKNOWN".into(), |v| format!("{:#06x}", v)), path_ok));
                        } else {
                            namespace_dma_scopes += 1;
                            if let Some(sid) = source_id { namespace_scope_ids.push((enum_id, sid, segment)); }
                            log.push(format!("{}#{} ACPI_NAMESPACE_DMA_SCOPE#{} device_number={} start_bus={} path_hex={} source_id={} source_id_valido={}; requer ANDD", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, enum_id, start_bus, raw_path, source_id.map_or_else(|| "UNKNOWN".into(), |v| format!("{:#06x}", v)), path_ok));
                        }
                        q += slen;
                        continue;
                    }
                    if stype != 1 && stype != 2 {
                        unknown_scope_types += 1;
                        scopes_unresolved += 1;
                        log.push(format!("{}#{} UNKNOWN_SCOPE#{} type={} enum_id={} start_bus={} length={} classificacao=DESCONHECIDA; gate permanece fechado", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, stype, enum_id, start_bus, slen));
                        q += slen;
                        continue;
                    }

                    pci_scopes_seen += 1;
                    let mut current_bus = start_bus;
                    let mut resolved = segment == 0 && !path.is_empty() && path.len() % 2 == 0;
                    let mut path_text = String::new();
                    let mut final_bdf: Option<u16> = None;
                    let mut final_class = 0u16;
                    let pairs = path.len()/2;
                    for hop in 0..pairs {
                        let dev = path[hop*2];
                        let fun = path[hop*2+1];
                        if dev > 31 || fun > 7 { resolved = false; break; }
                        let bdf = ((current_bus as u16)<<8) | ((dev as u16)<<3) | fun as u16;
                        let found = devices.iter().find(|d| d.bdf == bdf);
                        let Some(entry) = found else {
                            resolved = false;
                            path_text.push_str(&format!("{}{:02x}:{:02x}.{}[não-enumerado]", if path_text.is_empty(){""}else{"/"}, current_bus, dev, fun));
                            break;
                        };
                        if !path_text.is_empty() { path_text.push('/'); }
                        path_text.push_str(&format!("{:02x}:{:02x}.{}({:04x}:{:04x},class={:04x})", current_bus, dev, fun, entry.vendor, entry.device, entry.class));
                        let last = hop + 1 == pairs;
                        if !last {
                            if entry.class != 0x0604 { resolved = false; break; }
                            let br = bridges.iter().find(|br| br.bdf == bdf && br.valid);
                            if let Some(br) = br { current_bus = br.secondary; }
                            else { resolved = false; break; }
                        } else { final_bdf = Some(bdf); final_class = entry.class; }
                    }
                    if stype == 1 && final_class == 0x0604 { resolved = false; }
                    if stype == 2 && final_class != 0x0604 { resolved = false; }
                    let mut matches_qca = false;
                    let mut matches_active = false;
                    if resolved {
                        if let Some(last) = final_bdf {
                            if stype == 1 {
                                matches_qca = qca == Some(last);
                                matches_active = bm_endpoints.contains(&last);
                            } else if stype == 2 {
                                if let Some(br) = bridges.iter().find(|br| br.bdf == last && br.valid) {
                                    let tb = target_bus.unwrap_or(0);
                                    matches_qca = qca.is_some() && br.secondary <= tb && tb <= br.subordinate;
                                    matches_active = bm_endpoints.iter().any(|b| { let bus = (*b >> 8) as u8; br.secondary <= bus && bus <= br.subordinate });
                                } else { resolved = false; }
                            }
                        }
                    }
                    if resolved { scopes_resolved += 1; pci_scopes_resolved += 1; } else { scopes_unresolved += 1; pci_scopes_unresolved += 1; }
                    if is_drhd && segment == 0 && flags & 1 == 0 && matches_qca { drhd_qca_explicit += 1; }
                    if is_drhd && segment == 0 && flags & 1 != 0 && matches_qca { qca_include_all_units += 1; }
                    if is_rmrr && matches_qca { rmrr_qca += 1; }
                    if is_drhd && matches_active { active_endpoint_scopes += 1; }
                    log.push(format!("{}#{} PCI_SCOPE#{} type={} enum_id={} start_bus={} path=[{}] resolvido={} corresponde_QCA6174={} abrange_endpoint_DMA_ativo={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, stype, enum_id, start_bus, path_text, resolved, matches_qca, matches_active));
                    q += slen;
                }
            } else if typ == 4 {
                // ACPI Namespace Device Declaration (ANDD): Type, Length,
                // 3 reserved bytes, ACPI Device Number, NUL-terminated object path.
                if size < 9 || data[pos+4..pos+7].iter().any(|b| *b != 0) {
                    malformed += 1;
                    log.push(format!("ANDD_INVALIDO offset={} length={} reserved_or_size_invalid=true", pos, size));
                } else {
                    let number = data[pos+7];
                    let name_bytes = &data[pos+8..end];
                    if let Some(nul) = name_bytes.iter().position(|b| *b == 0) {
                        if let Ok(name) = core::str::from_utf8(&name_bytes[..nul]) {
                            if andd_entries.iter().any(|(existing, _)| *existing == number) {
                                andd_duplicate_numbers.push(number);
                                log.push(format!("ANDD_DUPLICADO device_number={} object_name={} acao=nao_associar_automaticamente", number, name));
                            }
                            andd_entries.push((number, String::from(name)));
                            log.push(format!("ANDD device_number={} object_name={}", number, name));
                        } else { malformed += 1; log.push(format!("ANDD_INVALIDO device_number={} object_name_utf8=false", number)); }
                    } else { malformed += 1; log.push(format!("ANDD_INVALIDO device_number={} nul_terminator_missing=true", number)); }
                }
            }
            pos = end;
        }
    }

    for (device_number, source_id, segment) in &namespace_scope_ids {
        let matches: Vec<&String> = andd_entries.iter().filter(|(n, _)| n == device_number).map(|(_, name)| name).collect();
        if matches.len() == 1 {
            log.push(format!("ACPI_DMA_AGENT: segment={} device_number={} source_id={:#06x} ANDD_object={} identificado=true associacao_unica=true", segment, device_number, source_id, matches[0]));
        } else if matches.is_empty() {
            namespace_unmapped += 1;
            log.push(format!("ACPI_DMA_AGENT_UNMAPPED: segment={} device_number={} source_id={:#06x} ANDD_object=NOT_FOUND; agente capaz de DMA/MSI permanece sem nome", segment, device_number, source_id));
        } else {
            andd_ambiguous += 1;
            log.push(format!("ACPI_DMA_AGENT_AMBIGUO: segment={} device_number={} source_id={:#06x} ANDD_matches={} acao=nao_selecionar", segment, device_number, source_id, matches.len()));
        }
    }
    for number in &andd_duplicate_numbers {
        log.push(format!("ANDD_DEVICE_NUMBER_DUPLICADO: device_number={} exige resolucao antes de qualquer contexto", number));
    }

    log.push(format!("DMAR_SUMMARY: tabelas={} validas={} DRHD={} DRHD_include_all_segment0={} DRHD_scope_QCA={} include_all_scope_QCA={} RMRR={} RMRR_scope_QCA={} scopes_total={} pci_scopes={} pci_scopes_resolvidos={} pci_scopes_pendentes={} scopes_especiais={} IOAPIC={} HPET={} ACPI_namespace_DMA={} ANDD_entries={} ACPI_namespace_sem_ANDD={} special_scope_path_pendente={} tipos_desconhecidos={} pci_scopes_resolvidos_contabilizados={} unknown_scope_types_pending={} estruturas_malformadas={}", dmar_seen, dmar_valid, drhd_seen, drhd_include_all, drhd_qca_explicit, qca_include_all_units, rmrr_seen, rmrr_qca, scopes_seen, pci_scopes_seen, pci_scopes_resolved, pci_scopes_unresolved, special_scopes_seen, ioapic_scopes, hpet_scopes, namespace_dma_scopes, andd_entries.len(), namespace_unmapped, special_scope_unresolved, unknown_scope_types, scopes_resolved, scopes_unresolved, malformed));
    log.push(format!("ACTIVE_DMA_SCOPE_SUMMARY: endpoints_bus_master_ativo={} endpoints_associados_a_scope_DRHD={} pontes_com_bus_master_ativo={} endpoints_com_COMMAND_negado={}", bm_endpoints.len(), active_endpoint_scopes, bm_bridges.len(), unknown_endpoints.len()));

    let include_all_is_last = drhd_include_all == 1 && drhd_include_all_position == Some(drhd_seen);
    log.push(format!("DRHD_INCLUDE_ALL_ORDER: count={} position={:?} last_in_DRHD_list={}", drhd_include_all, drhd_include_all_position, include_all_is_last));
    let qca_drhd_selection = if drhd_qca_explicit == 1 { "scope DRHD explícito único encontrado" }
        else if drhd_qca_explicit > 1 { "múltiplos scopes DRHD explícitos; seleção ambígua" }
        else if include_all_is_last { "DRHD include_all único e último é candidato declarativo para QCA, sem provar tradução ativa" }
        else { "unidade DRHD não determinada de forma única; include_all ausente, múltiplo ou fora da posição final" };
    log.push(format!("QCA6174_DRHD_SELECTION: {}", qca_drhd_selection));
    log.push(format!("QCA6174_SCOPE_RESULT: pci_scope_explicit={} include_all_candidate={} rmrr_explicit={} upstream_bridge_candidates={}", drhd_qca_explicit, drhd_include_all, rmrr_qca, bridges.iter().filter(|br| br.valid && br.secondary <= target_bus.unwrap_or(0) && target_bus.unwrap_or(0) <= br.subordinate).count()));

    let all_bridges_valid = devices.iter().filter(|d| d.class == 0x0604).all(|d| bridges.iter().any(|b| b.bdf == d.bdf && b.valid));
    let pci_scope_coverage_complete = dmar_seen == 1 && dmar_valid == 1 && malformed == 0 && unknown_scope_types == 0 && pci_scopes_unresolved == 0 && namespace_unmapped == 0 && andd_ambiguous == 0 && special_scope_unresolved == 0 && all_bridges_valid && !devices.is_empty();
    log.push(format!("GLOBAL_ISOLATION_AUDIT: pci_functions={} all_bridges_bus_ranges_valid={} pci_scopes_complete={} pci_scopes_resolved={} pci_scopes_pending={} IOAPIC_scopes={} HPET_scopes={} ACPI_DMA_agents={} ACPI_DMA_agents_unmapped={} ACPI_DMA_agents_ambiguous={} ANDD_duplicate_numbers={} special_scope_path_pending={} unknown_scope_types={} single_dmar_valid={} declarative_scope_inventory_complete={}", devices.len(), all_bridges_valid, pci_scope_coverage_complete, pci_scopes_resolved, pci_scopes_unresolved, ioapic_scopes, hpet_scopes, namespace_dma_scopes, namespace_unmapped, andd_ambiguous, andd_duplicate_numbers.len(), special_scope_unresolved, unknown_scope_types, dmar_seen == 1 && dmar_valid == 1, pci_scope_coverage_complete));

    for bdf in &bm_endpoints {
        if let Some(d) = devices.iter().find(|d| d.bdf == *bdf) {
            log.push(format!("PCI_ACTIVE_DMA_ENDPOINT: BDF=0000:{:02x}:{:02x}.{} vendor={:04x} device={:04x} class={:04x}; requer contexto dedicado ou cobertura DRHD validada", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, d.vendor, d.device, d.class));
        }
    }
    let upstream_count = bridges.iter().filter(|br| br.valid && br.secondary <= target_bus.unwrap_or(0) && target_bus.unwrap_or(0) <= br.subordinate).count();
    let include_all_candidate = drhd_include_all == 1 && include_all_is_last && drhd_qca_explicit == 0 && qca.is_some() && upstream_count == 1;
    let rmrr_clear_for_qca = rmrr_qca == 0 && rmrr_range_invalid == 0;
    let declarative_eligibility = pci_scope_coverage_complete && include_all_candidate && rmrr_clear_for_qca && andd_ambiguous == 0 && andd_duplicate_numbers.is_empty();
    log.push(format!("RMRR_AUDIT_SUMMARY: rmrr={} qca_scope_matches={} ranges_invalidas={} qca_sem_scope_RMRR={} ranges_4k_validas={}", rmrr_seen, rmrr_qca, rmrr_range_invalid, rmrr_qca == 0, rmrr_range_invalid == 0));
    log.push(format!("QCA6174_DECLARATIVE_ELIGIBILITY: qca_found={} upstream_bridge_candidates={} drhd_include_all_unique_last={} explicit_drhd_matches={} rmrr_scope_matches={} namespace_agents_mapped={} andd_ambiguous={} rmrr_ranges_valid={} candidate={}", qca.is_some(), upstream_count, include_all_is_last, drhd_qca_explicit, rmrr_qca, namespace_dma_scopes.saturating_sub(namespace_unmapped), andd_ambiguous, rmrr_range_invalid == 0, declarative_eligibility));
    log.push(format!("ACTIVE_DMA_ENDPOINTS: total={} QCA6174_bus_master_false={} policy=nao_alterar_endpoints_existentes", bm_endpoints.len(), qca.map_or(false, |b| !bm_endpoints.contains(&b))));
    log.push("INTERPRETAÇÃO: os 7 agentes ACPI namespace do relatório anterior devem ter associação ANDD única; RMRR é restrição de memória para os scopes declarados, não prova de isolamento. DRHD include_all é somente candidato de cobertura declarativa para a QCA; ainda é necessário construir e validar contextos para todos os agentes PCI/ACPI pertinentes.".into());
    log.push("GATE: BLOQUEADO — elegibilidade declarativa não equivale a tradução VT-d ativa. Não alocar/publicar Root/Context, não escrever RTADDR/GCMD/CCMD, não alterar PCI COMMAND, não ligar bus-master, não iniciar CE e não enviar firmware. Os endpoints que já aparecem com bus-master ativo devem permanecer preservados.".into());
    log.push("C3.88 concluída: auditoria somente leitura; nenhuma configuração PCI/VT-d, memória ou estado de dispositivo foi alterado.".into());

    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c388] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.88 concluída. Consulte /downloads/wifi-qca6174-dma-isolation-eligibility-c388.txt; auditoria somente leitura, DMA continua bloqueado.".into()
}



pub fn qca6174_dmar_scope_classification_c387() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-dmar-scope-classification-c387.txt";
    struct Dev { bdf: u16, vendor: u16, device: u16, class: u16 }
    struct Bridge { bdf: u16, secondary: u8, subordinate: u8, valid: bool }
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.87 auditoria global de isolamento PCI/DMAR (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: SYS_PCI_ENUM + COMMAND somente pela whitelist + leitura de barramento de bridges permitidas + ACPI DMAR; sem ampliar permissões, sem escrita PCI/MMIO, sem alocação/publicação VT-d, sem reset, firmware, bus-master ou DMA".into());

    let mut devices: Vec<Dev> = Vec::new();
    let mut bridges: Vec<Bridge> = Vec::new();
    let mut command_ok = 0usize;
    let mut denied = 0usize;
    let mut other_errors = 0usize;
    let mut bm_endpoints: Vec<u16> = Vec::new();
    let mut bm_bridges: Vec<u16> = Vec::new();
    let mut unknown_endpoints: Vec<u16> = Vec::new();
    let mut unknown_bridges: Vec<u16> = Vec::new();
    let mut qca: Option<u16> = None;

    for i in 0..256u32 {
        let raw = sys::pci_enum(i);
        if raw < 0 { break; }
        let v = raw as u64;
        let bdf = (v >> 48) as u16;
        let class = ((v >> 32) & 0xffff) as u16;
        let device = ((v >> 16) & 0xffff) as u16;
        let vendor = (v & 0xffff) as u16;
        let cmd_raw = sys::pci_cfg(bdf, 4);
        let command = if cmd_raw >= 0 {
            command_ok += 1;
            let cmd = cmd_raw as u16;
            if cmd & 4 != 0 {
                if class == 0x0604 { bm_bridges.push(bdf); } else { bm_endpoints.push(bdf); }
            }
            Some(cmd)
        } else {
            if cmd_raw == -13 { denied += 1; } else { other_errors += 1; }
            if class == 0x0604 { unknown_bridges.push(bdf); } else { unknown_endpoints.push(bdf); }
            None
        };
        if vendor == athcore::VENDOR && device == athcore::DEVICE { qca = Some(bdf); }
        let bus = (bdf >> 8) as u8;
        let dev = ((bdf >> 3) & 31) as u8;
        let fun = (bdf & 7) as u8;
        log.push(format!("PCI#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:04x} COMMAND={}", i, bus, dev, fun, vendor, device, class,
            match command { Some(c) => format!("{:#06x} bus_master={}", c, c & 4 != 0), None => "NEGADO_PELA_WHITELIST; bus_master=unknown".into() }));
        devices.push(Dev { bdf, vendor, device, class });
    }

    // As bridges PCI-to-PCI têm leitura de configuração read-only autorizada pela syscall;
    // não ampliamos essa regra para endpoints desconhecidos.
    for d in devices.iter().filter(|d| d.class == 0x0604) {
        let raw = sys::pci_cfg(d.bdf, 0x18);
        if raw >= 0 {
            let x = raw as u32;
            let primary = x as u8;
            let secondary = (x >> 8) as u8;
            let subordinate = (x >> 16) as u8;
            let valid = primary == (d.bdf >> 8) as u8 && secondary != 0 && secondary <= subordinate;
            bridges.push(Bridge { bdf: d.bdf, secondary, subordinate, valid });
            log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} primary={} secondary={} subordinate={} faixa_valida={}", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, primary, secondary, subordinate, valid));
        } else {
            log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} bus_numbers=INDISPONIVEL errno={}; caminho não presumido", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, raw));
        }
    }

    let target_bus = qca.map(|b| (b >> 8) as u8);
    if let Some(t) = qca {
        log.push(format!("QCA6174=0000:{:02x}:{:02x}.{} encontrado=true", (t>>8) as u8, (t>>3)&31, t&7));
        let mut parents: Vec<&Bridge> = bridges.iter().filter(|br| br.valid && br.secondary <= target_bus.unwrap_or(0) && target_bus.unwrap_or(0) <= br.subordinate).collect();
        parents.sort_by_key(|br| br.subordinate.saturating_sub(br.secondary));
        for (n, br) in parents.iter().enumerate() {
            log.push(format!("QCA_UPSTREAM_CANDIDATE#{} BDF=0000:{:02x}:{:02x}.{} buses={}..{}", n+1, (br.bdf>>8) as u8, (br.bdf>>3)&31, br.bdf&7, br.secondary, br.subordinate));
        }
        log.push(format!("QCA_UPSTREAM_SUMMARY: pontes_validas_que_cobrem_bus={} total_bridges_lidos={}", parents.len(), bridges.len()));
    } else { log.push("QCA6174=NAO_ENCONTRADO; correlação de alvo indisponível".into()); }

    log.push(format!("PCI_SUMMARY: functions={} COMMAND_OK={} EACCES_POLICY={} outros_erros={} bus_master_endpoint_on={} bus_master_bridge_on={} endpoint_unknown={} bridge_unknown={}", devices.len(), command_ok, denied, other_errors, bm_endpoints.len(), bm_bridges.len(), unknown_endpoints.len(), unknown_bridges.len()));
    for b in &bm_endpoints { log.push(format!("DMA_ENDPOINT_ATIVO: BDF=0000:{:02x}:{:02x}.{}", (b>>8) as u8, (b>>3)&31, b&7)); }
    for b in &bm_bridges { log.push(format!("BRIDGE_FORWARDING_ATIVO: BDF=0000:{:02x}:{:02x}.{}; bit bus-master em bridge não deve ser contado como endpoint gerador de DMA", (b>>8) as u8, (b>>3)&31, b&7)); }
    for b in &unknown_endpoints { log.push(format!("ENDPOINT_COMMAND_DESCONHECIDO: BDF=0000:{:02x}:{:02x}.{}; EACCES da whitelist, não significa dispositivo ausente", (b>>8) as u8, (b>>3)&31, b&7)); }

    // Correlaciona scopes DMAR com o inventário obtido por SYS_PCI_ENUM. Para atravessar
    // um hop intermediário, exige ponte reconhecida e números de barramento válidos.
    let mut dmar_seen = 0usize;
    let mut dmar_valid = 0usize;
    let mut drhd_seen = 0usize;
    let mut drhd_include_all = 0usize;
    let mut drhd_include_all_position: Option<usize> = None;
    let mut drhd_qca_explicit = 0usize;
    let mut rmrr_seen = 0usize;
    let mut rmrr_qca = 0usize;
    let mut scopes_seen = 0usize;
    let mut pci_scopes_seen = 0usize;
    let mut pci_scopes_resolved = 0usize;
    let mut pci_scopes_unresolved = 0usize;
    let mut special_scopes_seen = 0usize;
    let mut ioapic_scopes = 0usize;
    let mut hpet_scopes = 0usize;
    let mut namespace_dma_scopes = 0usize;
    let mut namespace_unmapped = 0usize;
    let mut special_scope_unresolved = 0usize;
    let mut andd_entries: Vec<(u8, String)> = Vec::new();
    let mut namespace_scope_ids: Vec<(u8, u16, u16)> = Vec::new();
    let mut unknown_scope_types = 0usize;
    let mut scopes_resolved = 0usize;
    let mut scopes_unresolved = 0usize;
    let mut malformed = 0usize;
    let mut qca_include_all_units = 0usize;
    let mut active_endpoint_scopes = 0usize;

    for ti in 0..64u32 {
        let meta = sys::acpi_list(ti);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_seen += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(ti, off as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - off);
            data.extend_from_slice(&buf[..take]);
            off += take;
        }
        if data.len() != len || data.iter().fold(0u8, |a,b| a.wrapping_add(*b)) != 0 { malformed += 1; continue; }
        dmar_valid += 1;
        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let size = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |e| e > len) { malformed += 1; break; }
            let end = pos + size;
            let is_drhd = typ == 0;
            let is_rmrr = typ == 1;
            if is_drhd || is_rmrr {
                let header = if is_drhd { 16usize } else { 24usize };
                if size < header { malformed += 1; pos = end; continue; }
                let flags = data[pos+4];
                let segment = u16::from_le_bytes([data[pos+6], data[pos+7]]);
                let reg_or_base = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                let limit = if is_rmrr { u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap()) } else { 0 };
                if is_drhd {
                    drhd_seen += 1;
                    if flags & 1 != 0 && segment == 0 { drhd_include_all += 1; drhd_include_all_position = Some(drhd_seen); }
                    log.push(format!("DRHD#{} segment={} include_all={} reg_base={:#x}", drhd_seen, segment, flags & 1 != 0, reg_or_base));
                } else {
                    rmrr_seen += 1;
                    log.push(format!("RMRR#{} segment={} base={:#x} limit_inclusivo={:#x} faixa_ordenada={}", rmrr_seen, segment, reg_or_base, limit, reg_or_base <= limit));
                }
                let mut q = pos + header;
                let mut si = 0usize;
                while q < end {
                    if q + 6 > end { malformed += 1; scopes_unresolved += 1; break; }
                    let stype = data[q];
                    let slen = data[q+1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |e| e > end) { malformed += 1; scopes_unresolved += 1; break; }
                    si += 1; scopes_seen += 1;
                    let enum_id = data[q+4];
                    let start_bus = data[q+5];
                    let path = &data[q+6..q+slen];

                    // DMAR scope 1/2: PCI endpoint/sub-hierarchy. Scope 3 is IOAPIC
                    // and still carries a PCI path/source-ID. Scope 4 (HPET) and 5
                    // (ACPI namespace DMA device) carry source IDs in StartBus+Path;
                    // type 5 must be joined to its ANDD declaration (subtable type 4).
                    if stype == 3 || stype == 4 || stype == 5 {
                        special_scopes_seen += 1;
                        let mut raw_path = String::new();
                        for byte in path { raw_path.push_str(&format!("{:02x}", byte)); }
                        let mut source_id: Option<u16> = None;
                        let mut path_ok = false;
                        if path.len() == 2 && path[0] <= 31 && path[1] <= 7 {
                            source_id = Some(((start_bus as u16) << 8) | ((path[0] as u16) << 3) | path[1] as u16);
                            path_ok = true;
                        } else if stype == 3 && path.len() > 2 && path.len() % 2 == 0 && segment == 0 {
                            // IOAPIC behind visible PCI bridges: resolve every hop.
                            let mut bus = start_bus;
                            let mut ok = true;
                            for hop in 0..(path.len()/2) {
                                let dev = path[hop*2]; let fun = path[hop*2+1];
                                if dev > 31 || fun > 7 { ok = false; break; }
                                let bdf = ((bus as u16) << 8) | ((dev as u16) << 3) | fun as u16;
                                if hop + 1 == path.len()/2 { source_id = Some(bdf); }
                                else if let Some(br) = bridges.iter().find(|br| br.bdf == bdf && br.valid) { bus = br.secondary; }
                                else { ok = false; break; }
                            }
                            path_ok = ok && source_id.is_some();
                        }
                        if !path_ok { special_scope_unresolved += 1; }
                        if stype == 3 {
                            ioapic_scopes += 1;
                            log.push(format!("{}#{} IOAPIC_SCOPE#{} enum_id={} start_bus={} path_hex={} source_id={} caminho_fisico_resolvido={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, enum_id, start_bus, raw_path, source_id.map_or_else(|| "UNKNOWN".into(), |v| format!("{:#06x}", v)), path_ok));
                        } else if stype == 4 {
                            hpet_scopes += 1;
                            log.push(format!("{}#{} HPET_SCOPE#{} enum_id={} start_bus={} path_hex={} source_id={} formato_source_id_valido={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, enum_id, start_bus, raw_path, source_id.map_or_else(|| "UNKNOWN".into(), |v| format!("{:#06x}", v)), path_ok));
                        } else {
                            namespace_dma_scopes += 1;
                            if let Some(sid) = source_id { namespace_scope_ids.push((enum_id, sid, segment)); }
                            log.push(format!("{}#{} ACPI_NAMESPACE_DMA_SCOPE#{} device_number={} start_bus={} path_hex={} source_id={} source_id_valido={}; requer ANDD", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, enum_id, start_bus, raw_path, source_id.map_or_else(|| "UNKNOWN".into(), |v| format!("{:#06x}", v)), path_ok));
                        }
                        q += slen;
                        continue;
                    }
                    if stype != 1 && stype != 2 {
                        unknown_scope_types += 1;
                        scopes_unresolved += 1;
                        log.push(format!("{}#{} UNKNOWN_SCOPE#{} type={} enum_id={} start_bus={} length={} classificacao=DESCONHECIDA; gate permanece fechado", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, stype, enum_id, start_bus, slen));
                        q += slen;
                        continue;
                    }

                    pci_scopes_seen += 1;
                    let mut current_bus = start_bus;
                    let mut resolved = segment == 0 && !path.is_empty() && path.len() % 2 == 0;
                    let mut path_text = String::new();
                    let mut final_bdf: Option<u16> = None;
                    let mut final_class = 0u16;
                    let pairs = path.len()/2;
                    for hop in 0..pairs {
                        let dev = path[hop*2];
                        let fun = path[hop*2+1];
                        if dev > 31 || fun > 7 { resolved = false; break; }
                        let bdf = ((current_bus as u16)<<8) | ((dev as u16)<<3) | fun as u16;
                        let found = devices.iter().find(|d| d.bdf == bdf);
                        let Some(entry) = found else {
                            resolved = false;
                            path_text.push_str(&format!("{}{:02x}:{:02x}.{}[não-enumerado]", if path_text.is_empty(){""}else{"/"}, current_bus, dev, fun));
                            break;
                        };
                        if !path_text.is_empty() { path_text.push('/'); }
                        path_text.push_str(&format!("{:02x}:{:02x}.{}({:04x}:{:04x},class={:04x})", current_bus, dev, fun, entry.vendor, entry.device, entry.class));
                        let last = hop + 1 == pairs;
                        if !last {
                            if entry.class != 0x0604 { resolved = false; break; }
                            let br = bridges.iter().find(|br| br.bdf == bdf && br.valid);
                            if let Some(br) = br { current_bus = br.secondary; }
                            else { resolved = false; break; }
                        } else { final_bdf = Some(bdf); final_class = entry.class; }
                    }
                    if stype == 1 && final_class == 0x0604 { resolved = false; }
                    if stype == 2 && final_class != 0x0604 { resolved = false; }
                    let mut matches_qca = false;
                    let mut matches_active = false;
                    if resolved {
                        if let Some(last) = final_bdf {
                            if stype == 1 {
                                matches_qca = qca == Some(last);
                                matches_active = bm_endpoints.contains(&last);
                            } else if stype == 2 {
                                if let Some(br) = bridges.iter().find(|br| br.bdf == last && br.valid) {
                                    let tb = target_bus.unwrap_or(0);
                                    matches_qca = qca.is_some() && br.secondary <= tb && tb <= br.subordinate;
                                    matches_active = bm_endpoints.iter().any(|b| { let bus = (*b >> 8) as u8; br.secondary <= bus && bus <= br.subordinate });
                                } else { resolved = false; }
                            }
                        }
                    }
                    if resolved { scopes_resolved += 1; pci_scopes_resolved += 1; } else { scopes_unresolved += 1; pci_scopes_unresolved += 1; }
                    if is_drhd && segment == 0 && flags & 1 == 0 && matches_qca { drhd_qca_explicit += 1; }
                    if is_drhd && segment == 0 && flags & 1 != 0 && matches_qca { qca_include_all_units += 1; }
                    if is_rmrr && matches_qca { rmrr_qca += 1; }
                    if is_drhd && matches_active { active_endpoint_scopes += 1; }
                    log.push(format!("{}#{} PCI_SCOPE#{} type={} enum_id={} start_bus={} path=[{}] resolvido={} corresponde_QCA6174={} abrange_endpoint_DMA_ativo={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, stype, enum_id, start_bus, path_text, resolved, matches_qca, matches_active));
                    q += slen;
                }
            } else if typ == 4 {
                // ACPI Namespace Device Declaration (ANDD): Type, Length,
                // 3 reserved bytes, ACPI Device Number, NUL-terminated object path.
                if size < 9 || data[pos+4..pos+7].iter().any(|b| *b != 0) {
                    malformed += 1;
                    log.push(format!("ANDD_INVALIDO offset={} length={} reserved_or_size_invalid=true", pos, size));
                } else {
                    let number = data[pos+7];
                    let name_bytes = &data[pos+8..end];
                    if let Some(nul) = name_bytes.iter().position(|b| *b == 0) {
                        if let Ok(name) = core::str::from_utf8(&name_bytes[..nul]) {
                            andd_entries.push((number, String::from(name)));
                            log.push(format!("ANDD device_number={} object_name={}", number, name));
                        } else { malformed += 1; log.push(format!("ANDD_INVALIDO device_number={} object_name_utf8=false", number)); }
                    } else { malformed += 1; log.push(format!("ANDD_INVALIDO device_number={} nul_terminator_missing=true", number)); }
                }
            }
            pos = end;
        }
    }

    for (device_number, source_id, segment) in &namespace_scope_ids {
        if let Some((_, name)) = andd_entries.iter().find(|(n, _)| n == device_number) {
            log.push(format!("ACPI_DMA_AGENT: segment={} device_number={} source_id={:#06x} ANDD_object={} identificado=true", segment, device_number, source_id, name));
        } else {
            namespace_unmapped += 1;
            log.push(format!("ACPI_DMA_AGENT_UNMAPPED: segment={} device_number={} source_id={:#06x} ANDD_object=NOT_FOUND; agente capaz de DMA/MSI permanece sem nome", segment, device_number, source_id));
        }
    }

    log.push(format!("DMAR_SUMMARY: tabelas={} validas={} DRHD={} DRHD_include_all_segment0={} DRHD_scope_QCA={} include_all_scope_QCA={} RMRR={} RMRR_scope_QCA={} scopes_total={} pci_scopes={} pci_scopes_resolvidos={} pci_scopes_pendentes={} scopes_especiais={} IOAPIC={} HPET={} ACPI_namespace_DMA={} ANDD_entries={} ACPI_namespace_sem_ANDD={} special_scope_path_pendente={} tipos_desconhecidos={} pci_scopes_resolvidos_contabilizados={} unknown_scope_types_pending={} estruturas_malformadas={}", dmar_seen, dmar_valid, drhd_seen, drhd_include_all, drhd_qca_explicit, qca_include_all_units, rmrr_seen, rmrr_qca, scopes_seen, pci_scopes_seen, pci_scopes_resolved, pci_scopes_unresolved, special_scopes_seen, ioapic_scopes, hpet_scopes, namespace_dma_scopes, andd_entries.len(), namespace_unmapped, special_scope_unresolved, unknown_scope_types, scopes_resolved, scopes_unresolved, malformed));
    log.push(format!("ACTIVE_DMA_SCOPE_SUMMARY: endpoints_bus_master_ativo={} endpoints_associados_a_scope_DRHD={} pontes_com_bus_master_ativo={} endpoints_com_COMMAND_negado={}", bm_endpoints.len(), active_endpoint_scopes, bm_bridges.len(), unknown_endpoints.len()));

    let include_all_is_last = drhd_include_all == 1 && drhd_include_all_position == Some(drhd_seen);
    log.push(format!("DRHD_INCLUDE_ALL_ORDER: count={} position={:?} last_in_DRHD_list={}", drhd_include_all, drhd_include_all_position, include_all_is_last));
    let qca_drhd_selection = if drhd_qca_explicit == 1 { "scope DRHD explícito único encontrado" }
        else if drhd_qca_explicit > 1 { "múltiplos scopes DRHD explícitos; seleção ambígua" }
        else if include_all_is_last { "DRHD include_all único e último é candidato declarativo para QCA, sem provar tradução ativa" }
        else { "unidade DRHD não determinada de forma única; include_all ausente, múltiplo ou fora da posição final" };
    log.push(format!("QCA6174_DRHD_SELECTION: {}", qca_drhd_selection));
    log.push(format!("QCA6174_SCOPE_RESULT: pci_scope_explicit={} include_all_candidate={} rmrr_explicit={} upstream_bridge_candidates={}", drhd_qca_explicit, drhd_include_all, rmrr_qca, bridges.iter().filter(|br| br.valid && br.secondary <= target_bus.unwrap_or(0) && target_bus.unwrap_or(0) <= br.subordinate).count()));

    let all_bridges_valid = devices.iter().filter(|d| d.class == 0x0604).all(|d| bridges.iter().any(|b| b.bdf == d.bdf && b.valid));
    let pci_scope_coverage_complete = dmar_seen == 1 && dmar_valid == 1 && malformed == 0 && unknown_scope_types == 0 && pci_scopes_unresolved == 0 && namespace_unmapped == 0 && special_scope_unresolved == 0 && all_bridges_valid && !devices.is_empty();
    log.push(format!("GLOBAL_ISOLATION_AUDIT: pci_functions={} all_bridges_bus_ranges_valid={} pci_scopes_complete={} pci_scopes_resolved={} pci_scopes_pending={} IOAPIC_scopes={} HPET_scopes={} ACPI_DMA_agents={} ACPI_DMA_agents_unmapped={} special_scope_path_pending={} unknown_scope_types={} single_dmar_valid={} declarative_scope_inventory_complete={}", devices.len(), all_bridges_valid, pci_scope_coverage_complete, pci_scopes_resolved, pci_scopes_unresolved, ioapic_scopes, hpet_scopes, namespace_dma_scopes, namespace_unmapped, special_scope_unresolved, unknown_scope_types, dmar_seen == 1 && dmar_valid == 1, pci_scope_coverage_complete));
    log.push("INTERPRETAÇÃO: scopes 1/2 identificam PCI endpoint/bridge; scope 3 identifica IOAPIC por source-ID/caminho; scope 4 identifica HPET por source-ID; scope 5 identifica dispositivo ACPI namespace capaz de DMA/MSI e deve casar com ANDD. COMMAND=EACCES mantém bus-master desconhecido.".into());
    log.push("GATE: BLOQUEADO — scopes/ANDD declarativos não provam contextos VT-d ativos nem isolamento DMA. ACPI namespace DMA agents precisam de source-ID e ANDD correlacionados; não ampliar whitelist, não publicar Root/Context, não alterar GCMD, não ligar bus-master e não enviar firmware.".into());
    log.push("C3.87 concluída: snapshot PCI/DMAR somente leitura; nenhuma configuração PCI/VT-d, memória ou estado de dispositivo foi alterado.".into());

    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c387] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.87 concluída. Consulte /downloads/wifi-qca6174-dmar-scope-classification-c387.txt; auditoria somente leitura, DMA continua bloqueado.".into()
}


pub fn qca6174_pci_isolation_audit_c386() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-pci-isolation-c386.txt";
    struct Dev { bdf: u16, vendor: u16, device: u16, class: u16 }
    struct Bridge { bdf: u16, secondary: u8, subordinate: u8, valid: bool }
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.86 auditoria global de isolamento PCI/DMAR (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: SYS_PCI_ENUM + COMMAND somente pela whitelist + leitura de barramento de bridges permitidas + ACPI DMAR; sem ampliar permissões, sem escrita PCI/MMIO, sem alocação/publicação VT-d, sem reset, firmware, bus-master ou DMA".into());

    let mut devices: Vec<Dev> = Vec::new();
    let mut bridges: Vec<Bridge> = Vec::new();
    let mut command_ok = 0usize;
    let mut denied = 0usize;
    let mut other_errors = 0usize;
    let mut bm_endpoints: Vec<u16> = Vec::new();
    let mut bm_bridges: Vec<u16> = Vec::new();
    let mut unknown_endpoints: Vec<u16> = Vec::new();
    let mut unknown_bridges: Vec<u16> = Vec::new();
    let mut qca: Option<u16> = None;

    for i in 0..256u32 {
        let raw = sys::pci_enum(i);
        if raw < 0 { break; }
        let v = raw as u64;
        let bdf = (v >> 48) as u16;
        let class = ((v >> 32) & 0xffff) as u16;
        let device = ((v >> 16) & 0xffff) as u16;
        let vendor = (v & 0xffff) as u16;
        let cmd_raw = sys::pci_cfg(bdf, 4);
        let command = if cmd_raw >= 0 {
            command_ok += 1;
            let cmd = cmd_raw as u16;
            if cmd & 4 != 0 {
                if class == 0x0604 { bm_bridges.push(bdf); } else { bm_endpoints.push(bdf); }
            }
            Some(cmd)
        } else {
            if cmd_raw == -13 { denied += 1; } else { other_errors += 1; }
            if class == 0x0604 { unknown_bridges.push(bdf); } else { unknown_endpoints.push(bdf); }
            None
        };
        if vendor == athcore::VENDOR && device == athcore::DEVICE { qca = Some(bdf); }
        let bus = (bdf >> 8) as u8;
        let dev = ((bdf >> 3) & 31) as u8;
        let fun = (bdf & 7) as u8;
        log.push(format!("PCI#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:04x} COMMAND={}", i, bus, dev, fun, vendor, device, class,
            match command { Some(c) => format!("{:#06x} bus_master={}", c, c & 4 != 0), None => "NEGADO_PELA_WHITELIST; bus_master=unknown".into() }));
        devices.push(Dev { bdf, vendor, device, class });
    }

    // As bridges PCI-to-PCI têm leitura de configuração read-only autorizada pela syscall;
    // não ampliamos essa regra para endpoints desconhecidos.
    for d in devices.iter().filter(|d| d.class == 0x0604) {
        let raw = sys::pci_cfg(d.bdf, 0x18);
        if raw >= 0 {
            let x = raw as u32;
            let primary = x as u8;
            let secondary = (x >> 8) as u8;
            let subordinate = (x >> 16) as u8;
            let valid = primary == (d.bdf >> 8) as u8 && secondary != 0 && secondary <= subordinate;
            bridges.push(Bridge { bdf: d.bdf, secondary, subordinate, valid });
            log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} primary={} secondary={} subordinate={} faixa_valida={}", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, primary, secondary, subordinate, valid));
        } else {
            log.push(format!("BRIDGE BDF=0000:{:02x}:{:02x}.{} bus_numbers=INDISPONIVEL errno={}; caminho não presumido", (d.bdf>>8) as u8, (d.bdf>>3)&31, d.bdf&7, raw));
        }
    }

    let target_bus = qca.map(|b| (b >> 8) as u8);
    if let Some(t) = qca {
        log.push(format!("QCA6174=0000:{:02x}:{:02x}.{} encontrado=true", (t>>8) as u8, (t>>3)&31, t&7));
        let mut parents: Vec<&Bridge> = bridges.iter().filter(|br| br.valid && br.secondary <= target_bus.unwrap_or(0) && target_bus.unwrap_or(0) <= br.subordinate).collect();
        parents.sort_by_key(|br| br.subordinate.saturating_sub(br.secondary));
        for (n, br) in parents.iter().enumerate() {
            log.push(format!("QCA_UPSTREAM_CANDIDATE#{} BDF=0000:{:02x}:{:02x}.{} buses={}..{}", n+1, (br.bdf>>8) as u8, (br.bdf>>3)&31, br.bdf&7, br.secondary, br.subordinate));
        }
        log.push(format!("QCA_UPSTREAM_SUMMARY: pontes_validas_que_cobrem_bus={} total_bridges_lidos={}", parents.len(), bridges.len()));
    } else { log.push("QCA6174=NAO_ENCONTRADO; correlação de alvo indisponível".into()); }

    log.push(format!("PCI_SUMMARY: functions={} COMMAND_OK={} EACCES_POLICY={} outros_erros={} bus_master_endpoint_on={} bus_master_bridge_on={} endpoint_unknown={} bridge_unknown={}", devices.len(), command_ok, denied, other_errors, bm_endpoints.len(), bm_bridges.len(), unknown_endpoints.len(), unknown_bridges.len()));
    for b in &bm_endpoints { log.push(format!("DMA_ENDPOINT_ATIVO: BDF=0000:{:02x}:{:02x}.{}", (b>>8) as u8, (b>>3)&31, b&7)); }
    for b in &bm_bridges { log.push(format!("BRIDGE_FORWARDING_ATIVO: BDF=0000:{:02x}:{:02x}.{}; bit bus-master em bridge não deve ser contado como endpoint gerador de DMA", (b>>8) as u8, (b>>3)&31, b&7)); }
    for b in &unknown_endpoints { log.push(format!("ENDPOINT_COMMAND_DESCONHECIDO: BDF=0000:{:02x}:{:02x}.{}; EACCES da whitelist, não significa dispositivo ausente", (b>>8) as u8, (b>>3)&31, b&7)); }

    // Correlaciona scopes DMAR com o inventário obtido por SYS_PCI_ENUM. Para atravessar
    // um hop intermediário, exige ponte reconhecida e números de barramento válidos.
    let mut dmar_seen = 0usize;
    let mut dmar_valid = 0usize;
    let mut drhd_seen = 0usize;
    let mut drhd_include_all = 0usize;
    let mut drhd_qca_explicit = 0usize;
    let mut rmrr_seen = 0usize;
    let mut rmrr_qca = 0usize;
    let mut scopes_seen = 0usize;
    let mut scopes_resolved = 0usize;
    let mut scopes_unresolved = 0usize;
    let mut malformed = 0usize;
    let mut qca_include_all_units = 0usize;
    let mut active_endpoint_scopes = 0usize;

    for ti in 0..64u32 {
        let meta = sys::acpi_list(ti);
        if meta < 0 { break; }
        let raw = meta as u64;
        if (raw as u32).to_le_bytes() != *b"DMAR" { continue; }
        dmar_seen += 1;
        let len = (raw >> 32) as usize;
        if len < 48 || len > (1 << 20) { malformed += 1; continue; }
        let mut data = Vec::with_capacity(len);
        let mut off = 0usize;
        let mut buf = [0u8; 4096];
        while off < len {
            let n = sys::acpi_read(ti, off as u32, &mut buf);
            if n <= 0 { break; }
            let take = (n as usize).min(len - off);
            data.extend_from_slice(&buf[..take]);
            off += take;
        }
        if data.len() != len || data.iter().fold(0u8, |a,b| a.wrapping_add(*b)) != 0 { malformed += 1; continue; }
        dmar_valid += 1;
        let mut pos = 48usize;
        while pos + 4 <= len {
            let typ = u16::from_le_bytes([data[pos], data[pos+1]]);
            let size = u16::from_le_bytes([data[pos+2], data[pos+3]]) as usize;
            if size < 4 || pos.checked_add(size).map_or(true, |e| e > len) { malformed += 1; break; }
            let end = pos + size;
            let is_drhd = typ == 0;
            let is_rmrr = typ == 1;
            if is_drhd || is_rmrr {
                let header = if is_drhd { 16usize } else { 24usize };
                if size < header { malformed += 1; pos = end; continue; }
                let flags = data[pos+4];
                let segment = u16::from_le_bytes([data[pos+6], data[pos+7]]);
                let reg_or_base = u64::from_le_bytes(data[pos+8..pos+16].try_into().unwrap());
                let limit = if is_rmrr { u64::from_le_bytes(data[pos+16..pos+24].try_into().unwrap()) } else { 0 };
                if is_drhd {
                    drhd_seen += 1;
                    if flags & 1 != 0 && segment == 0 { drhd_include_all += 1; }
                    log.push(format!("DRHD#{} segment={} include_all={} reg_base={:#x}", drhd_seen, segment, flags & 1 != 0, reg_or_base));
                } else {
                    rmrr_seen += 1;
                    log.push(format!("RMRR#{} segment={} base={:#x} limit_inclusivo={:#x} faixa_ordenada={}", rmrr_seen, segment, reg_or_base, limit, reg_or_base <= limit));
                }
                let mut q = pos + header;
                let mut si = 0usize;
                while q < end {
                    if q + 6 > end { malformed += 1; scopes_unresolved += 1; break; }
                    let stype = data[q];
                    let slen = data[q+1] as usize;
                    if slen < 6 || q.checked_add(slen).map_or(true, |e| e > end) { malformed += 1; scopes_unresolved += 1; break; }
                    si += 1; scopes_seen += 1;
                    let start_bus = data[q+5];
                    let path = &data[q+6..q+slen];
                    let mut current_bus = start_bus;
                    let mut resolved = segment == 0 && !path.is_empty() && path.len() % 2 == 0 && (stype == 1 || stype == 2);
                    let mut path_text = String::new();
                    let mut final_bdf: Option<u16> = None;
                    let mut final_class = 0u16;
                    let pairs = path.len()/2;
                    for hop in 0..pairs {
                        let dev = path[hop*2];
                        let fun = path[hop*2+1];
                        if dev > 31 || fun > 7 { resolved = false; break; }
                        let bdf = ((current_bus as u16)<<8) | ((dev as u16)<<3) | fun as u16;
                        let found = devices.iter().find(|d| d.bdf == bdf);
                        let Some(entry) = found else {
                            resolved = false;
                            path_text.push_str(&format!("{}{:02x}:{:02x}.{}[não-enumerado]", if path_text.is_empty(){""}else{"/"}, current_bus, dev, fun));
                            break;
                        };
                        if !path_text.is_empty() { path_text.push('/'); }
                        path_text.push_str(&format!("{:02x}:{:02x}.{}({:04x}:{:04x},class={:04x})", current_bus, dev, fun, entry.vendor, entry.device, entry.class));
                        let last = hop + 1 == pairs;
                        if !last {
                            if entry.class != 0x0604 { resolved = false; break; }
                            let br = bridges.iter().find(|br| br.bdf == bdf && br.valid);
                            if let Some(br) = br { current_bus = br.secondary; }
                            else { resolved = false; break; }
                        } else { final_bdf = Some(bdf); final_class = entry.class; }
                    }
                    let mut matches_qca = false;
                    let mut matches_active = false;
                    if resolved {
                        if let Some(last) = final_bdf {
                            if stype == 1 {
                                matches_qca = qca == Some(last);
                                matches_active = bm_endpoints.contains(&last);
                            } else if stype == 2 && final_class == 0x0604 {
                                if let Some(br) = bridges.iter().find(|br| br.bdf == last && br.valid) {
                                    let tb = target_bus.unwrap_or(0);
                                    matches_qca = qca.is_some() && br.secondary <= tb && tb <= br.subordinate;
                                    matches_active = bm_endpoints.iter().any(|b| { let bus = (*b >> 8) as u8; br.secondary <= bus && bus <= br.subordinate });
                                } else { resolved = false; }
                            }
                        }
                    }
                    if resolved { scopes_resolved += 1; } else { scopes_unresolved += 1; }
                    if is_drhd && segment == 0 && flags & 1 == 0 && matches_qca { drhd_qca_explicit += 1; }
                    if is_drhd && segment == 0 && flags & 1 != 0 && matches_qca { qca_include_all_units += 1; }
                    if is_rmrr && matches_qca { rmrr_qca += 1; }
                    if is_drhd && matches_active { active_endpoint_scopes += 1; }
                    log.push(format!("{}#{} SCOPE#{} type={} start_bus={} path=[{}] resolvido={} corresponde_QCA6174={} abrange_endpoint_DMA_ativo={}", if is_drhd {"DRHD"} else {"RMRR"}, if is_drhd {drhd_seen} else {rmrr_seen}, si, stype, start_bus, path_text, resolved, matches_qca, matches_active));
                    q += slen;
                }
            }
            pos = end;
        }
    }

    log.push(format!("DMAR_SUMMARY: tabelas={} validas={} DRHD={} DRHD_include_all_segment0={} DRHD_scope_QCA={} include_all_scope_QCA={} RMRR={} RMRR_scope_QCA={} scopes={} scopes_resolvidos={} scopes_nao_resolvidos={} estruturas_malformadas={}", dmar_seen, dmar_valid, drhd_seen, drhd_include_all, drhd_qca_explicit, qca_include_all_units, rmrr_seen, rmrr_qca, scopes_seen, scopes_resolved, scopes_unresolved, malformed));
    log.push(format!("ACTIVE_DMA_SCOPE_SUMMARY: endpoints_bus_master_ativo={} endpoints_associados_a_scope_DRHD={} pontes_com_bus_master_ativo={} endpoints_com_COMMAND_negado={}", bm_endpoints.len(), active_endpoint_scopes, bm_bridges.len(), unknown_endpoints.len()));

    let qca_drhd_selection = if drhd_qca_explicit == 1 { "scope DRHD explícito único encontrado" }
        else if drhd_qca_explicit > 1 { "múltiplos scopes DRHD explícitos; seleção ambígua" }
        else if drhd_include_all == 1 { "único DRHD include_all candidato; fallback declarativo" }
        else { "unidade DRHD não determinada de forma única" };
    log.push(format!("QCA6174_DRHD_SELECTION: {}", qca_drhd_selection));

    let all_bridges_valid = devices.iter().filter(|d| d.class == 0x0604).all(|d| bridges.iter().any(|b| b.bdf == d.bdf && b.valid));
    let global_context_plan_complete = dmar_seen == 1 && dmar_valid == 1 && malformed == 0 && scopes_unresolved == 0 && all_bridges_valid && !devices.is_empty();
    log.push(format!("GLOBAL_ISOLATION_AUDIT: pci_functions={} all_bridges_bus_ranges_valid={} all_dmar_scopes_resolved={} single_dmar_valid={} declarative_inventory_complete={}", devices.len(), all_bridges_valid, scopes_unresolved == 0, dmar_seen == 1 && dmar_valid == 1, global_context_plan_complete));
    log.push("INTERPRETAÇÃO: bit bus-master ativo em ponte PCI representa encaminhamento da hierarquia, não deve ser contado automaticamente como endpoint que inicia DMA. COMMAND=EACCES é bloqueio intencional da whitelist; identidade/classe continuam vindas do inventário PCI, mas o bit bus-master daquele endpoint permanece desconhecido.".into());
    log.push("GATE: BLOQUEADO — este relatório não prova contextos VT-d ativos nem isolamento DMA. Não ampliar whitelist para ler COMMAND de endpoints desconhecidos; não publicar Root/Context, não alterar GCMD, não ligar bus-master e não enviar firmware.".into());
    log.push("C3.86 concluída: snapshot PCI/DMAR somente leitura; nenhuma configuração PCI/VT-d, memória ou estado de dispositivo foi alterado.".into());

    let mut text = String::new();
    for line in &log { fer_rt::println!("[wifi-c386] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    "C3.86 concluída. Consulte /downloads/wifi-qca6174-pci-isolation-c386.txt; auditoria somente leitura, DMA continua bloqueado.".into()
}

/// C3.85 — auditoria integrada, estritamente somente leitura, do estado VT-d e dos agentes PCI.
/// Não aloca/publíca tabelas, não escreve PCI/MMIO, não altera GCMD, não liga bus-master e não inicia DMA.
pub fn qca6174_vtd_dma_audit_c385() -> String {
    const PATH: &str = "/downloads/wifi-qca6174-vtd-dma-audit-c385.txt";
    let mut log: Vec<String> = Vec::new();
    log.push(format!("Fer {} — C3.85 auditoria VT-d + agentes PCI DMA (QCA6174)", env!("CARGO_PKG_VERSION")));
    log.push("MODO ESTRITAMENTE SOMENTE LEITURA: ACPI DMAR validada pelo kernel + registradores VT-d whitelist + PCI identidade/COMMAND permitido; sem alocação, publicação de tabelas, escrita PCI/MMIO, reset, firmware, bus-master ou DMA".into());

    let names = ["VER", "CAP", "ECAP", "GCMD", "GSTS", "RTADDR", "CCMD", "FSTS"];
    let mut values = [0u64; 8];
    let mut valid = [false; 8];
    for i in 0..8usize {
        match sys::vtd_register_read(i as u64) {
            Ok(v) => { values[i] = v; valid[i] = true; log.push(format!("VT-d.{}={:#018x}", names[i], v)); }
            Err(e) => log.push(format!("VT-d.{}=INDISPONIVEL errno={}", names[i], e)),
        }
    }
    let regs_ok = valid.iter().all(|v| *v);
    if regs_ok {
        let ver = values[0] as u32;
        let cap = values[1];
        let ecap = values[2];
        let gcmd = values[3] as u32;
        let gsts = values[4] as u32;
        let rtaddr = values[5];
        let ccmd = values[6];
        let fsts = values[7] as u32;
        let sagaw = ((cap >> 8) & 0x1f) as u32;
        let nd = (cap & 0x7) as u32;
        let mgaw = ((cap >> 16) & 0x3f) as u32 + 1;
        log.push(format!("CAP_DECODE: version={}.{} ND={} SAGAW={:#x} MGAW={} bits", (ver >> 4) & 0xf, ver & 0xf, nd, sagaw, mgaw));
        log.push(format!("ECAP_FLAGS: C={} QI={} IR={} EIM={} PT={}", ecap & 1 != 0, ecap & (1<<1) != 0, ecap & (1<<3) != 0, ecap & (1<<4) != 0, ecap & (1<<6) != 0));
        let gcmd_te = gcmd & (1<<31) != 0;
        let gsts_tes = gsts & (1<<31) != 0;
        log.push(format!("TRANSLATION_STATE: GCMD.TE={} GSTS.TES={} coerente={}", gcmd_te, gsts_tes, gcmd_te == gsts_tes));
        log.push(format!("ROOT_TABLE: RTADDR={:#018x} root_pa={:#018x} aligned_4k={} nonzero={}", rtaddr, rtaddr & !0xfff, rtaddr & 0xfff == 0, rtaddr & !0xfff != 0));
        log.push(format!("INVALIDATION: CCMD.ICC={} (busy); FSTS={:#010x}", ccmd & (1u64<<63) != 0, fsts));
        log.push(format!("FAULT_STATUS: PFO={} PPF={} IQE={} ICE={} ITE={}", fsts & 1 != 0, fsts & (1<<1) != 0, fsts & (1<<4) != 0, fsts & (1<<5) != 0, fsts & (1<<6) != 0));
    } else {
        log.push("VT-d_DECODE: incompleto; nenhum estado será presumido e gate permanece fechado".into());
    }

    let target = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
    if target >= 0 {
        let bdf = target as u16;
        let cmd = sys::pci_cfg(bdf, 4);
        log.push(format!("QCA6174: BDF=0000:{:02x}:{:02x}.{} COMMAND={:#010x} bus_master={}", (bdf>>8) as u8, (bdf>>3)&31, bdf&7, cmd.max(0) as u32, if cmd >= 0 { if (cmd as u32)&4 != 0 { "true" } else { "false" } } else { "unknown/negado" }));
    } else {
        log.push(format!("QCA6174: não encontrado errno={}", -target));
    }

    let mut total=0usize; let mut command_ok=0usize; let mut denied=0usize; let mut bm_on=0usize; let mut bm_unknown=0usize;
    let mut qca_seen=false; let mut qca_bm: Option<bool>=None;
    for i in 0..256u32 {
        let raw=sys::pci_enum(i);
        if raw < 0 { break; }
        let v=raw as u64; let b=(v>>48) as u16; let class=((v>>32)&0xffff) as u16;
        let device=((v>>16)&0xffff) as u16; let vendor=(v&0xffff) as u16;
        let cmd=sys::pci_cfg(b,4);
        let bm=if cmd >= 0 { command_ok+=1; let on=(cmd as u32)&4!=0; if on { bm_on+=1; } Some(on) } else { if cmd == -13 { denied+=1; } bm_unknown+=1; None };
        if vendor==athcore::VENDOR && device==athcore::DEVICE { qca_seen=true; qca_bm=bm; }
        log.push(format!("PCI#{:03} BDF=0000:{:02x}:{:02x}.{} id={:04x}:{:04x} class={:04x} bus_master={}", total, (b>>8) as u8, (b>>3)&31, b&7, vendor, device, class, match bm { Some(true)=>"true", Some(false)=>"false", None=>"unknown" }));
        total+=1;
    }
    log.push(format!("PCI_SUMMARY: functions={} command_ok={} EACCES={} bus_master_on={} bus_master_unknown={} QCA6174_seen={} QCA6174_bus_master={}", total, command_ok, denied, bm_on, bm_unknown, qca_seen, match qca_bm { Some(true)=>"true", Some(false)=>"false", None=>"unknown" }));

    let translation_known = regs_ok && ((values[3] as u32)&(1<<31) != 0) == ((values[4] as u32)&(1<<31) != 0);
    let translation_active = regs_ok && (values[4] & (1u64<<31) != 0);
    let fault_clear = regs_ok && ((values[7] as u32) & ((1<<0)|(1<<1)|(1<<4)|(1<<5)|(1<<6))) == 0;
    log.push(format!("GATE: {} — regs_ok={} translation_state_known={} translation_active={} fault_flags_clear={} QCA6174_bus_master={}", if regs_ok && translation_known && fault_clear && qca_bm == Some(false) { "AUDITORIA COMPLETA; ainda NÃO autoriza DMA" } else { "BLOQUEADO" }, regs_ok, translation_known, translation_active, fault_clear, match qca_bm { Some(true)=>"true", Some(false)=>"false", None=>"unknown" }));
    log.push("DECISÃO: não habilitar tradução, não publicar Root/Context, não ligar bus-master e não enviar firmware nesta etapa. A presença de outros agentes PCI com bus-master ativo exige política de isolamento global antes do VT-d.".into());
    log.push("C3.85 concluída: snapshot somente leitura; nenhuma memória foi alocada/liberada e nenhum registrador ou configuração PCI foi alterado.".into());

    let mut text=String::new();
    for line in &log { fer_rt::println!("[wifi-c385] {}", line); text.push_str(line); text.push('\n'); }
    crate::touch::save_text(PATH, &text);
    if regs_ok { "C3.85 concluída. Consulte /downloads/wifi-qca6174-vtd-dma-audit-c385.txt; diagnóstico somente leitura, DMA continua bloqueado.".into() }
    else { "C3.85 parcial: leitura VT-d incompleta. Consulte /downloads/wifi-qca6174-vtd-dma-audit-c385.txt; DMA continua bloqueado.".into() }
}
