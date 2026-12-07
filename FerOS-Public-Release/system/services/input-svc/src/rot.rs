//! **Rotação automática** (C3.182): o acelerômetro do Surface Go 1 pelo Intel ISH (PCI 8086:9D35). A lógica inteira
//! (IPC, ISHTP, cliente HID, sensor, orientação) mora no `sensorcore` e é testada no host contra um firmware
//! simulado; aqui fica só o que toca o aparelho: achar o ISH, tirá-lo de D3, mapear a BAR0 e chamar o driver a cada
//! volta do laço da GUI (sem interrupção: a campainha é consultada, ~1 µs por leitura).
//!
//! * `/downloads/rotacao.cfg`: `auto=0` trava a rotação (o botão "Rotação" do painel grava isto), `sensor=0` nem liga
//!   o driver, `eixos=-y,x` corrige um sensor montado de outro jeito (padrão `x,y`).
//! * `/downloads/sensor-diag.txt`: o que o driver fez (partida do firmware, clientes, dispositivos HID, propriedade do
//!   acelerômetro), a última gravidade lida, o ângulo e a orientação. É o que mandar se a rotação não funcionar.
use alloc::format;
use alloc::string::String;
use fer_rt::sys;
use sensorcore::ish::{self, Ish, Phase, Regs};
use sensorcore::orient::{AxisMap, Orient};

pub const CFG: &str = "/downloads/rotacao.cfg";
const DIAG: &str = "/downloads/sensor-diag.txt";
const ISH_DEVICE: u16 = 0x9D35;
const ISH_BAR_LEN: usize = 0x400;

struct Mmio(sys::MmioRegion);
impl Regs for Mmio {
    fn rd(&mut self, off: u32) -> u32 { self.0.read32(off as usize).unwrap_or(0xFFFF_FFFF) }
    fn wr(&mut self, off: u32, v: u32) { self.0.write32(off as usize, v); }
}

pub struct Rotacao {
    dev: Option<(Ish, Mmio)>,
    orient: Orient,
    /// Por que o driver não está rodando (vazio = rodando).
    why: String,
    pci: String,
    last_diag: u64,
    last_samples: u32,
    last_phase: Option<Phase>,
    changes: u32,
}

fn cfg_get(key: &str) -> Option<String> {
    crate::arq::load_text(CFG)?.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().into()))
}

/// Grava `chave=valor` em `/downloads/rotacao.cfg` preservando as outras linhas.
pub fn cfg_set(key: &str, val: &str) {
    let old = crate::arq::load_text(CFG).unwrap_or_default();
    let mut out = String::new();
    for l in old.lines() {
        let k = l.trim().split('=').next().unwrap_or("");
        if !l.trim().is_empty() && k != key { out.push_str(l.trim()); out.push('\n'); }
    }
    out.push_str(&format!("{}={}\n", key, val));
    crate::arq::save_text(CFG, &out);
}

impl Rotacao {
    /// Acha e mapeia o ISH. Nada aqui espera o firmware: a partida corre aos poucos em `poll`.
    pub fn init() -> Rotacao {
        let map = cfg_get("eixos").and_then(|e| AxisMap::parse(&e)).unwrap_or_default();
        let mut r = Rotacao { dev: None, orient: Orient::new(map), why: String::new(), pci: String::new(), last_diag: 0, last_samples: 0, last_phase: None, changes: 0 };
        // trava gravada pelo botão do painel (sem marcar como mudança: não regrava o arquivo)
        if cfg_get("sensor").as_deref() == Some("0") { r.why = "desligado em /downloads/rotacao.cfg (sensor=0)".into(); r.save_diag(sys::time_ms()); return r; }
        if sys::caps() & fer_rt::abi::CAP_PCI == 0 { r.why = "sem CAP_PCI".into(); r.save_diag(sys::time_ms()); return r; }
        let bdf = sys::pci_find(0x8086, ISH_DEVICE, 0);
        if bdf < 0 { r.why = format!("Intel ISH (8086:{:04X}) nao encontrado (errno {}): este aparelho nao tem o sensor por ISH", ISH_DEVICE, -bdf); r.save_diag(sys::time_ms()); return r; }
        let bdf = bdf as u16;
        let c = |o: u16| sys::pci_cfg(bdf, o) as u32;
        r.pci = format!("PCI {:02x}:{:02x}.{} id {:08x} cmd/status {:08x} classe {:08x} BAR0 {:08x}:{:08x} subsis {:08x}", bdf >> 8, (bdf >> 3) & 31, bdf & 7, c(0), c(4), c(8), c(0x14), c(0x10), c(0x2C));
        let w = sys::pci_wake(bdf);
        r.pci.push_str(&format!("\npci_wake -> {}", if w < 0 { format!("erro {}", -w) } else if w >= 0x100 { "sem capacidade PM".into() } else { format!("estava em D{}", w) }));
        sys::sleep_ms(10);
        let va = sys::mmio_map(bdf, 0);
        if va < 0 {
            r.why = format!("mmio_map da BAR0 do ISH falhou (errno {}{})", -va, if va == -12 { ": as 8 janelas de MMIO da GUI ja estao em uso" } else { "" });
            r.save_diag(sys::time_ms());
            return r;
        }
        // SEGURANCA: o kernel mapeou a BAR0 do ISH (pelo menos 4 KiB) em `va`; os registradores usados vao ate 0x3FF.
        let mut m = Mmio(unsafe { sys::MmioRegion::new(va as u64, ISH_BAR_LEN) });
        let fw = m.rd(ish::FWSTS);
        if fw == 0xFFFF_FFFF { r.why = "o ISH nao responde (registradores leem tudo 1: desligado/D3)".into(); r.save_diag(sys::time_ms()); return r; }
        r.pci.push_str(&format!("\nFWSTS na partida {:#010x}, HOST_COMM {:#010x}", fw, m.rd(ish::HOST_COMM)));
        fer_rt::println!("[fer] rotacao: Intel ISH em {:02x}:{:02x}.{}; ligando o acelerometro", bdf >> 8, (bdf >> 3) & 31, bdf & 7);
        r.dev = Some((Ish::new(), m));
        r
    }

