//! PCI e MMIO para drivers em Ring 3 (regras PURAS, testadas no host; o kernel só executa).
//!
//! Um processo com `CAP_PCI` pode: **achar** um dispositivo (`pci_find`), **ler** o espaço de configuração dele
//! (`pci_cfg`, só leitura) e **mapear uma BAR** de memória (`mmio_map`) no próprio espaço de endereços.
//! Nada disso é aberto a qualquer dispositivo: só os da lista `ALLOWED` (a GPU e o Wi-Fi do Surface Go e o VGA
//! padrão do QEMU, que o autoteste usa), e só as BARs listadas, com tamanho real (medido) igual ou menor ao teto.
//! O kernel **não** liga bus-master (DMA) para ninguém: drivers que precisem de DMA exigem IOMMU/janela segura (futuro).
use crate::mem::paging::{map_mmio_4k, unmap_4k, PhysMem, Perm, PAGE_SIZE};
use crate::mem::uaccess::USER_BASE;

pub const EACCES: i64 = -13;
pub const EINVAL: i64 = -22;
pub const ENODEV: i64 = -19;
pub const ENOMEM: i64 = -12;

/// Janela virtual das BARs mapeadas (dentro de PML4[1], depois do framebuffer e antes da pilha).
pub const MMIO_BASE: u64 = USER_BASE + 0x2800_0000;
/// 8 mapeamentos por processo, de até 16 MiB cada (a GUI sonda GPU, 2 controladores I2C, áudio e Wi-Fi: com 4 o Wi-Fi caía em ENOMEM).
pub const MMIO_SLOTS: usize = 8;
pub const MMIO_SLOT_SIZE: u64 = 16 * 1024 * 1024;
const _: () = assert!(MMIO_BASE + MMIO_SLOTS as u64 * MMIO_SLOT_SIZE <= USER_BASE + 0x3000_0000, "nao pode invadir a pilha");
const _: () = assert!(MMIO_BASE >= USER_BASE + 0x2000_0000 + 0x0200_0000, "depois do framebuffer (ate 32 MiB)");

pub const MAX_BUS: u16 = 256; // PCI mecanismo 1: numeros de barramento 0..255

/// Acesso ao espaço de configuração PCI. `bdf` = `bus << 8 | dev << 3 | fn`.
pub trait PciCfg {
    fn cfg_read(&mut self, bdf: u16, off: u16) -> u32;
    fn cfg_write(&mut self, bdf: u16, off: u16, value: u32);
}

pub struct Allowed {
    pub vendor: u16,
    pub device: u16,
    /// (índice da BAR, tamanho máximo em bytes)
    pub bars: &'static [(u8, u64)],
    /// Pode receber bus-master (DMA) por `pci_busmaster`. SEM IOMMU, DMA = alcance a toda a RAM: so para dispositivos de rede/armazenamento de confianca.
    pub dma: bool,
    /// Aceita `pci_wake` (tirar de D3 e ligar a decodificacao de memoria). Controladores I2C do chipset (toque) e o HD Audio 9D71.
    pub wake: bool,
    /// C19: BAR menor que uma pagina pode ser mapeada (a pagina inteira que a contem). So para o SDHCI do QEMU (256 bytes):
    /// a pagina pode ter registradores de outro dispositivo, entao nunca para hardware de verdade.
    pub subpage: bool,
}

pub const ALLOWED: [Allowed; 19] = [
    // VGA padrão do QEMU (bochs): só a BAR2 (registradores, 4 KiB); a BAR0 é o framebuffer do kernel e NÃO é oferecida.
    Allowed { vendor: 0x1234, device: 0x1111, bars: &[(2, 4096)], dma: false, wake: false, subpage: false },
    // Intel HD Graphics 615 (Surface Go): GTTMMADR (BAR0, 16 MiB). A abertura gráfica (BAR2) fica de fora por enquanto.
    Allowed { vendor: 0x8086, device: 0x591E, bars: &[(0, 16 * 1024 * 1024)], dma: false, wake: false, subpage: false },
    // Marvell 88W8897 (Wi-Fi do Surface Go): BAR0 e BAR2 (tetos generosos; o tamanho real é medido). `dma: true` (etapa 2 do Wi-Fi) so
    // PERMITE pci_busmaster/dma_alloc a quem tiver CAP_DMA (a GUI tem); o experimento 5a e opt-in por arquivo.
    Allowed { vendor: 0x11AB, device: 0x2B38, bars: &[(0, 2 * 1024 * 1024), (2, 2 * 1024 * 1024)], dma: true, wake: false, subpage: false },
    // Qualcomm Atheros QCA6174 (o Wi-Fi do Surface Go 1, confirmado no aparelho): BAR0 (2 MiB). `dma: true` desde o driver (etapa 3c):
    // os copy engines do chip leem/escrevem aneis e buffers na RAM (como o xHCI/HD Audio, so quem tem CAP_DMA; sem IOMMU).
    Allowed { vendor: 0x168C, device: 0x003E, bars: &[(0, 2 * 1024 * 1024)], dma: true, wake: false, subpage: false },
    // Intel 82540EM (e1000): a placa de rede padrao do QEMU. BAR0 = registradores (128 KiB). DMA liberado (junto com o Wi-Fi).
    Allowed { vendor: 0x8086, device: 0x100E, bars: &[(0, 128 * 1024)], dma: true, wake: false, subpage: false },
    // Audio Intel HD Audio. BAR0 = 16 KiB. 9D70 (Surface Go: DSP "Smart Sound", classe 0401): so leitura, sem DMA.
    // 9D71 (Surface Go: HD Audio puro) e os do QEMU (ICH6 2668, ICH9 293E): DMA liberado para o driver de som (CORB/RIRB e o fluxo de saida;
    // SEM IOMMU o DMA alcanca a RAM toda, como no Wi-Fi/e1000: so quem tem CAP_DMA, a GUI). `wake` no 9D71: sai de D3 se o firmware o deixou la.
    Allowed { vendor: 0x8086, device: 0x9D70, bars: &[(0, 16 * 1024)], dma: false, wake: false, subpage: false },
    Allowed { vendor: 0x8086, device: 0x9D71, bars: &[(0, 16 * 1024)], dma: true, wake: true, subpage: false },
    Allowed { vendor: 0x8086, device: 0x2668, bars: &[(0, 16 * 1024)], dma: true, wake: false, subpage: false },
    Allowed { vendor: 0x8086, device: 0x293E, bars: &[(0, 16 * 1024)], dma: true, wake: false, subpage: false },
    // Controladores I2C (DesignWare/LPSS) do chipset Sunrise Point-LP, I2C0..I2C5 (Surface Go 1: a tela de toque ELAN fica num deles).
    // BAR0 = 4 KiB: registradores do DesignWare em 0x000 e os registradores "privados" da Intel (reset/clock) em 0x200. Sem DMA.
    Allowed { vendor: 0x8086, device: 0x9D60, bars: &[(0, 4096)], dma: false, wake: true, subpage: false },
    Allowed { vendor: 0x8086, device: 0x9D61, bars: &[(0, 4096)], dma: false, wake: true, subpage: false },
    Allowed { vendor: 0x8086, device: 0x9D62, bars: &[(0, 4096)], dma: false, wake: true, subpage: false },
    Allowed { vendor: 0x8086, device: 0x9D63, bars: &[(0, 4096)], dma: false, wake: true, subpage: false },
    Allowed { vendor: 0x8086, device: 0x9D64, bars: &[(0, 4096)], dma: false, wake: true, subpage: false },
    Allowed { vendor: 0x8086, device: 0x9D65, bars: &[(0, 4096)], dma: false, wake: true, subpage: false },
    // Controlador USB xHCI. 8086:9D2F = Intel Sunrise Point-LP USB 3.0 (Surface Go: porta USB-C e hubs/pendrives; BAR0 = 64 KiB). `wake`: sai de D3 se o
    // firmware o deixou la. DMA liberado (so quem tem CAP_DMA, a GUI; SEM IOMMU o xHC alcanca a RAM toda, como no Wi-Fi/HD Audio).
    // 1B36:000D = qemu-xhci (BAR0 = 16 KiB), para testar no QEMU (`-device qemu-xhci`).
    Allowed { vendor: 0x8086, device: 0x9D2F, bars: &[(0, 64 * 1024)], dma: true, wake: true, subpage: false },
    // C3.182: Intel Integrated Sensor Hub do Sunrise Point-LP (8086:9D35): o acelerometro do Surface Go 1 (rotacao automatica).
    // BAR0 = registradores do IPC (campainhas e mensagens em 0x000..0x3FF; o teto e folgado, o tamanho real e medido). Sem DMA:
    // o driver fala so pelos registradores (o Linux tambem nao liga o DMA do ISHTP por padrao). `wake`: sai de D3.
    Allowed { vendor: 0x8086, device: 0x9D35, bars: &[(0, 64 * 1024)], dma: false, wake: true, subpage: false },
    Allowed { vendor: 0x1B36, device: 0x000D, bars: &[(0, 16 * 1024)], dma: true, wake: false, subpage: false },
    // C19: SDHCI do QEMU (`-device sdhci-pci`, BAR0 de 256 bytes): para testar o driver de SD/eMMC. `subpage` so aqui.
    Allowed { vendor: 0x1B36, device: 0x0007, bars: &[(0, 4096)], dma: true, wake: false, subpage: true },
];

