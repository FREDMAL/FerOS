//! **Som em processo próprio** (C22). Até a C21 o driver Intel HD Audio (`hdacore`), o mixer e os sons do sistema
//! rodavam DENTRO da interface (com uma thread de tempo real lá dentro): um codec que não respondesse ou um defeito no
//! driver parava ou derrubava a tela. Agora rodam aqui, numa thread de prioridade de tempo real (120, como a do BeOS).
//!
//! A interface manda comandos (som do sistema, volume, tocar/pausar) e o fluxo da música (PCM já decodificado) por um
//! anel numa área compartilhada; daqui volta a posição e o relógio do áudio (o que já saiu pelo alto-falante), que o
//! app Música e o vídeo seguem. Se este processo cair, a interface continua e o supervisor dela o recria; a música
//! volta de onde estava.
//!
//! Privilégios: `CAP_PCI | CAP_DMA` (só o controlador HD Audio da lista do kernel), `CAP_FS` (`/downloads/som.txt`) e
//! `CAP_IPC`. Sem tela, sem disco.
#![no_std]
#![no_main]
#![allow(dead_code)]
extern crate alloc;

mod arq;

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use fer_mediagraph::priority::{suggest_thread_priority, Purpose};
use fer_rt::kernel_kit::{self as kk, Area, TimeSource, DRIFT_ONE};
use fer_rt::svc::{Handler, Server};
use fer_rt::svc_protocol::{audio::*, Req};
use fer_rt::{println, sys};
use hdacore::driver::Driver;
use hdacore::hw::{self, Hw};
use hdacore::mix::Mix;
use hdacore::player::{Ring, SharedRing};
use hdacore::wav::{self, Wav};

fer_rt::entry!(main);

macro_rules! pack {
    ($($n:literal),* $(,)?) => {
        fn sound_bytes(stem: &str) -> &'static [u8] {
            match stem { $($n => include_bytes!(concat!("../../../../apps/shell/assets/sons/classico/", $n, ".wav")) as &[u8],)* _ => &[] }
        }
    };
}
pack!("click", "toggle_on", "toggle_off", "unlock", "lock", "whoosh", "notify", "volume", "error", "close_all", "connected", "test", "boot", "wifi_off", "device_on", "device_off", "battery_low", "charging", "reminder", "mail", "message");

fn sound(i: usize) -> Option<Wav<'static>> { SOUNDS.get(i).and_then(|s| wav::parse(sound_bytes(s)).ok()) }

const LOG: &str = "/downloads/som.txt";
const CFG: &str = fer_rt::paths::SOM;
const MARK: &str = "(iniciando o driver de som";
const PERIOD_US: u64 = 5_000;

struct Dev { mmio: sys::MmioRegion, dma: u64, phys: u64 }

impl Hw for Dev {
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
    fn dma_phys(&self) -> u64 { self.phys }
    fn dma_len(&self) -> usize { hw::DMA_TOTAL }
    fn dma_rd32(&self, off: usize) -> u32 { if off + 4 > hw::DMA_TOTAL { return 0; } unsafe { core::ptr::read_volatile((self.dma + off as u64) as *const u32) } }
    fn dma_wr32(&mut self, off: usize, v: u32) { if off + 4 <= hw::DMA_TOTAL { unsafe { core::ptr::write_volatile((self.dma + off as u64) as *mut u32, v) } } }
    fn dma_wr(&mut self, off: usize, b: &[u8]) {
        if off.checked_add(b.len()).is_some_and(|e| e <= hw::DMA_TOTAL) { unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), (self.dma + off as u64) as *mut u8, b.len()) } }
    }
}