    /// Uma volta do laço: driver, orientação e diagnóstico.
    /// Uma volta: `Some(tem_leituras)` quando isso muda; a rotação nova (0..3) vai em `rot`.
    pub fn poll(&mut self, now: u64, has: &mut Option<bool>, rot_out: &mut Option<u8>) {
        let Some((d, m)) = self.dev.as_mut() else { return };
        d.poll(m, now);
        if self.last_phase.as_ref() != Some(&d.phase) {
            self.last_phase = Some(d.phase.clone());
            if let Phase::Failed(w) = &d.phase { fer_rt::println!("[fer] rotacao: o driver do ISH desistiu: {}", w); }
            self.last_diag = 0; // fase nova: diagnóstico na hora
        }
        let hid = &d.hid;
        // o sensor só "existe" para o shell quando a gravidade chega de verdade
        *has = Some(hid.samples > 0);
        if hid.samples != self.last_samples {
            self.last_samples = hid.samples;
            if let Some(s) = hid.sample {
                if let Some(rot) = self.orient.feed(s.x, s.y, s.z, now) {
                    self.changes += 1;
                    fer_rt::println!("[fer] rotacao: sensor -> {} graus (angulo {:.0}, gravidade {:.2} {:.2} {:.2})", rot as u32 * 90, self.orient.angle, s.x, s.y, s.z);
                    *rot_out = Some(rot as u8);
                }
            }
        }
        if now.saturating_sub(self.last_diag) >= 3000 { self.save_diag(now); }
    }

    fn save_diag(&mut self, now: u64) {
        self.last_diag = now;
        let mut t = format!("Fer {} - sensor de rotacao (Intel ISH, acelerometro) ({} ms)\n", env!("CARGO_PKG_VERSION"), now);
        if !self.pci.is_empty() { t.push_str(&self.pci); t.push('\n'); }
        match self.dev.as_ref() {
            None => t.push_str(&format!("driver: NAO RODANDO - {}\n", self.why)),
            Some((d, _)) => {
                let h = &d.hid;
                t.push_str(&format!("fase: {:?}\nFWSTS {:#010x}\nIPC: {} recebidas, {} enviadas, {} invalidas, {} reset(s); creditos recebidos {} dados {}\n",
                    d.phase, d.fwsts, d.stats.rx, d.stats.tx, d.stats.bad, d.stats.resets, d.stats.credits_in, d.stats.credits_out));
                t.push_str(&format!("HID: estado {:?}, {} dispositivo(s), relatorios do acelerometro {} (outros {}, invalidos {}){}\n",
                    h.state, h.devices.len(), h.samples, h.reports_other, h.bad, if h.polling { ", pedindo a cada 250 ms (o firmware nao publica sozinho)" } else { "" }));
                match h.sample {
                    Some(s) => t.push_str(&format!("gravidade (x, y, z): {:+.3} {:+.3} {:+.3} (ha {} ms)\nangulo {:+.0} graus, inclinacao da tela {:.2}{}\n",
                        s.x, s.y, s.z, now.saturating_sub(s.at), self.orient.angle, self.orient.tilt, if self.orient.flat { " (DEITADO: a orientacao nao muda)" } else { "" })),
                    None => t.push_str("gravidade: nenhuma leitura ainda\n"),
                }
                t.push_str(&format!("orientacao: {} ({} troca(s)); eixos {} (eixos= em /downloads/rotacao.cfg corrige)\n",
                    self.orient.current.map_or("nenhuma ainda".into(), |r| format!("{} graus", r as u32 * 90)), self.changes, self.orient.map.text()));
                if !h.accel_desc.is_empty() {
                    t.push_str("descritor do acelerometro:\n");
                    for (i, ch) in h.accel_desc.chunks(32).enumerate() {
                        let hex: alloc::vec::Vec<String> = ch.iter().map(|b| format!("{:02x}", b)).collect();
                        t.push_str(&format!("  [{:04}] {}\n", i * 32, hex.join(" ")));
                    }
                }
                t.push_str("eventos:\n");
                for l in &d.log { t.push_str("  "); t.push_str(l); t.push('\n'); }
            }
        }
        crate::arq::save_text(DIAG, &t);
    }
}
