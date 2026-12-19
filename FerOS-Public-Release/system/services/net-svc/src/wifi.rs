//! Wi-Fi Qualcomm QCA6174 (Surface Go 1) dentro do `net-svc`: liga o `athcore::driver` ao hardware real (BAR0 mapeada + uma arena
//! de DMA) e a pilha TCP/IP. O driver so sobe quando a GUI pede (chave "Wi-Fi" em Ajustes ou no painel rapido): ligar o rádio e um
//! ato explicito do usuario, e enquanto ele esta desligado o chip fica em reset e sem bus-master.
//!
//! SEM IOMMU (ver C3.53-C3.96): com o bus-master ligado o chip enxerga toda a RAM. O processo so entrega ao firmware enderecos
//! da arena que o kernel alocou para ele, e a desliga (reset + bus-master off) ao desligar o Wi-Fi ou se a subida falhar.
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use athcore::driver::{Driver, Notice, State};
use athcore::fwload::CardIds;
use athcore::hw::Hw;
use athcore::ieee80211::Security;
use athcore::reconnect::{Outcome, Reconnect};
use core::sync::atomic::{compiler_fence, Ordering};
use netcore::proto::wifi as pw;
use fer_rt::{println, sys};

/// Arena de DMA pedida ao kernel (4 MiB: aneis + RX/TX + memoria que o firmware pedir). Tenta menores se nao houver bloco contiguo.
const ARENA_PAGES: [u32; 3] = [1024, 768, 512];

pub struct AthHw {
    regs: sys::MmioRegion,
    va: u64,
    pa: u32,
    len: usize,
    pub log: VecDeque<String>,
}

impl Hw for AthHw {
    fn rd(&mut self, off: usize) -> u32 { self.regs.read32(off).unwrap_or(0xFFFF_FFFF) }
    fn wr(&mut self, off: usize, v: u32) { let _ = self.regs.write32(off, v); }
    // C3.186: a pausa tambem esvazia a fila do kernel (os pedidos da interface esperam na caixa do net-svc, nao na fila)
    fn sleep_ms(&mut self, ms: u32) { crate::stash_incoming(); sys::sleep_ms(ms as u64); }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
    fn dma_phys(&self) -> u32 { self.pa }
    fn dma_len(&self) -> usize { self.len }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) {
        if off + out.len() > self.len { out.fill(0); return; }
        compiler_fence(Ordering::SeqCst);
        // SEGURANCA: `va..va+len` e a arena que o kernel mapeou para este processo (dma_alloc); faixa conferida acima.
        unsafe { core::ptr::copy_nonoverlapping((self.va as usize + off) as *const u8, out.as_mut_ptr(), out.len()); }
        compiler_fence(Ordering::SeqCst);
    }
    fn dma_write(&mut self, off: usize, data: &[u8]) {
        if off + data.len() > self.len { return; }
        compiler_fence(Ordering::SeqCst);
        // SEGURANCA: idem.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), (self.va as usize + off) as *mut u8, data.len()); }
        compiler_fence(Ordering::SeqCst);
    }
    fn log(&mut self, m: &str) {
        println!("[wifi] {}", m);
        if self.log.len() >= 64 { self.log.pop_front(); }
        self.log.push_back(m.into());
    }
    fn fill_random(&mut self, out: &mut [u8]) {
        if crate::rng::fill(out).is_err() {
            // sem RDRAND (QEMU sem -cpu max): mistura relogio e contador; o WPA2 avisa no log
            let mut x = sys::time_ms() ^ 0x5DEE_CE66_D1CE_4E5B ^ (out.as_ptr() as u64);
            for b in out.iter_mut() { x ^= x << 13; x ^= x >> 7; x ^= x << 17; *b = x as u8; }
            println!("[wifi] AVISO: sem RDRAND; nonce do WPA2 com entropia fraca");
        }
    }
}

/// Arquivo com o fim do log do Wi-Fi (o /downloads aceita ~2 KiB por arquivo: ficam as linhas mais recentes).
pub const LOG_FILE: &str = "/downloads/wifi-conexao.txt";