/// C19: dispositivos liberados pela CLASSE (qualquer fabricante), para os discos: o SSD NVMe e o eMMC do Surface Go mudam
/// de fabricante conforme o lote (Toshiba, SK hynix, Samsung...). `class` = classe << 16 | subclasse << 8 | prog-if,
/// comparada com `mask`. DMA liberado (o NVMe le e grava a RAM por PRP; sem IOMMU, como o xHCI): so quem tem CAP_DMA, o
/// driver de disco.
pub struct ClassRule { pub class: u32, pub mask: u32, pub rule: Allowed }
pub const ALLOWED_CLASSES: [ClassRule; 2] = [
    // NVMe (01:08:02): BAR0 = registradores e campainhas (16 KiB no Toshiba BG3; teto de 1 MiB)
    ClassRule { class: 0x01_08_02, mask: 0xFF_FF_FF, rule: Allowed { vendor: 0, device: 0, bars: &[(0, 1024 * 1024)], dma: true, wake: true, subpage: false } },
    // SD Host (08:05:xx): o eMMC da Intel (8086:9D2B no Sunrise Point-LP), BAR0 = 4 KiB
    ClassRule { class: 0x08_05_00, mask: 0xFF_FF_00, rule: Allowed { vendor: 0, device: 0, bars: &[(0, 4096)], dma: true, wake: true, subpage: false } },
];

/// C19: a regra de um dispositivo: pela lista (fabricante e modelo) ou pela classe. `None` = nada liberado.
pub fn allowed_at<C: PciCfg + ?Sized>(c: &mut C, bdf: u16) -> Option<&'static Allowed> {
    let (v, d) = id_of(c, bdf)?;
    if let Some(a) = allowed(v, d) { return Some(a); }
    let class = c.cfg_read(bdf, 0x08) >> 8;
    ALLOWED_CLASSES.iter().find(|r| class & r.mask == r.class).map(|r| &r.rule)
}

pub fn allowed(vendor: u16, device: u16) -> Option<&'static Allowed> {
    ALLOWED.iter().find(|a| a.vendor == vendor && a.device == device)
}
pub fn bdf(bus: u16, dev: u16, func: u16) -> u16 { bus << 8 | dev << 3 | func }

/// Identificação (vendor, device) do dispositivo em `bdf`, ou `None` se não existe.
pub fn id_of<C: PciCfg + ?Sized>(c: &mut C, bdf: u16) -> Option<(u16, u16)> {
    let v = c.cfg_read(bdf, 0);
    if v & 0xFFFF == 0xFFFF || v == 0 { None } else { Some((v as u16, (v >> 16) as u16)) }
}

/// Le exclusivamente o registrador PCI COMMAND (offset 0x04) de uma função presente.
/// É destinado à auditoria de bus-master: não concede leitura de BAR/capabilities nem escrita PCI.
pub fn audit_command<C: PciCfg + ?Sized>(c: &mut C, bdf: u16) -> Result<u16, i64> {
    if id_of(c, bdf).is_none() { return Err(ENODEV); }
    Ok(c.cfg_read(bdf, 0x04) as u16)
}

/// Acha o `index`-ésimo dispositivo `vendor:device` (todos os barramentos PCI 0..255).
pub fn find<C: PciCfg + ?Sized>(c: &mut C, vendor: u16, device: u16, index: u32) -> Option<u16> {
    let mut seen = 0;
    for bus in 0..MAX_BUS {
        for dev in 0..32 {
            let f0 = bdf(bus, dev, 0);
            if id_of(c, f0).is_none() { continue; }
            let multi = c.cfg_read(f0, 0x0C) >> 16 & 0x80 != 0;
            for func in 0..if multi { 8 } else { 1 } {
                let b = bdf(bus, dev, func);
                if id_of(c, b) == Some((vendor, device)) {
                    if seen == index { return Some(b); }
                    seen += 1;
                }
            }
        }
    }
    None
}

/// Decodifica e MEDE uma BAR de memória. Devolve `(endereço físico, tamanho)`.
/// Mede escrevendo 1s na BAR com a decodificação de memória desligada e restaura tudo (procedimento padrão do PCI).
pub fn bar_region<C: PciCfg + ?Sized>(c: &mut C, bdf: u16, bar: u8, max: u64) -> Result<(u64, u64), i64> {
    if bar > 5 { return Err(EINVAL); }
    let off = 0x10 + 4 * bar as u16;
    let lo = c.cfg_read(bdf, off);
    if lo & 1 != 0 { return Err(EINVAL); }          // BAR de E/S
    let is64 = match (lo >> 1) & 3 { 0 => false, 2 => true, _ => return Err(EINVAL) };
    if is64 && bar == 5 { return Err(EINVAL); }
    let hi = if is64 { c.cfg_read(bdf, off + 4) } else { 0 };
    let phys = ((hi as u64) << 32) | (lo & !0xF) as u64;
    if phys == 0 { return Err(ENODEV); }            // não atribuída pelo firmware
    let cmd = c.cfg_read(bdf, 0x04);
    c.cfg_write(bdf, 0x04, cmd & !0x2);             // sem decodificação de memória durante a medição
    c.cfg_write(bdf, off, 0xFFFF_FFFF);
    let lo_m = c.cfg_read(bdf, off);
    let hi_m = if is64 { c.cfg_write(bdf, off + 4, 0xFFFF_FFFF); c.cfg_read(bdf, off + 4) } else { 0xFFFF_FFFF };
    c.cfg_write(bdf, off, lo);
    if is64 { c.cfg_write(bdf, off + 4, hi); }
    c.cfg_write(bdf, 0x04, cmd);
    let mask = ((hi_m as u64) << 32) | (lo_m & !0xF) as u64;
    let size = (!mask).wrapping_add(1);
    if mask == 0 || size == 0 || !size.is_power_of_two() { return Err(ENODEV); }
    if size < PAGE_SIZE || size > max || size > MMIO_SLOT_SIZE { return Err(EINVAL); }
    Ok((phys, size))
}

