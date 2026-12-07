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
const CFG: &str = "/downloads/som.cfg";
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
}

impl Som {
    fn new() -> Som { Som { dev: None, drv: None, mix: Mix::new(), status: "som: ainda nao iniciado".into(), head: Vec::new(), last_jack: 0, saved: (0, 0), vol: 0.0, playing: false, ring: None, pcm: None, status_dirty: false } }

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
                self.status = format!("som: {}", drv.summary());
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
        if changed { self.saved = key; self.status = format!("som: {}", drv.summary()); }
        let clock = if drv.running && self.mix.music.has_source() && !self.mix.music.finished() {
            Some((self.mix.music.position_secs() - drv.queued_secs()).max(0.0))
        } else { None };
        let (running, underruns) = (drv.running, drv.underruns);
        if changed { self.status_dirty = true; }
        if let (Some(p), Some(c), Some(f), Some(u), Some(ah)) = (self.hdr32(H_POS), self.hdr32(H_CLOCK), self.hdr32(H_FLAGS), self.hdr32(H_UNDERRUNS), self.hdr32(H_AHEAD)) {
            p.store(self.mix.music.position_secs().to_bits(), Ordering::Relaxed);
            c.store(clock.map_or(u32::MAX, f32::to_bits), Ordering::Relaxed);
            f.store(1 | (running as u32) << 1 | (self.mix.music.has_source() as u32) << 2, Ordering::Relaxed);
            u.store(underruns, Ordering::Relaxed);
            ah.store(self.mix.music.buffered_secs().to_bits(), Ordering::Release);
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
                (0, 0)
            }
            OP_EOF => { self.drain_pcm(); if let Some(r) = &self.ring { r.borrow_mut().eof = true; } (0, 0) }
            OP_STOP => { self.ring = None; self.mix.set_music(None, 0.0); (0, 0) }
            OP_CTL => { self.vol = f32::from_bits(r.a as u32).clamp(0.0, 1.0); self.playing = r.b != 0; (0, 0) }
            OP_SOUND => { if self.drv.is_some() { if let Some(w) = sound(r.a as usize) { self.mix.play(w); } } (0, 0) }
            _ => (-38, 0),
        }
    }
}

fn main() -> u8 {
    let mut srv = Server::new();
    let mut som = Som::new();
    let t0 = sys::time_ms();
    while !srv.has_area() && sys::time_ms().saturating_sub(t0) < 2000 { srv.poll(&mut som); sys::sleep_ms(1); }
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
    loop {
        next += PERIOD_US;
        srv.poll(&mut som);
        let t0 = kk::system_time();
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
        if idle { next = next.max(t1 + 20_000); }
        if next < t1 { next = t1 + PERIOD_US; }
        kk::snooze_until(next);
    }
}