struct Som {
    dev: Option<Dev>,
    drv: Option<Driver>,
    mix: Mix,
    status: String,
    head: Vec<String>,
    last_jack: u64,
    saved: (u32, u32),
    vol: f32,
    playing: bool,
    /// o fluxo da música: o anel daqui (o `Mix` lê dele) e a área de onde a interface o enche
    ring: Option<SharedRing>,
    pcm: Option<Area>,
    /// o estado mudou: grava `/downloads/som.txt` fora da volta de tempo real (no máximo a cada 2 s)
    status_dirty: bool,
    /// C22.9: o que o ajuste de snoop/TCSEL encontrou (vai no `som.txt` e na linha de estado)
    snoop: String,
    /// C22.9: ritmo desde o começo do fluxo: pior atraso de uma volta (µs) e menor folga do DMA (µs)
    late_max_us: u64,
    low_ahead_us: u64,
    /// C30: banco de sons do app `.fer` da frente (jogo): a área mapeada (só leitura) e os WAVs dentro dela. O banco
    /// anterior fica mapeado mais 3 s (o driver pode estar refazendo um trecho com um som dele).
    bank: Option<(Area, Vec<Wav<'static>>)>,
    retired: Vec<(Area, u64)>,
}

/// C30: `G8BK`, número de sons (u32 LE), (deslocamento, tamanho) de cada um e os WAVs.
fn parse_bank(b: &'static [u8]) -> Option<Vec<Wav<'static>>> {
    if b.len() < 8 || &b[..4] != b"G8BK" { return None; }
    let n = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
    if n == 0 || n > 64 || b.len() < 8 + n * 8 { return None; }
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let o = 8 + i * 8;
        let off = u32::from_le_bytes(b[o..o + 4].try_into().ok()?) as usize;
        let len = u32::from_le_bytes(b[o + 4..o + 8].try_into().ok()?) as usize;
        v.push(wav::parse(b.get(off..off.checked_add(len)?)?).ok()?);
    }
    Some(v)
}

impl Som {
    fn new() -> Som { Som { dev: None, drv: None, mix: Mix::new(), status: "som: ainda nao iniciado".into(), head: Vec::new(), last_jack: 0, saved: (0, 0), vol: 0.0, playing: false, ring: None, pcm: None, status_dirty: false, snoop: String::new(), late_max_us: 0, low_ahead_us: u64::MAX, bank: None, retired: Vec::new() } }

    fn save(&self) {
        let mut t = String::new();
        for l in &self.head { t.push_str(l); t.push('\n'); }
        if let Some(d) = &self.drv {
            for l in &d.log { t.push_str(l); t.push('\n'); }
            t.push_str("--- arvore do codec ---\n");
            for l in &d.codec.lines { t.push_str(l); t.push('\n'); }
            t.push_str("--- estado ---\n");
            t.push_str(&d.summary());
            t.push('\n');
        }
        t.push_str("C22: driver de som em processo proprio (audio-svc)\n");
        for l in hdacore::roadmap() { t.push_str(&l); t.push('\n'); }
        arq::save_text(LOG, &t);
    }
    fn fail(&mut self, msg: String) -> String {
        self.head.push(format!("resultado: {}", msg));
        self.status = format!("som: {}", msg);
        self.save();
        self.status.clone()
    }