/// C19: como `bar_region`, mas aceita BAR menor que uma pagina quando `subpage` (o SDHCI do QEMU tem 256 bytes).
pub fn bar_region_sized<C: PciCfg + ?Sized>(c: &mut C, bdf: u16, bar: u8, max: u64, subpage: bool) -> Result<(u64, u64), i64> {
    if !subpage { return bar_region(c, bdf, bar, max); }
    match bar_region(c, bdf, bar, max.max(PAGE_SIZE)) {
        Err(EINVAL) => {
            // medida de novo sem o piso de uma pagina
            let off = 0x10 + 4 * bar as u16;
            let lo = c.cfg_read(bdf, off);
            if lo & 1 != 0 || (lo >> 1) & 3 != 0 { return Err(EINVAL); }
            let phys = (lo & !0xF) as u64;
            if phys == 0 { return Err(ENODEV); }
            let cmd = c.cfg_read(bdf, 0x04);
            c.cfg_write(bdf, 0x04, cmd & !0x2);
            c.cfg_write(bdf, off, 0xFFFF_FFFF);
            let m = c.cfg_read(bdf, off);
            c.cfg_write(bdf, off, lo);
            c.cfg_write(bdf, 0x04, cmd);
            let size = (!(m & !0xF) as u64 & 0xFFFF_FFFF).wrapping_add(1);
            if size == 0 || !size.is_power_of_two() || size > max { return Err(EINVAL); }
            Ok((phys, size))
        }
        r => r,
    }
}

/// Liga/desliga bus-master (e a decodificacao de memoria) de um dispositivo que a lista libera para DMA.
pub fn set_busmaster<C: PciCfg + ?Sized>(cfg: &mut C, bdf: u16, on: bool) -> Result<(), i64> {
    let (v, d) = id_of(cfg, bdf).ok_or(ENODEV)?;
    if !allowed_at(cfg, bdf).is_some_and(|a| a.dma) { return Err(EACCES); }
    // C19: os discos liberados pela classe sao dirigidos por sondagem (NVMe e SDHCI sem interrupcao): INTx desligado
    let polled = (v, d) == (0x168C, 0x003E) || allowed(v, d).is_none();
    let cmd = cfg.cfg_read(bdf, 0x04);
    // C3.186: o QCA6174 trabalha por sondagem (o driver do net-svc desliga as interrupcoes dentro do chip). Liga tambem o
    // "INTx desligado" (bit 10) do comando PCI: se o chip pedir interrupcao numa linha compartilhada que ninguem atende,
    // nao vira uma tempestade de interrupcoes que para o sistema inteiro. So a metade do comando e reescrita: a do
    // status e RW1C (escrever 1 apagaria bits de erro).
    let new = if polled {
        let c = (cmd & 0xFFFF) | 0x400;
        if on { c | 0x6 } else { c & !0x4 }
    } else if on { cmd | 0x6 } else { cmd & !0x4 };
    cfg.cfg_write(bdf, 0x04, new);
    Ok(())
}

/// Desliga o ASPM (L0s/L1) do enlace PCIe de um dispositivo da lista com `dma` (bits 1:0 do Link Control da capacidade PCIe), como o
/// `ath10k_pci_hif_power_up` do Linux faz antes de subir o QCA6174. Devolve o Link Control ANTERIOR (16 bits) ou -errno.
/// So mexe nesses 2 bits (os bits de status da metade alta do dword sao RW1C: escrevo 0 neles, o que nao limpa nada).
pub fn aspm_off<C: PciCfg + ?Sized>(c: &mut C, bdf: u16) -> Result<i64, i64> {
    id_of(c, bdf).ok_or(ENODEV)?;
    if !allowed_at(c, bdf).is_some_and(|a| a.dma) { return Err(EACCES); }
    if c.cfg_read(bdf, 0x04) >> 16 & 0x10 == 0 { return Err(ENODEV); }
    let mut p = (c.cfg_read(bdf, 0x34) & 0xFC) as u16;
    for _ in 0..48 {
        if p < 0x40 { break; }
        let h = c.cfg_read(bdf, p);
        if h & 0xFF == 0x10 {                                    // capacidade PCI Express
            let lnk = c.cfg_read(bdf, p + 0x10);                  // Link Control (15:0) | Link Status (31:16)
            let old = lnk & 0xFFFF;
            if old & 3 != 0 { c.cfg_write(bdf, p + 0x10, old & !3); }
            return Ok(old as i64);
        }
        p = (h >> 8 & 0xFC) as u16;
    }
    Err(ENODEV)
}

/// C22.9: HD Audio Intel com som limpo, como o Linux faz no `azx_init_pci`: zera os bits 2:0 do TCSEL (0x44; o manual da
/// Intel e o Linux: "ensuring these bits are 0 clears playback static") e desliga o "no snoop" (bit 11 do DEVC, 0x78:
/// com ele ligado o controlador le a memoria sem passar pelo cache do processador, e o som que ainda esta no cache sai
/// velho: estalos e chiado). So controladores HD Audio Intel da lista com DMA; nada mais da configuracao e escrito.
/// Devolve `tcsel_antigo | devc_antigo << 8`.
pub fn hda_snoop_fix<C: PciCfg + ?Sized>(c: &mut C, bdf: u16) -> Result<i64, i64> {
    let (v, _) = id_of(c, bdf).ok_or(ENODEV)?;
    if v != 0x8086 || !allowed_at(c, bdf).is_some_and(|a| a.dma) { return Err(EACCES); }
    if c.cfg_read(bdf, 0x08) >> 16 != 0x0403 { return Err(EACCES); }   // classe 04, subclasse 03 (HD Audio)
    let t = c.cfg_read(bdf, 0x44);
    if t & 7 != 0 { c.cfg_write(bdf, 0x44, t & !7); }
    let d = c.cfg_read(bdf, 0x78);
    if d & (1 << 11) != 0 { c.cfg_write(bdf, 0x78, d & !(1 << 11)); }
    Ok((t & 0xFF) as i64 | ((d & 0xFFFF) as i64) << 8)
}

/// Lista (so para diagnostico) o `index`-esimo dispositivo PCI presente: `bdf << 48 | classe16 << 32 | (device << 16 | vendor)`.
/// Janela da abertura grafica (BAR2 da HD 615) que o processo com CAP_FB enxerga alem do framebuffer: 16 MiB.
/// Cobre o buffer nativo 1800x1200 (8,6 MiB) a partir de 4 MiB. So vale para o `fb.addr` que o GRUB entregou
/// DENTRO dessa BAR; qualquer outra maquina (QEMU, outra GPU) fica com o tamanho do proprio framebuffer.
pub const FB_APERTURE_WINDOW: u64 = 16 * 1024 * 1024;

/// Tamanho (bytes) da janela do framebuffer a mapear no Ring 3: `FB_APERTURE_WINDOW` se o `fb_addr` e exatamente a BAR2
/// de uma Intel 8086:591E; senao 0. Somente leitura da configuracao PCI (nada e escrito, nada e medido).
pub fn fb_aperture_window<C: PciCfg + ?Sized>(c: &mut C, fb_addr: u64) -> u64 {
    let Some(b) = find(c, 0x8086, 0x591E, 0) else { return 0 };
    let lo = c.cfg_read(b, 0x18);
    if lo & 1 != 0 { return 0 }                      // BAR de E/S
    let phys = match (lo >> 1) & 3 {
        0 => (lo & !0xF) as u64,
        2 => ((c.cfg_read(b, 0x1C) as u64) << 32) | (lo & !0xF) as u64,
        _ => return 0,
    };
    if phys != 0 && phys == fb_addr { FB_APERTURE_WINDOW } else { 0 }
}