pub fn save_log(log: &VecDeque<String>, title: &str) {
    let mut lines: Vec<&str> = Vec::new();
    let mut size = title.len() + 1;
    for l in log.iter().rev() {
        if size + l.len() + 1 > 1950 { break; }
        size += l.len() + 1;
        lines.push(l);
    }
    let mut text = String::with_capacity(size);
    text.push_str(title);
    text.push('\n');
    for l in lines.iter().rev() { text.push_str(l); text.push('\n'); }
    let _ = sys::mkdir("/downloads");
    let fd = sys::open(LOG_FILE, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { println!("[wifi] nao consegui gravar {} ({})", LOG_FILE, fd); return; }
    let _ = sys::write(fd as u64, text.as_bytes());
    sys::close(fd as u64);
}

/// Recursos do chip que sobrevivem a desligar/ligar o Wi-Fi (o kernel nao devolve DMA nem slots MMIO antes de o processo sair).
pub struct Chip { pub bdf: u16, base: u64, va: u64, pa: u32, len: usize, pub ids: CardIds }

impl Chip {
    /// Acha o QCA6174 (so leitura). `None` = nao ha chip (QEMU, outro aparelho).
    pub fn probe() -> Option<Chip> {
        let bdf = sys::pci_find(athcore::VENDOR, athcore::DEVICE, 0);
        if bdf < 0 { return None; }
        let bdf = bdf as u16;
        let sub = sys::pci_cfg(bdf, 0x2C) as u32;
        Some(Chip { bdf, base: 0, va: 0, pa: 0, len: 0, ids: CardIds { sub_vendor: sub as u16, sub_device: (sub >> 16) as u16 } })
    }

    fn resources(&mut self) -> Result<(), String> {
        if self.base == 0 {
            let b = sys::mmio_map(self.bdf, 0);
            if b < 0 { return Err(alloc::format!("mmio_map da BAR0 falhou ({})", b)); }
            self.base = b as u64;
        }
        if self.va == 0 {
            let mut last = 0;
            for pages in ARENA_PAGES {
                match sys::dma_alloc(pages) {
                    Ok((va, pa)) if pa + pages as u64 * 4096 <= 0x1_0000_0000 => { self.va = va; self.pa = pa as u32; self.len = pages as usize * 4096; break; }
                    Ok((_, pa)) => { println!("[wifi] arena acima de 4 GiB ({:#x}): o QCA6174 so enxerga 32 bits", pa); last = -12; }
                    Err(e) => last = e,
                }
            }
            if self.va == 0 { return Err(alloc::format!("sem memoria de DMA contigua abaixo de 4 GiB ({})", last)); }
        }
        Ok(())
    }

    fn hw(&self) -> AthHw {
        // SEGURANCA: `base` veio de mmio_map(bdf, 0); a BAR0 do QCA6174 tem 2 MiB (lista permitida do kernel).
        AthHw { regs: unsafe { sys::MmioRegion::new(self.base, athcore::BAR0_LEN) }, va: self.va, pa: self.pa, len: self.len, log: VecDeque::new() }
    }

    /// Liga: ASPM desligado, bus-master ligado, driver sobe (bloqueia alguns segundos). Em erro o chip volta ao reset sem bus-master.
    pub fn start(&mut self) -> Result<Box<Driver<AthHw>>, String> {
        self.resources()?;
        let a = sys::pci_aspm_off(self.bdf);
        if a < 0 { println!("[wifi] aviso: nao consegui desligar o ASPM ({}); seguindo", a); }
        let b = sys::pci_busmaster(self.bdf, true);
        if b < 0 { return Err(alloc::format!("o kernel recusou o bus-master ({})", b)); }
        let mut d = match Driver::new(self.hw(), self.ids) { Ok(d) => Box::new(d), Err(e) => { sys::pci_busmaster(self.bdf, false); return Err(e); } };
        // C25: economia do rádio ligada por padrão (como no Linux); para um roteador que se dê mal com ela, o arquivo
        // /downloads/sem-economia-wifi.txt a desliga
        d.power_save = sys::stat("/downloads/sem-economia-wifi.txt").is_err();
        match d.start() {
            Ok(()) => { save_log(&d.hw.log, "Fer — Wi-Fi ligado"); Ok(d) }
            Err(e) => { sys::pci_busmaster(self.bdf, false); save_log(&d.hw.log, &alloc::format!("Fer — Wi-Fi NAO ligou: {}", e)); Err(e) }
        }
    }

    pub fn stop(&self, d: &mut Driver<AthHw>) {
        d.stop();
        sys::pci_busmaster(self.bdf, false);
    }
}

/// O que a GUI precisa saber depois de cada passo.
pub struct Ctl {
    pub chip: Option<Chip>,
    pub failed: bool,
    pub ssid_pending: Vec<u8>,
    pub connected_ssid: String,
    pub out: VecDeque<(u16, Vec<u8>)>,
    pub last_state: Vec<u8>,
    /// Reconexão automática (`athcore::reconnect`): a rede em que o usuário entrou.
    pub auto: Option<Reconnect>,
}

impl Ctl {
    pub fn new() -> Ctl {
        let chip = Chip::probe();
        match &chip {
            Some(c) => println!("[wifi] QCA6174 em {:02x}:{:02x}.{} (subsistema {:04x}:{:04x}); desligado ate a GUI pedir", c.bdf >> 8, (c.bdf >> 3) & 31, c.bdf & 7, c.ids.sub_vendor, c.ids.sub_device),
            None => println!("[wifi] sem QCA6174"),
        }
        Ctl { chip, failed: false, ssid_pending: Vec::new(), connected_ssid: String::new(), out: VecDeque::new(), last_state: Vec::new(), auto: None }
    }

    /// O usuário pediu para entrar nesta rede: guarda para reconectar se cair.
    pub fn remember(&mut self, ssid: &[u8], pass: &[u8]) { self.auto = Some(Reconnect::new(ssid, pass)); }
    /// O usuário desconectou ou desligou o Wi-Fi: não reconecta mais.
    pub fn forget(&mut self) { self.auto = None; }
    /// Uma volta do laço: hora de reconectar?
    pub fn tick(&mut self, d: &mut Driver<AthHw>) { if let Some(a) = self.auto.as_mut() { a.tick(d, sys::time_ms()); } }
    /// Passa o aviso pela reconexão. `true` = ela tratou (já disse o que precisava).
    fn auto_notice(&mut self, n: &Notice, d: &mut Driver<AthHw>) -> bool {
        let Some(a) = self.auto.as_mut() else { return false };
        match a.on_notice(n, d, sys::time_ms()) {
            Outcome::Ignore => false,
            Outcome::Say(m) => { println!("[wifi] {}", m); self.say(&m); true }
            Outcome::GiveUp(m) => { self.forget(); self.say(&m); true }
        }
    }
    pub fn say(&mut self, text: &str) { self.out.push_back((pw::K_WIFI_MSG, pw::msg(text))); }

    pub fn state_of(&self, d: Option<&Driver<AthHw>>, ip: Option<[u8; 4]>) -> pw::State {
        let mut s = pw::State::default();
        s.state = match (&self.chip, d) {
            (None, _) => pw::S_NO_CHIP,
            (Some(_), None) => if self.failed { pw::S_FAILED } else { pw::S_OFF },
            (Some(_), Some(d)) => match d.state {
                State::Off => pw::S_OFF,
                State::Ready => if d.scanning() { pw::S_SCANNING } else { pw::S_READY },
                State::Connecting(_) => pw::S_CONNECTING,
                State::Connected => if ip.is_some() { pw::S_ONLINE } else { pw::S_LINK },
            },
        };
        if let Some(b) = d.and_then(|d| d.connected_bss()) {
            s.ssid = b.ssid_text();
            s.rssi = b.rssi.clamp(-128, 0) as i8;
            s.channel = b.channel;
        }
        if let Some(ip) = ip { s.ip = ip; }
        s
    }

    /// Manda o estado se mudou (ou se `force`).
    pub fn push_state(&mut self, d: Option<&Driver<AthHw>>, ip: Option<[u8; 4]>, force: bool) {
        let e = self.state_of(d, ip).encode();
        if force || e != self.last_state { self.last_state = e.clone(); self.out.push_back((pw::K_WIFI_STATE, e)); }
    }

    pub fn push_results(&mut self, d: &Driver<AthHw>) {
        let r = d.results();
        let n = r.len().min(24);
        for (i, b) in r.iter().take(n).enumerate() {
            let sec = match b.security { Security::Open => pw::SEC_OPEN, Security::Wpa2Psk { .. } => pw::SEC_WPA2, Security::Unsupported(_) => pw::SEC_UNSUPPORTED };
            let net = pw::Net { index: i as u8, total: n as u8, rssi: b.rssi.clamp(-128, 0) as i8, sec, channel: b.channel, ssid: b.ssid_text() };
            self.out.push_back((pw::K_WIFI_NET, net.encode()));
        }
        if n == 0 { self.out.push_back((pw::K_WIFI_NET, pw::Net { index: 0, total: 0, ..Default::default() }.encode())); }
    }

    /// Avisos do driver -> mensagens para a GUI. Devolve `Some(true)` = enlace subiu, `Some(false)` = caiu.
    pub fn notices(&mut self, d: &mut Driver<AthHw>) -> Option<bool> {
        let mut link = None;
        while let Some(n) = d.take_notice() {
            match n {
                Notice::ScanDone(k) => {
                    self.push_results(d);
                    if !self.auto_notice(&Notice::ScanDone(k), d) && k == 0 { self.say("Nenhuma rede encontrada"); }
                }
                Notice::Connected { ssid, bssid } => {
                    save_log(&d.hw.log, &alloc::format!("Fer — Wi-Fi conectado a {}", ssid));
                    let n = Notice::Connected { ssid: ssid.clone(), bssid };
                    if !self.auto_notice(&n, d) { self.say(&alloc::format!("Conectado a {}; pedindo endereço (DHCP)…", ssid)); }
                    self.connected_ssid = ssid;
                    link = Some(true);
                }
                Notice::Disconnected(why) => {
                    save_log(&d.hw.log, &alloc::format!("Fer — Wi-Fi desconectado: {}", why));
                    self.connected_ssid.clear();
                    link = Some(false);
                    if !self.auto_notice(&Notice::Disconnected(why.clone()), d) { self.say(&alloc::format!("Wi-Fi desconectado: {}", why)); }
                }
                Notice::ConnectFailed(why) => {
                    save_log(&d.hw.log, &alloc::format!("Fer — falha ao conectar: {}", why));
                    link = Some(false);
                    if !self.auto_notice(&Notice::ConnectFailed(why.clone()), d) { self.say(&alloc::format!("Falha: {}", why)); }
                }
            }
        }
        link
    }
}