    fn start(&mut self) -> String {
        if arq::load_text(LOG).is_some_and(|t| t.starts_with(MARK)) {
            self.status = "som: pulado (a partida anterior travou; apague /downloads/som.txt para tentar de novo)".into();
            arq::save_text(LOG, &format!("{}\npulado: a partida anterior travou; apague este arquivo para tentar de novo\n", MARK));
            return self.status.clone();
        }
        self.head.push(format!("Fer {} — driver de som (Intel HD Audio, saida; baseado em hdacore), em processo proprio", env!("CARGO_PKG_VERSION")));
        let need = fer_rt::abi::CAP_PCI | fer_rt::abi::CAP_DMA;
        if sys::caps() & need != need { return self.fail("sem CAP_PCI/CAP_DMA".into()); }
        let mut found = None;
        for &(v, d, name) in &hdacore::IDS {
            if d == 0x9D70 { continue; } // DSP SST (classe 0401): o driver HDA nao serve
            let b = sys::pci_find(v, d, 0);
            if b >= 0 { found = Some((b as u16, v, d, name)); break; }
        }
        let Some((bdf, v, d, name)) = found else { return self.fail("nenhum controlador HD Audio (9D71/2668/293E) encontrado; no Surface Go 1 o audio pode estar so no DSP SST 9D70".into()) };
        let cls = sys::pci_cfg(bdf, 8) as u32;
        self.head.push(format!("{} — PCI {:02x}:{:02x}.{} id {:04x}:{:04x} classe {:04x}", name, bdf >> 8, (bdf >> 3) & 31, bdf & 7, v, d, cls >> 16));
        // a marca fica no arquivo ate o fim da inicializacao: se travar aqui, a proxima partida pula o driver
        arq::save_text(LOG, &format!("{} — se este texto nao mudar, a inicializacao travou)\n{}\n", MARK, self.head.join("\n")));
        let prev = sys::pci_wake(bdf);
        self.head.push(format!("pci_wake -> {}", prev));
        // C22.9: TCSEL 2:0 e "no snoop" zerados (Linux `azx_init_pci`): sem isso o controlador pode ler o som direto da
        // RAM enquanto o mais novo ainda está no cache do processador -> estalos, "CD riscado"
        let sn = sys::pci_hda_snoop(bdf);
        self.snoop = if sn < 0 { format!("snoop: nao ajustado (errno {})", -sn) } else {
            let (t, d) = (sn & 0xFF, (sn >> 8) & 0xFFFF);
            format!("snoop: TCSEL {:#x}{} · DEVC {:#06x}{}", t, if t & 7 != 0 { " -> 0" } else { "" }, d, if d & 0x800 != 0 { " (no snoop desligado agora)" } else { " (ja com snoop)" })
        };
        self.head.push(self.snoop.clone());
        sys::sleep_ms(15);
        let va = sys::mmio_map(bdf, 0);
        if va < 0 { return self.fail(format!("mmio_map da BAR0 falhou (errno {})", -va)); }
        let mmio = unsafe { sys::MmioRegion::new(va as u64, hdacore::BAR0_LEN) };
        if sys::pci_busmaster(bdf, true) < 0 { return self.fail("pci_busmaster recusado".into()); }
        let (dva, phys) = match sys::dma_alloc(hw::DMA_PAGES) { Ok(x) => x, Err(e) => { sys::pci_busmaster(bdf, false); return self.fail(format!("dma_alloc de {} paginas falhou (errno {})", hw::DMA_PAGES, -e)); } };
        let mut dev = Dev { mmio, dma: dva, phys };
        match Driver::init(&mut dev) {
            Ok(mut drv) => {
                if let Some(cfg) = arq::load_text(CFG) {
                    for line in cfg.lines() {
                        if let Some(h) = line.trim().strip_prefix("gpio=") {
                            if let Ok(m) = u32::from_str_radix(h.trim().trim_start_matches("0x"), 16) {
                                let Driver { link, codec, .. } = &mut drv;
                                codec.set_gpio(&mut dev, link, m);
                            }
                        }
                    }
                }
                self.status = format!("som: {}; {}", drv.summary(), self.snoop);
                self.head.push("resultado: driver iniciado; sons do sistema e musica saem por aqui".into());
                self.drv = Some(drv);
                self.dev = Some(dev);
                self.save();
            }
            Err(e) => {
                sys::pci_busmaster(bdf, false);
                self.head.extend(e.log.iter().cloned());
                return self.fail(e.msg);
            }
        }
        self.status.clone()
    }