/// Revela apenas identificacao e classe — nunca da acesso a nada (isso continua exigindo a lista `ALLOWED`).
pub fn enumerate<C: PciCfg + ?Sized>(c: &mut C, index: u32) -> Option<i64> {
    let mut seen = 0;
    for bus in 0..MAX_BUS {
        for dev in 0..32 {
            let f0 = bdf(bus, dev, 0);
            if id_of(c, f0).is_none() { continue; }
            let multi = c.cfg_read(f0, 0x0C) >> 16 & 0x80 != 0;
            for func in 0..if multi { 8 } else { 1 } {
                let b = bdf(bus, dev, func);
                let Some((v, d)) = id_of(c, b) else { continue };
                if seen == index {
                    let class = (c.cfg_read(b, 0x08) >> 16) as u64;
                    return Some(((b as u64) << 48 | class << 32 | (d as u64) << 16 | v as u64) as i64);
                }
                seen += 1;
            }
        }
    }
    None
}

/// Acorda um controlador permitido com `wake`: sai de D1/D2/D3 (PMCSR) e liga a decodificacao de memoria.
/// Devolve o estado de energia ANTERIOR (0..3) ou `0x100 | estado` se o dispositivo nao tem a capacidade PM (nada a fazer).
/// O chamador precisa esperar ~10 ms antes de tocar nos registradores (regra do PCI PM).
pub fn wake<C: PciCfg + ?Sized>(c: &mut C, bdf: u16) -> Result<i64, i64> {
    id_of(c, bdf).ok_or(ENODEV)?;
    if !allowed_at(c, bdf).is_some_and(|a| a.wake) { return Err(EACCES); }
    let mut prev = 0x100i64;
    if c.cfg_read(bdf, 0x04) >> 16 & 0x10 != 0 {                 // status: lista de capacidades
        let mut p = (c.cfg_read(bdf, 0x34) & 0xFC) as u16;
        for _ in 0..16 {
            if p < 0x40 { break; }
            let h = c.cfg_read(bdf, p);
            if h & 0xFF == 1 {                                   // capacidade de gerenciamento de energia
                let cs = c.cfg_read(bdf, p + 4);
                prev = (cs & 3) as i64;
                if cs & 3 != 0 { c.cfg_write(bdf, p + 4, cs & !3 & 0x7FFF); } // D0; bit 15 (PME status, W1C) fica 0
                break;
            }
            p = (h >> 8 & 0xFC) as u16;
        }
    }
    let cmd = c.cfg_read(bdf, 0x04) & 0xFFFF;
    c.cfg_write(bdf, 0x04, cmd | 0x2);
    Ok(prev)
}

/// Janela virtual de DMA (buffers contiguos); 16 MiB por processo.
pub const DMA_BASE: u64 = USER_BASE + 0x4000_0000;
pub const DMA_MAX_PAGES: u32 = 4096;
const _: () = assert!(DMA_BASE >= MMIO_BASE + MMIO_SLOTS as u64 * MMIO_SLOT_SIZE);

/// Aloca `pages` paginas FISICAMENTE contiguas, mapeia (usuario RW, sem execucao) em `DMA_BASE + *used * 4096`
/// e devolve `(endereco virtual, endereco fisico)`. `used` conta as paginas ja entregues ao processo.
pub fn dma_alloc<M: PhysMem>(mem: &mut M, root: u64, used: &mut u32, pages: u32) -> Result<(u64, u64), i64> {
    if pages == 0 || pages > 2048 || used.checked_add(pages).is_none_or(|t| t > DMA_MAX_PAGES) { return Err(EINVAL); }
    let phys = mem.alloc_contiguous(pages as usize).ok_or(ENOMEM)?;
    let base = DMA_BASE + *used as u64 * PAGE_SIZE;
    for i in 0..pages as u64 {
        if crate::mem::paging::map_4k(mem, root, base + i * PAGE_SIZE, phys + i * PAGE_SIZE, Perm::USER_RW).is_err() {
            for j in 0..i { let _ = unmap_4k(mem, root, base + j * PAGE_SIZE); }
            for j in 0..pages as u64 { mem.free_frame(phys + j * PAGE_SIZE); }
            return Err(ENOMEM);
        }
    }
    *used += pages;
    Ok((base, phys))
}

/// Tabela de mapeamentos de um processo: `(bdf, bar)`, `bdf == 0xFFFF` = livre.
pub type MmioTable = [(u16, u8); MMIO_SLOTS];
pub const MMIO_EMPTY: MmioTable = [(0xFFFF, 0); MMIO_SLOTS];

pub fn slot_vaddr(slot: usize) -> u64 { MMIO_BASE + slot as u64 * MMIO_SLOT_SIZE }

/// Escolhe o slot: o já usado por `(bdf, bar)` (`false` = já mapeado) ou o primeiro livre (`true` = novo).
pub fn pick_slot(t: &MmioTable, bdf: u16, bar: u8) -> Option<(usize, bool)> {
    if let Some(i) = t.iter().position(|&e| e == (bdf, bar)) { return Some((i, false)); }
    t.iter().position(|&e| e.0 == 0xFFFF).map(|i| (i, true))
}

/// Mapeia `size` bytes de MMIO (sem cache, sem execução, usuário RW) em `slot`. Desfaz tudo se algo falhar.
pub fn map_bar<M: PhysMem>(mem: &mut M, root: u64, slot: usize, phys: u64, size: u64) -> Result<u64, i64> {
    let base = slot_vaddr(slot);
    for p in 0..size / PAGE_SIZE {
        if map_mmio_4k(mem, root, base + p * PAGE_SIZE, phys + p * PAGE_SIZE, Perm::USER_RW).is_err() {
            for q in 0..p { let _ = unmap_4k(mem, root, base + q * PAGE_SIZE); }
            return Err(ENOMEM);
        }
    }
    Ok(base)
}