    fn hdr(&self, off: usize) -> Option<&'static AtomicU64> {
        // SEGURANCA: a área do fluxo tem PCM_PAGES páginas mapeadas; os campos do cabeçalho são alinhados a 8
        self.pcm.as_ref().map(|a| unsafe { &*(a.address().add(off) as *const AtomicU64) })
    }
    fn hdr32(&self, off: usize) -> Option<&'static AtomicU32> {
        self.pcm.as_ref().map(|a| unsafe { &*(a.address().add(off) as *const AtomicU32) })
    }

    /// Tira do anel compartilhado o que a interface já escreveu e põe no anel do `Mix`.
    fn drain_pcm(&mut self) {
        let (Some(w), Some(r), Some(ring), Some(a)) = (self.hdr(H_W), self.hdr(H_R), self.ring.as_ref(), self.pcm.as_ref()) else { return };
        let (wv, mut rv) = (w.load(Ordering::Acquire), r.load(Ordering::Relaxed));
        if wv <= rv { return; }
        // SEGURANCA: o anel começa em RING_OFF e tem RING_FRAMES quadros estéreo i16
        let base = unsafe { a.address().add(RING_OFF) as *const i16 };
        let mut tmp = [0i16; 2048];
        while rv < wv {
            let at = (rv % RING_FRAMES as u64) as usize;
            let n = ((wv - rv) as usize).min(RING_FRAMES - at).min(tmp.len() / 2);
            for k in 0..n * 2 { tmp[k] = unsafe { core::ptr::read_volatile(base.add(at * 2 + k)) }; }
            ring.borrow_mut().push(&tmp[..n * 2]);
            rv += n as u64;
        }
        r.store(rv, Ordering::Release);
    }

    /// Uma volta de tempo real: o mixer para o anel do DMA. Devolve o relógio do áudio.
    fn tick(&mut self) -> Option<f32> {
        self.drain_pcm();
        let (Some(dev), Some(drv)) = (self.dev.as_mut(), self.drv.as_mut()) else { return None };
        let now = sys::time_ms();
        drv.feed(dev, &mut self.mix, self.vol, self.playing, now);
        if now.saturating_sub(self.last_jack) >= 1500 { self.last_jack = now; drv.poll_jack(dev); }
        let key = (drv.starts.min(1), drv.underruns.min(8));
        let changed = key != self.saved;
        if changed { self.saved = key; self.status = format!("som: {}; {}", drv.summary(), self.snoop); }
        if let Some(a) = drv.take_low_ahead() { self.low_ahead_us = self.low_ahead_us.min(a); }
        let clock = if drv.running && self.mix.music.has_source() && !self.mix.music.finished() {
            Some((self.mix.music.position_secs() - drv.queued_secs()).max(0.0))
        } else { None };
        let clock_at = kk::system_time(); // C22.9: o instante em que o relógio vale isto
        let (running, underruns) = (drv.running, drv.underruns);
        if changed { self.status_dirty = true; }
        if let (Some(p), Some(c), Some(f), Some(u), Some(ah)) = (self.hdr32(H_POS), self.hdr32(H_CLOCK), self.hdr32(H_FLAGS), self.hdr32(H_UNDERRUNS), self.hdr32(H_AHEAD)) {
            p.store(self.mix.music.position_secs().to_bits(), Ordering::Relaxed);
            // C22.9: relógio e instante como um par (sequência ímpar = escrevendo)
            let (seq, at) = (self.hdr32(H_CLOCK_SEQ), self.hdr(H_CLOCK_AT));
            if let Some(q) = seq { q.fetch_add(1, Ordering::AcqRel); }
            c.store(clock.map_or(u32::MAX, f32::to_bits), Ordering::Relaxed);
            if let Some(a) = at { a.store(clock_at, Ordering::Relaxed); }
            if let Some(q) = seq { q.fetch_add(1, Ordering::Release); }
            f.store(1 | (running as u32) << 1 | (self.mix.music.has_source() as u32) << 2, Ordering::Relaxed);
            u.store(underruns, Ordering::Relaxed);
            ah.store(self.mix.music.buffered_secs().to_bits(), Ordering::Release);
            if let (Some(st), Some(lm), Some(la)) = (self.hdr32(H_STARVE), self.hdr32(H_LATE_MAX), self.hdr32(H_LOW_AHEAD)) {
                st.store(self.ring.as_ref().map_or(0, |r| r.borrow().underruns), Ordering::Relaxed);
                lm.store(self.late_max_us.min(u32::MAX as u64) as u32, Ordering::Relaxed);
                la.store(self.low_ahead_us.min(u32::MAX as u64) as u32, Ordering::Relaxed);
            }
        }
        clock
    }
}