/// Execução completa de `mmio_map` (tudo menos o acesso ao hardware real): devolve o endereço virtual ou -errno.
pub fn mmio_map<M: PhysMem, C: PciCfg + ?Sized>(mem: &mut M, cfg: &mut C, root: u64, table: &mut MmioTable, bdf_: u16, bar: u8) -> i64 {
    if id_of(cfg, bdf_).is_none() { return ENODEV; }
    let Some(a) = allowed_at(cfg, bdf_) else { return EACCES };
    let Some(&(_, max)) = a.bars.iter().find(|b| b.0 == bar) else { return EACCES };
    let Some((slot, fresh)) = pick_slot(table, bdf_, bar) else { return ENOMEM };
    let (phys, size) = match bar_region_sized(cfg, bdf_, bar, max, a.subpage) { Ok(x) => x, Err(e) => return e };
    // C19: BAR menor que uma pagina (so com `subpage`): mapeia a pagina que a contem e devolve o endereco do registrador 0
    let (page, size, within) = if size < PAGE_SIZE { (phys & !(PAGE_SIZE - 1), PAGE_SIZE, phys & (PAGE_SIZE - 1)) } else { (phys, size, 0) };
    if !fresh { return (slot_vaddr(slot) + within) as i64; }
    match map_bar(mem, root, slot, page, size) {
        Ok(va) => { table[slot] = (bdf_, bar); (va + within) as i64 }
        Err(e) => e,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::mem::paging::testmem::Arena;
    use crate::mem::paging::{translate, DEVICE, PCD, PRESENT, PWT, WRITE};
    use std::collections::HashMap;

    /// Barramento falso com BARs que "medem" como o hardware: escrever 1s devolve a máscara do tamanho.
    struct Fake { regs: HashMap<(u16, u16), u32>, bar_size: HashMap<(u16, u16), u32>, decode_off_during_probe: bool, log: Vec<(u16, u16, u32)> }
    impl Fake {
        fn new() -> Self { Fake { regs: HashMap::new(), bar_size: HashMap::new(), decode_off_during_probe: false, log: Vec::new() } }
        fn dev(&mut self, b: u16, vendor: u16, device: u16) { self.regs.insert((b, 0), (device as u32) << 16 | vendor as u32); }
        fn bar(&mut self, b: u16, n: u8, value: u32, size: u32) { let o = 0x10 + 4 * n as u16; self.regs.insert((b, o), value); self.bar_size.insert((b, o), size); }
    }
    impl PciCfg for Fake {
        fn cfg_read(&mut self, b: u16, off: u16) -> u32 {
            if off == 0 && !self.regs.contains_key(&(b, 0)) { return 0xFFFF_FFFF; }
            *self.regs.get(&(b, off)).unwrap_or(&0)
        }
        fn cfg_write(&mut self, b: u16, off: u16, v: u32) {
            self.log.push((b, off, v));
            if off == 0x04 { self.decode_off_during_probe |= v & 2 == 0; }
            if let Some(&sz) = self.bar_size.get(&(b, off)) {
                let old = self.regs[&(b, off)];
                if v == 0xFFFF_FFFF { let m = if sz == 0 { 0xFFFF_FFFF } else { (!(sz - 1) & !0xF) | (old & 0xF) }; self.regs.insert((b, off), m); return; }
            }
            self.regs.insert((b, off), v);
        }
    }
    fn qemu_vga(f: &mut Fake) -> u16 { let b = bdf(0, 2, 0); f.dev(b, 0x1234, 0x1111); f.bar(b, 0, 0xFD00_0008, 16 << 20); f.bar(b, 2, 0xFEBF_0000, 4096); f.regs.insert((b, 4), 7); b }
    fn mem() -> (Arena, u64) {
        let mut m = Arena::new(64);
        let kroot = m.alloc_frame().unwrap();
        let pdpt = m.alloc_frame().unwrap();
        m.table_write(kroot, 0, pdpt | PRESENT | WRITE);
        let root = crate::proc::task::build_address_space(&mut m, kroot, &[0xCC; 16]).unwrap();
        (m, root)
    }

    #[test]
    fn find_walks_buses_and_functions_and_counts_matches() {
        let mut f = Fake::new();
        f.dev(bdf(0, 2, 0), 0x8086, 0x591E);
        f.dev(bdf(0, 5, 0), 0x8086, 0x591E);
        f.regs.insert((bdf(0, 5, 0), 0x0C), 0x0080_0000); // multifuncao
        f.dev(bdf(0, 5, 3), 0x8086, 0x591E);
        f.dev(bdf(3, 31, 7), 0x8086, 0x591E);
        assert_eq!(find(&mut f, 0x8086, 0x591E, 0), Some(bdf(0, 2, 0)));
        assert_eq!(find(&mut f, 0x8086, 0x591E, 1), Some(bdf(0, 5, 0)));
        assert_eq!(find(&mut f, 0x8086, 0x591E, 2), Some(bdf(0, 5, 3)), "funcoes so se o bit multifuncao estiver ligado");
        assert_eq!(find(&mut f, 0x8086, 0x591E, 3), None, "3:31.7 esta atras de uma funcao 0 ausente");
        assert_eq!(find(&mut f, 0x1234, 0x1111, 0), None);
    }

    #[test]
    fn bar_region_measures_the_size_with_decode_off_and_restores_everything() {
        let mut f = Fake::new();
        let b = qemu_vga(&mut f);
        let before = f.regs.clone();
        assert_eq!(bar_region(&mut f, b, 2, 4096), Ok((0xFEBF_0000, 4096)));
        assert!(f.decode_off_during_probe, "decodificacao de memoria desligada durante a medicao");
        assert_eq!(f.regs, before, "BAR e comando restaurados");
        assert_eq!(f.log.last(), Some(&(b, 4, 7)), "o comando original e a ultima escrita");
    }

    #[test]
    fn bar_region_handles_64_bit_bars_and_rejects_bad_ones() {
        let mut f = Fake::new();
        let b = bdf(0, 2, 0);
        f.dev(b, 0x8086, 0x591E);
        f.bar(b, 0, 0xDB00_0004, 16 << 20);       // 64 bits, parte alta em BAR1
        f.regs.insert((b, 0x14), 0x0000_0001);
        f.bar_size.insert((b, 0x14), 0);          // a parte alta nao tem bits de tamanho
        let m = bar_region(&mut f, b, 0, 16 << 20);
        assert_eq!(m, Ok((0x1_DB00_0000, 16 << 20)), "{m:?}");
        assert_eq!(bar_region(&mut f, b, 0, 4096), Err(EINVAL), "maior que o teto");
        f.regs.insert((b, 0x18), 0x0000_E001);    // BAR de E/S
        assert_eq!(bar_region(&mut f, b, 2, 1 << 30), Err(EINVAL));
        f.regs.insert((b, 0x1C), 0);              // BAR nao atribuida
        assert_eq!(bar_region(&mut f, b, 3, 1 << 30), Err(ENODEV));
        assert_eq!(bar_region(&mut f, b, 6, 1 << 30), Err(EINVAL));
        f.regs.insert((b, 0x20), 0x1000_0006);    // tipo reservado
        assert_eq!(bar_region(&mut f, b, 4, 1 << 30), Err(EINVAL));
    }

    #[test]
    fn mmio_map_maps_uncached_device_pages_once_and_never_frees_the_device_frames() {
        let mut f = Fake::new();
        let b = qemu_vga(&mut f);
        let (mut m, root) = mem();
        let free0 = m.free_count();
        let mut t = MMIO_EMPTY;
        let va = mmio_map(&mut m, &mut f, root, &mut t, b, 2);
        assert_eq!(va, MMIO_BASE as i64);
        let tr = translate(&m, root, MMIO_BASE).expect("mapeado");
        assert_eq!(tr.phys, 0xFEBF_0000);
        assert!(tr.perm.user && tr.perm.write && !tr.perm.exec);
        // folha: DEVICE + PCD + PWT
        let leaf = crate::mem::paging::leaf_entry(&m, root, MMIO_BASE).unwrap();
        assert!(leaf & DEVICE != 0 && leaf & PCD != 0 && leaf & PWT != 0, "sem cache: {leaf:#x}");
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, b, 2), va, "pedir de novo devolve o mesmo endereco");
        assert_eq!(t[0], (b, 2));
        crate::mem::paging::destroy_user_space(&mut m, root);
        assert!(m.free_count() >= free0 + 1, "tabelas liberadas");
        // o frame "fisico" do dispositivo (0xFEBF_0000) nao esta no pool, entao nao pode ter sido liberado por engano
    }

    #[test]
    fn mmio_map_refuses_unknown_devices_unlisted_bars_and_a_full_table() {
        let mut f = Fake::new();
        let b = qemu_vga(&mut f);
        let (mut m, root) = mem();
        let mut t = MMIO_EMPTY;
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, b, 0), EACCES, "BAR0 do VGA e o framebuffer do kernel");
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, bdf(0, 9, 0), 2), ENODEV, "nao existe");
        let other = bdf(0, 3, 0);
        f.dev(other, 0x10DE, 0x1234);
        f.bar(other, 0, 0xE000_0000, 4096);
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, other, 0), EACCES, "fora da lista");
        assert!(t.iter().all(|e| e.0 == 0xFFFF), "nada registrado");
        // tabela cheia
        t = [(1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0)];
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, b, 2), ENOMEM);
    }

    #[test]
    fn a_failed_mapping_is_rolled_back_when_frames_run_out() {
        let mut f = Fake::new();
        let b = bdf(0, 2, 0);
        f.dev(b, 0x8086, 0x591E);
        f.bar(b, 0, 0xDB00_0004, 16 << 20);
        f.regs.insert((b, 0x14), 0);
        f.bar_size.insert((b, 0x14), 0);
        f.regs.insert((b, 0x10), 0xDB00_0004);
        let (mut m, root) = mem();
        while m.free_count() > 4 { m.alloc_frame(); }
        let mut t = MMIO_EMPTY;
        // 16 MiB = 4096 paginas = 8 tabelas folha; a arena de teste tem poucos frames
        let r = mmio_map(&mut m, &mut f, root, &mut t, b, 0);
        assert_eq!(r, ENOMEM);
        assert!(t.iter().all(|e| e.0 == 0xFFFF), "slot nao ocupado apos falha");
        assert!(translate(&m, root, MMIO_BASE).is_none(), "paginas ja mapeadas foram desfeitas");
    }

    #[test]
    fn qca6174_gets_dma_and_aspm_off_touches_only_the_two_aspm_bits() {
        let mut f = Fake::new();
        let w = bdf(1, 0, 0);
        f.dev(w, 0x168C, 0x003E);
        assert_eq!(set_busmaster(&mut f, w, true), Ok(()), "o Wi-Fi Qualcomm agora pode ter DMA");
        f.regs.insert((w, 4), 0x0010_0006);       // status: tem lista de capacidades
        f.regs.insert((w, 0x34), 0x40);
        f.regs.insert((w, 0x40), 0x0000_5001);    // PM -> proxima em 0x50
        f.regs.insert((w, 0x50), 0x0002_0010);    // PCIe
        f.regs.insert((w, 0x60), 0x1011_0043);    // Link Status 0x1011 | Link Control 0x0043 (ASPM L0s+L1 ligados)
        assert_eq!(aspm_off(&mut f, w), Ok(0x43));
        assert_eq!(f.regs[&(w, 0x60)], 0x0000_0040, "so os bits 1:0 caem; status (RW1C) escrito como 0");
        assert_eq!(aspm_off(&mut f, w), Ok(0x40), "ja desligado: nao escreve de novo");
        let o = bdf(0, 2, 0);
        f.dev(o, 0x8086, 0x591E);                 // GPU: sem dma -> negado
        assert_eq!(aspm_off(&mut f, o), Err(EACCES));
        assert_eq!(aspm_off(&mut f, bdf(5, 0, 0)), Err(ENODEV));
    }

    #[test]
    fn c19_disks_are_allowed_by_class_any_vendor_and_others_are_not() {
        let (mut m, root) = mem();
        let mut f = Fake::new();
        // SSD NVMe de um fabricante que a lista nao conhece: liberado pela classe 01:08:02
        let n = bdf(1, 0, 0);
        f.dev(n, 0x1C5C, 0x1327);
        f.regs.insert((n, 0x08), 0x0108_0200);
        f.bar(n, 0, 0xFE00_0004, 16 * 1024);  // 64 bits
        f.regs.insert((n, 0x14), 0);
        f.bar_size.insert((n, 0x14), 0);
        f.regs.insert((n, 4), 0x0010_0006);
        let mut t = MMIO_EMPTY;
        let va = mmio_map(&mut m, &mut f, root, &mut t, n, 0);
        assert!(va > 0, "{va}");
        assert_eq!(set_busmaster(&mut f, n, true), Ok(()));
        assert_eq!(f.regs[&(n, 4)] & 0x406, 0x406, "bus-master + memoria + INTx desligado (o driver sonda)");
        assert!(allowed_at(&mut f, n).is_some_and(|a| a.wake));
        // um controlador SATA (01:06:01) de qualquer um: nao
        let s = bdf(2, 0, 0);
        f.dev(s, 0x1234, 0x5678);
        f.regs.insert((s, 0x08), 0x0106_0100);
        f.bar(s, 5, 0xFD00_0000, 8192);
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, s, 5), EACCES);
        assert_eq!(set_busmaster(&mut f, s, true), Err(EACCES));
        // eMMC da Intel (08:05:01, 4 KiB)
        let e = bdf(0, 0x1E, 4);
        f.dev(e, 0x8086, 0x9D2B);
        f.regs.insert((e, 0x08), 0x0805_0100);
        f.bar(e, 0, 0xFE01_0000, 4096);
        assert!(mmio_map(&mut m, &mut f, root, &mut t, e, 0) > 0);
    }

    #[test]
    fn c19_qemu_sdhci_small_bar_maps_its_page_and_points_at_register_zero() {
        let (mut m, root) = mem();
        let mut f = Fake::new();
        let q = bdf(0, 4, 0);
        f.dev(q, 0x1B36, 0x0007);
        f.regs.insert((q, 0x08), 0x0805_0100);
        f.bar(q, 0, 0xFEBD_1100, 256);
        let mut t = MMIO_EMPTY;
        let va = mmio_map(&mut m, &mut f, root, &mut t, q, 0);
        assert!(va > 0 && va as u64 & 0xFFF == 0x100, "{va:#x}");
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, q, 0), va, "segunda vez: o mesmo endereco");
        // um dispositivo de verdade com BAR pequena (sem `subpage`) continua recusado
        let r = bdf(0, 5, 0);
        f.dev(r, 0x8086, 0x9D2B);
        f.regs.insert((r, 0x08), 0x0805_0100);
        f.bar(r, 0, 0xFEBD_2100, 256);
        assert_eq!(mmio_map(&mut m, &mut f, root, &mut t, r, 0), EINVAL);
    }

    #[test]
    fn c3186_qca6174_busmaster_also_disables_intx_and_keeps_status_bits() {
        let mut f = Fake::new();
        let w = bdf(1, 0, 0);
        f.dev(w, 0x168C, 0x003E);
        f.regs.insert((w, 4), 0x0010_0002); // status com a capacidade (bit 20) e memoria ligada
        assert_eq!(set_busmaster(&mut f, w, true), Ok(()));
        assert_eq!(f.regs[&(w, 4)], 0x0000_0406, "memoria + bus-master + INTx desligado; status escrito como 0 (RW1C)");
        assert_eq!(set_busmaster(&mut f, w, false), Ok(()));
        assert_eq!(f.regs[&(w, 4)], 0x0000_0402, "sem bus-master, INTx continua desligado");
    }

    #[test]
    fn wifi_allows_busmaster_but_only_through_the_explicit_call() {
        let mut f = Fake::new();
        let w = bdf(2, 0, 0);
        f.dev(w, 0x11AB, 0x2B38);
        f.regs.insert((w, 4), 0);
        assert_eq!(f.regs[&(w, 4)], 0, "listar/permitir nao liga nada");
        assert_eq!(set_busmaster(&mut f, w, true), Ok(()));
        assert_eq!(f.regs[&(w, 4)], 6);
        assert_eq!(set_busmaster(&mut f, w, false), Ok(()));
        assert_eq!(f.regs[&(w, 4)] & 4, 0);
        // outro dispositivo Marvell qualquer continua negado
        let o = bdf(2, 1, 0);
        f.dev(o, 0x11AB, 0x1234);
        assert_eq!(set_busmaster(&mut f, o, true), Err(EACCES));
    }

    #[test]
    fn xhci_controllers_are_allowed_with_dma_and_only_bar0() {
        for (v, d, bar) in [(0x8086u16, 0x9D2Fu16, 64u64 * 1024), (0x1B36, 0x000D, 16 * 1024)] {
            let a = allowed(v, d).expect("xHCI na lista");
            assert!(a.dma, "o xHC precisa de DMA (aneis e contextos)");
            assert_eq!(a.bars, &[(0u8, bar)][..], "so a BAR0");
        }
        assert!(allowed(0x8086, 0x9D2F).unwrap().wake, "Surface Go: sai de D3 se o firmware o deixou la");
    }
    #[test]
    fn busmaster_only_for_devices_the_list_allows_dma() {
        let mut f = Fake::new();
        let nic = bdf(0, 3, 0);
        f.dev(nic, 0x8086, 0x100E);
        f.regs.insert((nic, 4), 1);
        assert_eq!(set_busmaster(&mut f, nic, true), Ok(()));
        assert_eq!(f.regs[&(nic, 4)], 1 | 6);
        assert_eq!(set_busmaster(&mut f, nic, false), Ok(()));
        assert_eq!(f.regs[&(nic, 4)] & 4, 0, "so o bus-master desliga; a memoria continua");
        let vga = qemu_vga(&mut f);
        assert_eq!(set_busmaster(&mut f, vga, true), Err(EACCES), "VGA nao recebe DMA");
        assert_eq!(f.regs[&(vga, 4)], 7, "e nada foi escrito");
        assert_eq!(set_busmaster(&mut f, bdf(0, 9, 0), true), Err(ENODEV));
    }

    #[test]
    fn hd_audio_9d71_gets_dma_and_wake_but_the_sst_dsp_9d70_stays_read_only() {
        let mut f = Fake::new();
        let (hda, sst, qemu) = (bdf(0, 14, 0), bdf(0, 19, 0), bdf(0, 4, 0));
        f.dev(hda, 0x8086, 0x9D71);
        f.dev(sst, 0x8086, 0x9D70);
        f.dev(qemu, 0x8086, 0x2668);
        for b in [hda, sst, qemu] { f.regs.insert((b, 4), 1); }
        assert_eq!(set_busmaster(&mut f, hda, true), Ok(()));
        assert_eq!(set_busmaster(&mut f, qemu, true), Ok(()));
        assert_eq!(set_busmaster(&mut f, sst, true), Err(EACCES), "o DSP SST nao recebe DMA");
        assert_eq!(f.regs[&(sst, 4)], 1);
        assert!(wake(&mut f, hda).is_ok());
        assert_eq!(wake(&mut f, sst), Err(EACCES));
        assert_eq!(wake(&mut f, qemu), Err(EACCES));
    }

    #[test]
    fn c229_hda_snoop_fix_clears_only_tcsel_and_nosnoop_on_intel_hd_audio() {
        let mut f = Fake::new();
        let (hda, sst, vga) = (bdf(0, 14, 0), bdf(0, 19, 0), bdf(0, 2, 0));
        f.dev(hda, 0x8086, 0x9D71);
        f.dev(sst, 0x8086, 0x9D70);
        f.dev(vga, 0x8086, 0x591E);
        f.regs.insert((hda, 0x08), 0x0403_0021);
        f.regs.insert((sst, 0x08), 0x0401_0021);
        f.regs.insert((hda, 0x44), 0xAB00_0007);
        f.regs.insert((hda, 0x78), 0x1234_0805);
        assert_eq!(hda_snoop_fix(&mut f, hda), Ok(0x07 | 0x0805 << 8));
        assert_eq!(f.regs[&(hda, 0x44)], 0xAB00_0000, "so os bits 2:0 do TCSEL");
        assert_eq!(f.regs[&(hda, 0x78)], 0x1234_0005, "so o bit 11 (no snoop) do DEVC");
        let n = f.log.len();
        assert_eq!(hda_snoop_fix(&mut f, hda), Ok(0x0005 << 8), "ja limpo");
        assert_eq!(f.log.len(), n, "ja limpo: nada escrito");
        assert_eq!(hda_snoop_fix(&mut f, sst), Err(EACCES), "o DSP SST nao");
        assert_eq!(hda_snoop_fix(&mut f, vga), Err(EACCES), "outro dispositivo nao");
        assert_eq!(hda_snoop_fix(&mut f, bdf(0, 9, 0)), Err(ENODEV));
    }

    #[test]
    fn wake_takes_a_listed_i2c_controller_out_of_d3_and_enables_memory() {
        let mut f = Fake::new();
        let b = bdf(0, 21, 0);
        f.dev(b, 0x8086, 0x9D60);
        f.regs.insert((b, 4), 0x0010_0000);          // status: tem lista de capacidades; comando 0
        f.regs.insert((b, 0x34), 0x80);
        f.regs.insert((b, 0x80), 0x0000_9001);       // cap 0x01 (PM), proxima = 0x90
        f.regs.insert((b, 0x84), 0x0000_8003);       // D3hot + PME status
        assert_eq!(wake(&mut f, b), Ok(3));
        assert_eq!(f.regs[&(b, 0x84)], 0, "D0; o bit W1C nao e escrito com 1");
        assert_eq!(f.regs[&(b, 4)] & 2, 2, "memoria ligada");
        let cmd = f.regs[&(b, 4)];
        f.regs.insert((b, 4), cmd | 0x0010_0000); // o status (W1C) nao existe no Fake: devolve o bit de capacidades
        assert_eq!(wake(&mut f, b), Ok(0), "ja estava em D0");
    }

    #[test]
    fn enumerate_lists_ids_and_classes_in_bus_order_and_ends_with_none() {
        let mut f = Fake::new();
        f.dev(bdf(0, 2, 0), 0x8086, 0x591E);
        f.regs.insert((bdf(0, 2, 0), 0x08), 0x0300_0004);
        f.dev(bdf(0, 21, 0), 0x8086, 0x9D60);
        f.regs.insert((bdf(0, 21, 0), 0x08), 0x0C80_0021);
        let a = enumerate(&mut f, 0).unwrap() as u64;
        assert_eq!((a >> 48) as u16, bdf(0, 2, 0));
        assert_eq!((a >> 32) as u16, 0x0300);
        assert_eq!(a as u32, 0x591E_8086);
        let b = enumerate(&mut f, 1).unwrap() as u64;
        assert_eq!((b >> 48) as u16, bdf(0, 21, 0));
        assert_eq!(enumerate(&mut f, 2), None);
        assert!(enumerate(&mut f, 0).unwrap() > 0, "nunca colide com -errno");
    }

    #[test]
    fn user_framebuffer_is_write_combining_with_pat_or_uncached_without_it_never_plain_writeback() {
        use crate::mem::paging::{map_fb_4k, leaf_entry, FB_WC, PAT_4K};
        use core::sync::atomic::Ordering::Relaxed;
        let (mut m, root) = mem();
        FB_WC.store(false, Relaxed);
        map_fb_4k(&mut m, root, crate::proc::image::FB_BASE, 0xFD00_0000, Perm::USER_RW).unwrap();
        let e = leaf_entry(&m, root, crate::proc::image::FB_BASE).unwrap();
        assert!(e & PCD != 0 && e & PWT != 0 && e & PAT_4K == 0 && e & DEVICE != 0, "sem PAT: sem cache {e:#x}");
        FB_WC.store(true, Relaxed);
        map_fb_4k(&mut m, root, crate::proc::image::FB_BASE + 4096, 0xFD00_1000, Perm::USER_RW).unwrap();
        let e = leaf_entry(&m, root, crate::proc::image::FB_BASE + 4096).unwrap();
        assert!(e & PAT_4K != 0 && e & PCD == 0 && e & PWT == 0 && e & DEVICE != 0, "com PAT: indice 4 (WC) {e:#x}");
        FB_WC.store(false, Relaxed);
    }

    #[test]
    fn wake_without_pm_capability_and_for_unlisted_or_non_wake_devices() {
        let mut f = Fake::new();
        let b = bdf(0, 21, 1);
        f.dev(b, 0x8086, 0x9D61);
        assert_eq!(wake(&mut f, b), Ok(0x100), "sem capacidade PM");
        assert_eq!(f.regs[&(b, 4)] & 2, 2);
        let nic = bdf(0, 3, 0);
        f.dev(nic, 0x8086, 0x100E);
        f.regs.insert((nic, 4), 1);
        assert_eq!(wake(&mut f, nic), Err(EACCES), "e1000 nao tem wake");
        assert_eq!(f.regs[&(nic, 4)], 1, "e nada foi escrito");
        let other = bdf(0, 4, 0);
        f.dev(other, 0x10DE, 0x1234);
        assert_eq!(wake(&mut f, other), Err(EACCES));
        assert_eq!(wake(&mut f, bdf(0, 9, 0)), Err(ENODEV));
    }

    #[test]
    fn dma_alloc_is_contiguous_mapped_user_rw_nx_and_freed_on_exit() {
        let (mut m, root) = mem();
        let free0 = m.free_count();
        let mut used = 0;
        let (va, pa) = dma_alloc(&mut m, root, &mut used, 4).unwrap();
        assert_eq!(va, DMA_BASE);
        for i in 0..4u64 {
            let t = translate(&m, root, va + i * 4096).unwrap();
            assert_eq!(t.phys, pa + i * 4096, "contiguo");
            assert!(t.perm.user && t.perm.write && !t.perm.exec);
            let _ = t.huge;
        }
        let (va2, pa2) = dma_alloc(&mut m, root, &mut used, 2).unwrap();
        assert_eq!(va2, DMA_BASE + 4 * 4096);
        assert_ne!(pa2, pa);
        assert_eq!(used, 6);
        assert_eq!(dma_alloc(&mut m, root, &mut used, 0), Err(EINVAL));
        assert_eq!(dma_alloc(&mut m, root, &mut used, 2049), Err(EINVAL));
        used = DMA_MAX_PAGES - 1;
        assert_eq!(dma_alloc(&mut m, root, &mut used, 2), Err(EINVAL), "teto por processo");
        crate::mem::paging::destroy_user_space(&mut m, root);
        assert!(m.free_count() > free0, "os 6 frames de DMA voltaram ao pool");
    }

    #[test]
    fn dma_alloc_supports_the_qca6174_arena_above_256_pages() {
        let mut m = Arena::new(1200);
        let kroot = m.alloc_frame().unwrap();
        let pdpt = m.alloc_frame().unwrap();
        m.table_write(kroot, 0, pdpt | PRESENT | WRITE);
        let root = crate::proc::task::build_address_space(&mut m, kroot, &[0xCC; 16]).unwrap();
        let mut used = 0;
        let (va, pa) = dma_alloc(&mut m, root, &mut used, 1092).unwrap();
        assert_eq!(va, DMA_BASE);
        assert_eq!(used, 1092);
        assert_eq!(pa & 0xfff, 0);
        assert!(pa + 1092 * PAGE_SIZE <= 0x1_0000_0000);
        assert_eq!(translate(&m, root, va).unwrap().phys, pa);
        assert_eq!(translate(&m, root, va + 1091 * PAGE_SIZE).unwrap().phys, pa + 1091 * PAGE_SIZE);
        crate::mem::paging::destroy_user_space(&mut m, root);
    }

    #[test]
    fn dma_alloc_fails_cleanly_when_there_is_no_contiguous_run() {
        let (mut m, root) = mem();
        let mut keep = std::vec::Vec::new();
        while m.free_count() > 6 { keep.push(m.alloc_frame().unwrap()); }
        // fragmenta: libera de dois em dois
        for f in keep.iter().step_by(2) { m.free_frame(*f); }
        let free = m.free_count();
        let mut used = 0;
        assert_eq!(dma_alloc(&mut m, root, &mut used, 40), Err(ENOMEM));
        assert_eq!(used, 0);
        assert_eq!(m.free_count(), free, "nenhum frame preso");
    }

    #[test]
    fn slots_never_overlap_the_stack_or_the_framebuffer_window() {
        for s in 0..MMIO_SLOTS { assert!(slot_vaddr(s) + MMIO_SLOT_SIZE <= crate::proc::image::STACK_TOP); assert!(slot_vaddr(s) >= crate::proc::image::FB_BASE + (32 << 20)); }
    }

    #[test]
    fn fb_window_only_when_the_framebuffer_is_the_gpu_aperture() {
        let mut f = Fake::new();
        let b = bdf(0, 2, 0);
        f.dev(b, 0x8086, 0x591E);
        f.bar(b, 2, 0xA000_000C, 256 << 20);     // 64 bits, prefetchable
        f.regs.insert((b, 0x1C), 0);
        assert_eq!(fb_aperture_window(&mut f, 0xA000_0000), FB_APERTURE_WINDOW);
        assert_eq!(fb_aperture_window(&mut f, 0xA000_1000), 0, "framebuffer em outro lugar");
        f.regs.insert((b, 0x1C), 1);
        assert_eq!(fb_aperture_window(&mut f, 0xA000_0000), 0, "parte alta diferente");
        assert_eq!(fb_aperture_window(&mut f, 0x1_A000_0000), FB_APERTURE_WINDOW);
        f.regs.insert((b, 0x18), 0xA000_0001);   // E/S
        assert_eq!(fb_aperture_window(&mut f, 0xA000_0000), 0);
        let mut g = Fake::new();
        assert_eq!(fb_aperture_window(&mut g, 0xA000_0000), 0, "sem GPU");
        let q = bdf(0, 2, 0);
        g.dev(q, 0x1234, 0x1111);
        g.bar(q, 2, 0xA000_0000, 4096);
        assert_eq!(fb_aperture_window(&mut g, 0xA000_0000), 0, "VGA do QEMU nao ganha janela");
        let mut h = Fake::new();
        h.dev(b, 0x8086, 0x591E);
        assert_eq!(fb_aperture_window(&mut h, 0), 0, "BAR2 nao atribuida nunca casa com addr 0");
    }
    #[test]
    fn audit_command_is_fixed_read_only_and_requires_present_function() {
        let mut f = Fake::new();
        let qca = bdf(1, 0, 0);
        f.dev(qca, 0x168C, 0x003E);
        f.regs.insert((qca, 0x04), 0x0007);
        assert_eq!(audit_command(&mut f, qca), Ok(0x0007));
        assert_eq!(audit_command(&mut f, bdf(0, 9, 0)), Err(ENODEV));
        assert_eq!(f.regs.get(&(qca, 0x04)), Some(&0x0007));
    }

}