impl Handler for Som {
    fn request(&mut self, r: Req, _area: &mut [u8]) -> (i64, u32) {
        match r.op {
            OP_PCM_AREA => match Area::clone_from("fer:som:fluxo", r.a as i32, kk::B_READ_AREA | kk::B_WRITE_AREA) {
                Ok(a) => { self.pcm = Some(a); (0, 0) }
                Err(e) => { println!("[audio-svc] area do fluxo recusada: {:?}", e); (-1, 0) }
            },
            OP_STREAM => {
                let (rate, start) = (r.a as u32, f32::from_bits(r.b as u32));
                let ring: SharedRing = Rc::new(RefCell::new(Ring::new(rate.max(1), start)));
                if let (Some(w), Some(rr)) = (self.hdr(H_W), self.hdr(H_R)) { rr.store(0, Ordering::Relaxed); w.store(0, Ordering::Relaxed); }
                self.mix.set_music_stream(ring.clone(), start);
                self.ring = Some(ring);
                self.late_max_us = 0;
                self.low_ahead_us = u64::MAX;
                (0, 0)
            }
            OP_EOF => { self.drain_pcm(); if let Some(r) = &self.ring { r.borrow_mut().eof = true; } (0, 0) }
            // C22.9: parar corta na hora (o que já estava escrito à frente no DMA é refeito sem a música)
            OP_STOP => { self.ring = None; self.mix.set_music(None, 0.0); self.mix.cut_now(); (0, 0) }
            OP_CTL => {
                let v = f32::from_bits(r.a as u32);
                self.vol = if v.is_finite() { v.clamp(0.0, hdacore::mix::BAR_MAX) } else { 0.0 };
                let playing = r.b & 1 != 0;
                self.mix.set_enhanced(r.b & 2 != 0); // C27.5
                if self.playing && !playing { self.mix.cut_now(); } // pausa: corta na hora, como a imagem
                self.playing = playing;
                (0, 0)
            }
            OP_SOUND => { if self.drv.is_some() { if let Some(w) = sound(r.a as usize) { self.mix.play(w); } } (0, 0) }
            OP_BANK => match Area::clone_from("fer:som:banco", r.a as i32, kk::B_READ_AREA) {
                Ok(a) => {
                    // SEGURANCA: a área fica mapeada enquanto os WAVs existirem (ela só sai em `retired`, 3 s depois de
                    // trocada, quando nenhuma voz a usa mais: as vozes do banco antigo param aqui embaixo)
                    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(a.address() as *const u8, a.len()) };
                    match parse_bank(bytes) {
                        Some(w) => {
                            self.mix.stop_tag(0, false);
                            if let Some((old, _)) = self.bank.take() { self.retired.push((old, sys::time_ms() + 3000)); }
                            println!("[audio-svc] banco de sons de app: {} sons ({} KiB)", w.len(), a.len() / 1024);
                            self.bank = Some((a, w));
                            (0, 0)
                        }
                        None => { println!("[audio-svc] banco de sons invalido"); (-22, 0) }
                    }
                }
                Err(e) => { println!("[audio-svc] area do banco recusada: {:?}", e); (-1, 0) }
            },
            OP_BANK_SOUND => {
                let (slot, op) = ((r.a & 0xFF) as usize, ((r.a >> 8) & 0xFF) as u8);
                let g = f32::from_bits(r.b as u32);
                match op {
                    0 | 1 => if self.drv.is_some() { if let Some(w) = self.bank.as_ref().and_then(|b| b.1.get(slot)) { self.mix.play_ex(w.clone(), g, op == 1, slot as u8 + 1); } },
                    2 => self.mix.stop_tag(slot as u8 + 1, true),
                    _ => self.mix.stop_tag(0, false),
                }
                (0, 0)
            }
            _ => (-38, 0),
        }
    }
}

fn main() -> u8 {
    let mut srv = Server::new();
    let mut som = Som::new();
    let t0 = sys::time_ms();
    while !srv.has_area() && sys::time_ms().saturating_sub(t0) < 2000 { srv.poll(&mut som); srv.wait(5); }
    let status = som.start();
    println!("[audio-svc] som em processo proprio (C22): {} ({} ms)", status, sys::time_ms().saturating_sub(t0));
    srv.hello(&status);
    if som.drv.is_some() { if let Some(w) = sound(12) { som.mix.play(w); } } // abertura do sistema ("boot")
    let prio = suggest_thread_priority(Purpose::AudioPlayback);
    match kk::set_thread_priority(0, prio) {
        Ok(_) => println!("[audio-svc] saida de audio na prioridade {} (tempo real)", prio),
        Err(e) => println!("[audio-svc] prioridade {} recusada ({:?})", prio, e),
    }
    // C22.3: no processador reservado aos drivers (a interface desenha nos outros e nunca é interrompida por este)
    if let Some(m) = fer_rt::kernel_kit::driver_cpu_mask() {
        if fer_rt::kernel_kit::set_thread_affinity(0, m).is_ok() { println!("[audio-svc] no processador {:#x} (o dos drivers)", m); }
    }
    let ts = TimeSource::create("fer:audio").ok();
    let mut was_running = false;
    let mut next = kk::system_time();
    let mut trim_at = 0u64;
    let mut late_said = 0u64;
    loop {
        next += PERIOD_US;
        srv.poll(&mut som);
        if !som.retired.is_empty() { let now = sys::time_ms(); som.retired.retain(|(_, t)| *t > now); }
        let t0 = kk::system_time();
        // C22.9: quanto esta volta acordou depois do combinado (só com som tocando: parado a volta é de 20 ms)
        if som.drv.as_ref().is_some_and(|d| d.running) {
            let late = t0.saturating_sub(next - PERIOD_US);
            som.late_max_us = som.late_max_us.max(late);
            // no serial, no máximo uma linha a cada 5 s: volta que passou de 40 ms (a folga do DMA é 120 ms)
            if late > 40_000 && t0.saturating_sub(late_said) > 5_000_000 { late_said = t0; println!("[audio-svc] volta atrasada {} ms (folga do DMA {} ms)", late / 1000, hdacore::driver::AHEAD * 1000 / hdacore::driver::OUT_BYTES_PER_SEC as u64); }
        }
        let clock = som.tick();
        if let Some(ts) = &ts {
            match clock {
                Some(t) => { let _ = ts.publish((t as f64 * 1e6) as i64, t0, DRIFT_ONE, true); was_running = true; }
                None if was_running => { if let Ok(p) = ts.now() { let _ = ts.publish(p, t0, DRIFT_ONE, false); } was_running = false; }
                None => {}
            }
        }
        let now = sys::time_ms();
        if now >= trim_at {
            trim_at = now + 500;
            som.mix.music.trim_history();
            if som.status_dirty && now % 2000 < 500 { som.status_dirty = false; som.save(); }
        }
        let t1 = kk::system_time();
        // C22.1: sem nada tocando (DMA parado, sem sons, sem música) a volta é de 20 ms, não de 5: o processador
        // descansa. Um som pedido começa no máximo 20 ms depois.
        let idle = !som.drv.as_ref().is_some_and(|d| d.running) && som.mix.voices() == 0 && !som.mix.music.has_source();
        // C25: parado e com a tela apagada, 100 ms (ninguém toca na tela; um aviso sonoro espera no máximo isso).
        // Tocando música com a tela apagada, o ritmo de 5 ms continua: é o custo da música, não desperdício
        // C26: no sono profundo (que só começa sem nada tocando), 1 s
        if idle { next = next.max(t1 + sys::pace(20, 100, 1000) * 1000); }
        if next < t1 { next = t1 + PERIOD_US; }
        // C27: parado, dorme na própria ida: um som pedido (o clique de um botão) acorda o serviço na hora, em vez de
        // esperar o fim dos 20 ms (ou de 1 s no sono profundo). Tocando, o ritmo de 5 ms segue preso ao relógio
        if idle {
            let us = next.saturating_sub(t1);
            if srv.wait(us.div_ceil(1000)) { next = kk::system_time(); }
        } else {
            kk::snooze_until(next);
        }
    }
}
