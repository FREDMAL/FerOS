//! MOTOR ACPI para os botoes fisicos: roda o AML do firmware sobre hardware REAL (via o trait `Hw`, que no sistema e uma ponte para os
//! syscalls filtrados do kernel) e converte o que o firmware avisa (GPE, consultas do EC, `Notify`) em eventos de botao.
//!
//! Tres caminhos independentes, para que algo seja aprendido mesmo se um falhar:
//!  1. ACPI "de verdade": `\_PIC`/`\_SB._INI`, EC `_REG(3,1)`, HIDD (intel-hid) habilitado, GPE0 (`_Lxx`/`_Exx`), fila de eventos do EC (`_Qxx`), `Notify`.
//!  2. Botao de energia de recurso fixo (PM1_STS).
//!  3. DETECTOR PASSIVO de GPIO: le o nivel de todos os pinos das comunidades GPIO e REGISTRA qualquer mudanca (nao depende do AML).
//! NAO verificado em hardware real: o mapeamento codigo->botao do intel-hid e de memoria.
use crate::*;
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

/// Acesso (filtrado pelo kernel) ao hardware. `None` = recusado/indisponivel.
pub trait Hw {
    fn io(&mut self, port: u16, width: u8, write: Option<u32>) -> Option<u32>;
    /// Memoria fisica / MMIO. Leitura de memoria ACPI e dos GPIO; escrita so nos registradores de interrupcao dos GPIO.
    fn mem(&mut self, addr: u64, bits: u32, write: Option<u64>) -> Option<u64>;
    fn now_ms(&mut self) -> u64;
    /// Chamado a cada linha de log da inicializacao (para gravar progresso: se o aparelho travar, a ultima linha mostra onde).
    fn progress(&mut self, _lines: &[String]) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn { Power, VolUp, VolDown, Other(u64) }

const EC_DATA: u16 = 0x62;
const EC_CMD: u16 = 0x66;
pub const GPIO_COMMS: [(char, u64); 3] = [('F', 0xFDAF_0000), ('E', 0xFDAE_0000), ('C', 0xFDAC_0000)];
const MAX_PADS: u64 = 160;

pub struct EcHost<H: Hw> {
    pub hw: H,
    overlay: BTreeMap<(u8, u64), u64>,
    pub notifies: Vec<(String, u64)>,
    pub denied: Vec<String>,
    pub ec_ok: bool,
    ec_fail: u32,
    pub osi_year: u32,
    pub accesses: u32,
    /// Diagnostico: quando `Some`, registra (ate 40) os acessos a regioes feitos pelo AML (`r<espaco> <endereco>=<valor>`, `DENY` se recusado).
    pub trace: Option<Vec<String>>,
}
impl<H: Hw> EcHost<H> {
    /// Hospedeiro novo: EC liberado, `_OSI` ate "Windows 2015", sem acessos recusados.
    pub fn new(hw: H) -> EcHost<H> { EcHost { hw, overlay: BTreeMap::new(), notifies: Vec::new(), denied: Vec::new(), ec_ok: true, ec_fail: 0, osi_year: 2015, accesses: 0, trace: None } }
    fn tr(&mut self, s: String) { if let Some(t) = self.trace.as_mut() { if t.len() < 40 { t.push(s); } } }
    fn deny(&mut self, s: String) { if self.denied.len() < 12 && !self.denied.contains(&s) { self.denied.push(s); } }
    fn wait(&mut self, ibf_clear: bool) -> bool {
        let t0 = self.hw.now_ms();
        for _ in 0..40_000 {
            let st = match self.hw.io(EC_CMD, 1, None) { Some(v) => v, None => return false };
            if ibf_clear { if st & 2 == 0 { return true; } } else if st & 1 != 0 { return true; }
            if self.hw.now_ms().wrapping_sub(t0) > 25 { break; }
        }
        false
    }
    fn fail(&mut self) { self.ec_fail += 1; if self.ec_fail >= 3 { self.ec_ok = false; } }
    fn ec_send(&mut self, port: u16, v: u8) -> bool { self.wait(true) && self.hw.io(port, 1, Some(v as u32)).is_some() }
    pub fn ec_read(&mut self, reg: u8) -> Option<u8> {
        if !self.ec_ok { return None; }
        if !self.ec_send(EC_CMD, 0x80) || !self.ec_send(EC_DATA, reg) || !self.wait(false) { self.fail(); return None; }
        self.hw.io(EC_DATA, 1, None).map(|v| v as u8)
    }
    pub fn ec_write(&mut self, reg: u8, v: u8) -> bool {
        if !self.ec_ok { return false; }
        if self.ec_send(EC_CMD, 0x81) && self.ec_send(EC_DATA, reg) && self.ec_send(EC_DATA, v) && self.wait(true) { true } else { self.fail(); false }
    }
    /// Pede o proximo evento do EC (comando QR_EC 0x84). `None` se nao ha nada / falhou.
    pub fn ec_query(&mut self) -> Option<u8> {
        if !self.ec_ok { return None; }
        if !self.ec_send(EC_CMD, 0x84) || !self.wait(false) { self.fail(); return None; }
        let q = self.hw.io(EC_DATA, 1, None)? as u8;
        (q != 0).then_some(q)
    }
    pub fn ec_status(&mut self) -> Option<u8> { self.hw.io(EC_CMD, 1, None).map(|v| v as u8) }
}
impl<H: Hw> EcHost<H> {
    /// Leitura de regiao: `(valor, recusado)`.
    fn rd(&mut self, space: u8, addr: u64, bits: u32) -> (u64, bool) {
        self.accesses += 1;
        if let Some(&v) = self.overlay.get(&(space, addr)) { return (v, false); }
        match space {
            0 => match self.hw.mem(addr, bits, None) { Some(v) => (v, false), None => { self.deny(format!("mem {:x}", addr)); (0, true) } },
            1 => match self.hw.io(addr as u16, ((bits / 8).clamp(1, 4)) as u8, None) { Some(v) => (v as u64, false), None => { self.deny(format!("io r {:x}", addr)); (0, true) } },
            3 => {
                let mut v = 0u64;
                for i in 0..(bits / 8).clamp(1, 8) { match self.ec_read((addr + i as u64) as u8) { Some(b) => v |= (b as u64) << (8 * i), None => return (v, true) } }
                (v, false)
            }
            _ => { self.deny(format!("esp{} r {:x}", space, addr)); (0, true) }
        }
    }
}
impl<H: Hw> Host for EcHost<H> {
    fn read(&mut self, space: u8, addr: u64, bits: u32) -> u64 {
        let (v, den) = self.rd(space, addr, bits);
        self.tr(format!("r{} {:x}={}", space, addr, if den { "DENY".into() } else { format!("{:x}", v) }));
        v
    }
    fn write(&mut self, space: u8, addr: u64, bits: u32, v: u64) {
        self.accesses += 1;
        self.tr(format!("w{} {:x}={:x}", space, addr, v));
        match space {
            0 => { if self.hw.mem(addr, bits, Some(v)).is_none() { self.overlay.insert((0, addr), v); } } // memoria ACPI: vira copia local; GPIO permitido vai ao hardware
            1 => { if self.hw.io(addr as u16, ((bits / 8).clamp(1, 4)) as u8, Some(v as u32)).is_none() { self.deny(format!("io w {:x}={:x}", addr, v)); } }
            3 => { for i in 0..(bits / 8).clamp(1, 8) { if !self.ec_write((addr + i as u64) as u8, (v >> (8 * i)) as u8) { break; } } }
            _ => { self.overlay.insert((space, addr), v); self.deny(format!("esp{} w {:x}", space, addr)); }
        }
    }
    fn notify(&mut self, path: &str, v: u64) { if self.notifies.len() < 64 { self.notifies.push((path.into(), v)); } }
    fn osi(&mut self, s: &str) -> bool {
        if let Some(r) = s.strip_prefix("Windows ") {
            let y: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            return y.parse::<u32>().map_or(false, |y| y <= self.osi_year);
        }
        matches!(s, "Module Device" | "Processor Device" | "3.0 Thermal Model" | "3.0 _SCP Extensions" | "Processor Aggregator Device")
    }
}

#[derive(Clone, Copy, Default)]
struct Fx { smi: u16, en: u8, dis: u8, cnt: u16, pm1: u16, pm1_len: u8, gpe0: u16, gpe0_len: u8 }

/// Pino vigiado (vindo do `_AEI`/`_CRS`): o motor le seu nivel a cada rodada e, na transicao ativa, roda o metodo de evento do controlador.
#[derive(Clone, Debug)]
struct Watch { tag: String, pin: u16, comm: usize, pad: u64, edge: bool, pol: u8, last: Option<bool>, role: u8, t_last: u64 }

/// Numeracao global do Sunrise Point-LP no ACPI: comunidade F(0xAF)=pinos 0..47, E(0xAE)=48..119, C(0xAC)=152..163 (a 0xAD nao e exposta).
fn pin_pad(pin: u16) -> Option<(usize, u64)> {
    match pin { 0..=47 => Some((0, pin as u64)), 48..=119 => Some((1, pin as u64 - 48)), 152..=163 => Some((2, pin as u64 - 152)), _ => None }
}

pub struct Engine<H: Hw> {
    pub it: Interp<EcHost<H>>,
    fx: Fx,
    hidd: Option<usize>,
    gpio_dev: Option<usize>,
    watch: Vec<Watch>,
    ec_node: Option<usize>,
    pm_nodes: Vec<(usize, &'static str)>,
    pub log: Vec<String>,
    pub ev: Vec<String>,
    gpe_hits: BTreeMap<u8, (u32, u64)>,
    gpe_off: Vec<u8>,
    pm1_last: u16,
    gpe_last: Vec<u8>,
    ec_last: u8,
    pad_last: BTreeMap<(char, u16), (bool, u8)>,
    pad_noisy: Vec<(char, u16)>,
    pad_base: [u64; 3],
    pad_ok: bool,
    next_pad: u64,
    /// C3.132: proxima comunidade de GPIO da varredura passiva (rodizio).
    pad_next: usize,
    pub events: Vec<Btn>,
    pub polls: u32,
    pub sci_en: u8,
    pub dirty: bool,
}

fn name4(prefix: &str, n: u8) -> String { format!("{}{:02X}", prefix, n) }

impl<H: Hw> Engine<H> {
    fn say(&mut self, s: String) { if self.log.len() < 60 { self.log.push(s); } self.dirty = true; if self.polls == 0 { let l = self.log.clone(); self.it.host.hw.progress(&l); } }
    fn evt(&mut self, s: String) {
        self.ev.push(s);
        if self.ev.len() > 40 { self.ev.remove(0); }
        self.dirty = true;
    }
    fn run(&mut self, label: &str, path: &str, args: &[u64]) -> Option<Val> {
        if self.it.find(path).is_none() { return None; }
        self.it.budget = 400_000;
        match self.it.call_path(path, args) {
            Ok(v) => Some(v),
            Err(E::Msg(m)) => { self.say(format!("{} erro: {}", label, m.chars().take(50).collect::<String>())); None }
            Err(_) => None,
        }
    }
    fn sta(&mut self, n: usize) -> String {
        match self.it.child(n, "_STA") {
            None => "-".into(),
            Some(s) => { self.it.budget = 300_000; match self.it.eval_node(s) { Ok(v) => format!("{:x}", self.it.int(&v)), Err(_) => "err".into() } }
        }
    }

    pub fn start(tables: &[&[u8]], fadt: &[u8], hw: H) -> Engine<H> {
        let host = EcHost::new(hw);
        let mut it = Interp::new(host);
        for t in tables { it.load(t); }
        let mut fx = Fx::default();
        if fadt.len() >= 94 {
            let d = |o: usize| u32::from_le_bytes([fadt[o], fadt[o + 1], fadt[o + 2], fadt[o + 3]]);
            fx = Fx { smi: d(48) as u16, en: fadt[52], dis: fadt[53], cnt: d(64) as u16, pm1: d(56) as u16, pm1_len: fadt[88], gpe0: d(80) as u16, gpe0_len: fadt[92] };
        }
        let mut e = Engine { it, fx, hidd: None, gpio_dev: None, watch: Vec::new(), ec_node: None, pm_nodes: Vec::new(), log: Vec::new(), ev: Vec::new(), gpe_hits: BTreeMap::new(), gpe_off: Vec::new(), pm1_last: 0, gpe_last: Vec::new(),
            ec_last: 0, pad_last: BTreeMap::new(), pad_noisy: Vec::new(), pad_base: [0x400; 3], pad_ok: false, next_pad: 0, pad_next: 0, events: Vec::new(), polls: 0, sci_en: 0, dirty: true };
        e.say(format!("motor: {} nos AML, {} erros de carga; PM1 {:x}/{} GPE0 {:x}/{}", e.it.node_count(), e.it.errors.len(), fx.pm1, fx.pm1_len, fx.gpe0, fx.gpe0_len));
        e.bring_up();
        e
    }

    fn bring_up(&mut self) {
        // 1) modo de interrupcao e inicializacao global
        if self.run("_PIC", "\\_PIC", &[1]).is_some() { self.say("_PIC(1) ok".into()); }
        if self.run("_SB._INI", "\\_SB._INI", &[]).is_some() { self.say("\\_SB._INI ok".into()); }
        // 2) localiza EC, HIDD, botoes
        let mut ec = None;
        for d in self.it.devices() {
            let hid = self.it.hid_of(d, false).or_else(|| self.it.hid_of(d, true)).unwrap_or_default();
            if hid.starts_with("MSHW") { let p = self.it.path(d); self.say(format!("dispositivo {} {}", hid, short(&p))); }
            match hid.as_str() {
                "PNP0C09" if ec.is_none() => ec = Some(d),
                "INT33D5" => self.hidd = Some(d),
                "INT344B" if self.gpio_dev.is_none() => self.gpio_dev = Some(d),
                "PNP0C0C" => self.pm_nodes.push((d, "PWRB")),
                "PNP0C0E" => self.pm_nodes.push((d, "SLPB")),
                "INT33D3" => self.pm_nodes.push((d, "SOC")),
                "MSHW0040" | "PNP0C40" | "ACPI0011" | "INT33D6" => self.pm_nodes.push((d, "BTN")),
                _ => {}
            }
        }
        self.say("abrindo o EC".into());
        // 3) EC: abre o caminho (_REG(3,1)) e descarrega eventos pendentes
        if let Some(ec) = ec {
            let p = self.it.path(ec);
            let st = self.it.host.ec_status();
            self.say(format!("EC {} status {}", crate::engine::short(&p), st.map_or("recusado".into(), |v| format!("{:02x}", v))));
            if st.is_none() || st == Some(0xFF) { self.it.host.ec_ok = false; self.say("EC sem resposta: desligado".into()); }
            else {
                let r = self.run("EC _REG", &format!("{}._REG", p), &[3, 1]);
                if r.is_some() { self.say("EC _REG(3,1) ok".into()); }
                for _ in 0..8 { match self.it.host.ec_query() { Some(q) => { self.say(format!("EC evento pendente Q{:02X}", q)); self.run_q(ec, q); } None => break } }
            }
        } else { self.say("sem EC (PNP0C09)".into()); }
        self.ec_node = ec;
        // 4) estados depois do _REG
        for (n, tag) in self.pm_nodes.clone() { let s = self.sta(n); let p = self.it.path(n); self.say(format!("{} {} sta={}", tag, short(&p), s)); }
        // 5) HIDD (intel-hid): habilita o modo de eventos de botao
        if let Some(h) = self.hidd {
            let p = self.it.path(h);
            let s = self.sta(h);
            self.say(format!("HIDD {} sta={}", short(&p), s));
            let hebc = self.run("HEBC", &format!("{}.HEBC", p), &[]).map(|v| self.it.int(&v));
            if let Some(v) = hebc { self.say(format!("HEBC={:x}", v)); }
            for (m, a) in [("HDSM", 1u64), ("BTNL", 0), ("BTNE", 1), ("BTNE", 0xFFFF)] {
                if self.it.child(h, m).is_some() { let r = self.run(m, &format!("{}.{}", p, m), &[a]); let v = r.map(|v| self.it.int(&v)); self.say(format!("{}({:x})={}", m, a, v.map_or("erro".into(), |v| format!("{:x}", v)))); }
            }
        }
        self.drain_notifies();
        self.say("lendo _AEI".into());
        // 5b) pinos de interrupcao: _AEI do controlador GPIO e _CRS dos dispositivos de botao (o caminho que o Linux usa)
        let mut found: Vec<(String, crate::GpioInt)> = Vec::new();
        if let Some(g) = self.gpio_dev {
            if let Some(a) = self.it.child(g, "_AEI") {
                self.it.budget = 400_000;
                match self.it.buffer_of(a) { Some(b) => { let v = crate::gpio_ints(&b); self.say(format!("_AEI: {} bytes, {} pinos", b.len(), v.len())); for x in v { found.push(("AEI".into(), x)); } } None => self.say("_AEI sem buffer".into()) }
            } else { self.say("GPI0 sem _AEI".into()); }
        } else { self.say("sem controlador GPIO INT344B".into()); }
        for (n, tag) in self.pm_nodes.clone() {
            if let Some(c) = self.it.child(n, "_CRS") {
                self.it.budget = 300_000;
                match self.it.buffer_of(c) { Some(b) => { let v = crate::gpio_all(&b, true); let ps: Vec<String> = v.iter().map(|x| format!("{}", x.pin)).collect(); self.say(format!("{} {} _CRS: {} bytes, pinos [{}]", tag, short(&self.it.path(n)), b.len(), ps.join(","))); for (i, x) in v.into_iter().enumerate() { found.push((format!("{}#{}", tag, i), x)); } } None => self.say(format!("{} _CRS sem buffer", tag)) }
            }
        }
        for (tag, x) in found {
            match pin_pad(x.pin) {
                Some((comm, pad)) => { let role = match tag.as_str() { "SOC#2" | "BTN#2" => 1u8, "SOC#3" | "BTN#3" => 2, _ => 0 }; self.watch.push(Watch { tag, pin: x.pin, comm, pad, edge: x.edge, pol: x.pol, last: None, role, t_last: 0 }) }
                None => self.say(format!("{} pino {} fora das comunidades conhecidas", tag, x.pin)),
            }
        }
        // 6) estado inicial: limpa status pendentes (como um SO faz) e guarda para detectar mudancas
        let pm1 = self.pm1_sts();
        let gp = self.gpe_sts();
        self.say(format!("PM1_STS={:04x} GPE0_STS={}", pm1, hex(&gp)));
        let pen = if self.fx.pm1 != 0 { self.it.host.hw.io(self.fx.pm1 + 2, 2, None) } else { None };
        let cnt = if self.fx.cnt != 0 { self.it.host.hw.io(self.fx.cnt, 2, None) } else { None };
        let n = (self.fx.gpe0_len / 2) as u16;
        let gen: Vec<u8> = (0..n).map(|i| self.it.host.hw.io(self.fx.gpe0 + n + i, 1, None).unwrap_or(0) as u8).collect();
        self.say(format!("PM1_EN={} PM1_CNT={} (SCI_EN={}) GPE0_EN={}", pen.map_or("?".into(), |v| format!("{:04x}", v)), cnt.map_or("?".into(), |v| format!("{:04x}", v)), cnt.map_or("?".into(), |v| format!("{}", v & 1)), hex(&gen)));
        self.clear_all();
        self.pm1_last = self.pm1_sts();
        self.gpe_last = self.gpe_sts();
        self.ec_last = self.it.host.ec_status().unwrap_or(0);
        // 7) detector passivo de GPIO
        self.say("lendo GPIO (comunidades F E C)".into());
        self.pad_scan(true);
        self.watch_poll(true);
        let np = self.pad_last.len();
        self.say(format!("GPIO: {} pinos lidos (bases {:x} {:x} {:x})", np, self.pad_base[0], self.pad_base[1], self.pad_base[2]));
        if !self.it.host.denied.is_empty() { let d = self.it.host.denied.join("; "); self.say(format!("recusado: {}", d.chars().take(150).collect::<String>())); }
    }

    fn run_q(&mut self, ec: usize, q: u8) {
        let p = format!("{}._Q{:02X}", self.it.path(ec), q);
        if self.it.find(&p).is_some() { self.run("Q", &p, &[]); } else { self.evt(format!("Q{:02X} sem metodo", q)); }
        self.drain_notifies();
    }

    fn pm1_sts(&mut self) -> u16 { if self.fx.pm1 == 0 { 0 } else { self.it.host.hw.io(self.fx.pm1, 2, None).unwrap_or(0) as u16 } }
    fn gpe_sts(&mut self) -> Vec<u8> {
        let n = (self.fx.gpe0_len / 2) as u16;
        (0..n).map(|i| if self.fx.gpe0 == 0 { 0 } else { self.it.host.hw.io(self.fx.gpe0 + i, 1, None).unwrap_or(0) as u8 }).collect()
    }
    fn clear_all(&mut self) {
        if self.fx.pm1 != 0 { self.it.host.hw.io(self.fx.pm1, 2, Some(0xFFFF)); }
        for i in 0..(self.fx.gpe0_len / 2) as u16 { if self.fx.gpe0 != 0 { self.it.host.hw.io(self.fx.gpe0 + i, 1, Some(0xFF)); } }
    }

    fn drain_notifies(&mut self) {
        let list = core::mem::take(&mut self.it.host.notifies);
        for (path, v) in list {
            let node = self.it.find(&path);
            let hid = node.and_then(|n| self.it.hid_of(n, false).or_else(|| self.it.hid_of(n, true))).unwrap_or_default();
            let is_hidd = hid == "INT33D5" || node.is_some() && node == self.hidd;
            if is_hidd && v == 0xC0 {
                let hp = self.it.path(self.hidd.unwrap_or(0));
                self.it.budget = 300_000;
                let code = match self.it.call_path(&format!("{}.HDEM", hp), &[]) { Ok(x) => self.it.int(&x), Err(_) => u64::MAX };
                self.evt(format!("HIDD HDEM={:x}", code));
                self.button_from_hid(code);
            } else if is_hidd {
                self.evt(format!("HIDD notify {:x}", v));
                self.button_from_hid(v);
            } else if hid == "PNP0C0C" || hid == "PNP0C0E" || path.ends_with("PWRB") || path.ends_with("SLPB") {
                self.evt(format!("{} notify {:x}", short(&path), v));
                if v == 0x80 { self.events.push(Btn::Power); }
            } else {
                self.evt(format!("notify {} {:x} ({})", short(&path), v, hid));
            }
        }
    }
    fn button_from_hid(&mut self, code: u64) {
        match code { 0xCE => self.events.push(Btn::Power), 0xC4 => self.events.push(Btn::VolUp), 0xC6 => self.events.push(Btn::VolDown),
            0xCF | 0xC5 | 0xC7 | 0xC3 | 0xC8 | 0xC9 | 0xC2 | u64::MAX => {} _ => self.events.push(Btn::Other(code)) }
    }

    /// Uma rodada de verificacao. Chamar a cada ~25 ms. Resultados em `events`; texto em `log`/`ev`.
    pub fn poll(&mut self) {
        self.polls += 1;
        let now = self.it.host.hw.now_ms();
        // PM1: botao de energia de recurso fixo
        let pm1 = self.pm1_sts();
        if pm1 != self.pm1_last {
            if pm1 & !self.pm1_last & 0x0100 != 0 { self.events.push(Btn::Power); }
            self.evt(format!("PM1_STS {:04x}->{:04x}", self.pm1_last, pm1));
            if pm1 & 0x0300 != 0 && self.fx.pm1 != 0 { self.it.host.hw.io(self.fx.pm1, 2, Some((pm1 & 0x0300) as u32)); }
            self.pm1_last = self.pm1_sts();
        }
        // GPE0
        let gp = self.gpe_sts();
        for (i, &b) in gp.iter().enumerate() {
            if b == 0 { continue; }
            for bit in 0..8u8 {
                if b >> bit & 1 == 0 { continue; }
                let n = (i as u32 * 8 + bit as u32) as u8;
                let h = self.gpe_hits.entry(n).or_insert((0, now));
                if now.wrapping_sub(h.1) > 2000 { *h = (0, now); }
                h.0 += 1;
                let cnt = h.0;
                if self.gpe_off.contains(&n) { self.ack_gpe(i as u16, bit); continue; }
                if cnt > 40 { self.gpe_off.push(n); self.evt(format!("GPE{:02X} tempestade: ignorado", n)); self.ack_gpe(i as u16, bit); continue; }
                self.handle_gpe(n, i as u16, bit);
            }
        }
        if gp != self.gpe_last { let a = hex(&gp); let b = hex(&self.gpe_last); if gp.iter().any(|&x| x != 0) { self.evt(format!("GPE0_STS {}", a)); } let _ = b; self.gpe_last = gp; }
        // EC
        if let Some(st) = self.it.host.ec_status() {
            if st != self.ec_last { if st & 0x20 != 0 && self.ec_last & 0x20 == 0 { self.evt(format!("EC SCI_EVT st={:02x}", st)); } self.ec_last = st; }
            if st & 0x20 != 0 && self.it.host.ec_ok {
                if let Some(ec) = self.ec_node { for _ in 0..6 { match self.it.host.ec_query() { Some(q) => { self.evt(format!("EC Q{:02X}", q)); self.run_q(ec, q); } None => break } } }
            }
        }
        // GPIO passivo a cada ~100 ms
        self.watch_poll(false);
        // C3.132: o detector passivo lia TODOS os ~480 pinos a cada 100 ms (480 syscalls de MMIO numa volta so: pico de
        // dezenas de ms na "Atualizacao" do Monitor com video). Agora uma comunidade de GPIO por segundo (ciclo de 3 s); os
        // pinos dos botoes conhecidos continuam vigiados a cada rodada (`watch_poll`).
        if now >= self.next_pad { self.next_pad = now + 1000; self.pad_scan_one(); if self.fx.cnt != 0 { self.sci_en = (self.it.host.hw.io(self.fx.cnt, 2, None).unwrap_or(0) & 1) as u8; } }
        self.drain_notifies();
    }

    /// Liga (ou desliga) o MODO ACPI pelo handoff padrao: escreve ACPI_ENABLE/ACPI_DISABLE da FADT em SMI_CMD e espera SCI_EN em PM1_CNT.
    /// Com SCI_EN=0 o firmware trata o botao de energia por SMI; com SCI_EN=1 o evento vira PM1_STS/SCI e este motor o enxerga.
    pub fn set_acpi_mode(&mut self, on: bool) -> String {
        let cnt = |e: &mut Self| if e.fx.cnt != 0 { e.it.host.hw.io(e.fx.cnt, 2, None).unwrap_or(0) } else { 0 };
        let before = cnt(self) & 1;
        if self.fx.smi == 0 || self.fx.en == 0 { let m = "FADT sem SMI_CMD/ACPI_ENABLE: nao da para mudar o modo ACPI".to_string(); self.say(m.clone()); return m; }
        if before == on as u32 { let m = format!("modo ACPI ja estava {} (SCI_EN={})", if on { "ligado" } else { "desligado" }, before); self.say(m.clone()); return m; }
        let cmd = if on { self.fx.en } else { self.fx.dis };
        let ok = self.it.host.hw.io(self.fx.smi, 1, Some(cmd as u32)).is_some();
        let t0 = self.it.host.hw.now_ms();
        let mut now_v = cnt(self) & 1;
        while now_v != on as u32 && self.it.host.hw.now_ms().wrapping_sub(t0) < 2000 { now_v = cnt(self) & 1; }
        if on { self.clear_all(); self.pm1_last = self.pm1_sts(); self.gpe_last = self.gpe_sts(); }
        let m = format!("modo ACPI {}: SMI_CMD={:02x} {} -> SCI_EN={}", if on { "LIGAR" } else { "DESLIGAR" }, cmd, if ok { "escrito" } else { "RECUSADO" }, now_v);
        self.say(m.clone());
        m
    }
    /// C3.125: preparação para desligar (S5), como um SO faz antes de escrever SLP_EN: avalia `\_S5_` (o pacote pode
    /// depender de condições no AML, que a busca simples do kernel não vê) e chama `\_PTS(5)` se existir.
    /// Devolve (`SLP_TYPa`, `SLP_TYPb`) ou `None` se o AML não tem `\_S5_`.
    pub fn prepare_s5(&mut self) -> Option<(u8, u8)> {
        self.it.budget = 300_000;
        let s5 = match self.it.eval_path("\\_S5_") {
            Ok(Val::Pkg(p)) => {
                let v = p.borrow().clone();
                let a = v.first().map(|x| self.it.int(x)).unwrap_or(0) as u8 & 7;
                let b = v.get(1).map(|x| self.it.int(x)).unwrap_or(0) as u8 & 7;
                Some((a, b))
            }
            _ => None,
        };
        if self.it.find("\\_PTS").is_some() {
            self.it.budget = 300_000;
            let r = self.it.call_path("\\_PTS", &[5]);
            self.say(format!("_PTS(5): {}", if r.is_ok() { "ok" } else { "erro (seguindo)" }));
        }
        self.say(format!("S5: {}", match s5 { Some((a, b)) => format!("SLP_TYPa={} SLP_TYPb={}", a, b), None => "sem \\_S5_ no AML".into() }));
        s5
    }
    /// C3.125: os botões de volume podem vir pelo GPIO (janela MMIO legível e pinos de volume achados no AML)?
    pub fn volume_pins_ok(&self) -> bool { self.pad_ok && self.watch.iter().any(|w| w.role != 0) }

    /// Resumo curto para o Monitor do Sistema.
    pub fn summary(&self) -> String {
        format!("SCI_EN {} | rodadas {} | EC st {:02x} | PM1 {:04x} | GPE0 {} | pinos vigiados {} | eventos {}", self.sci_en, self.polls, self.ec_last, self.pm1_last, hex(&self.gpe_last), self.watch.len(), self.ev.len())
    }
    pub fn recent(&self, n: usize) -> Vec<String> { self.ev.iter().rev().take(n).rev().cloned().collect() }
    fn ack_gpe(&mut self, byte: u16, bit: u8) { if self.fx.gpe0 != 0 { self.it.host.hw.io(self.fx.gpe0 + byte, 1, Some(1u32 << bit)); } }
    fn handle_gpe(&mut self, n: u8, byte: u16, bit: u8) {
        let l = format!("\\_GPE.{}", name4("_L", n));
        let e = format!("\\_GPE.{}", name4("_E", n));
        let (path, level) = if self.it.find(&l).is_some() { (l, true) } else if self.it.find(&e).is_some() { (e, false) } else { self.evt(format!("GPE{:02X} sem metodo", n)); self.ack_gpe(byte, bit); return; };
        self.evt(format!("GPE{:02X} -> {}", n, &path[6..]));
        if !level { self.ack_gpe(byte, bit); }
        self.run("GPE", &path, &[]);
        if level { self.ack_gpe(byte, bit); }
        self.drain_notifies();
    }

    // ---- pinos vigiados (AEI) ----
    fn watch_poll(&mut self, first: bool) {
        if !self.pad_ok { return; }
        for i in 0..self.watch.len() {
            let w = self.watch[i].clone();
            let a = GPIO_COMMS[w.comm].1 + self.pad_base[w.comm] + 16 * w.pad;
            let Some(dw0) = self.rd(a) else { continue };
            let lvl = dw0 >> 1 & 1 != 0;
            if first {
                self.say(format!("{}{} p{} {}{} dw0={:08x}", w.tag, if w.edge { "e" } else { "l" }, w.pin, GPIO_COMMS[w.comm].0, w.pad, dw0));
                self.watch[i].last = Some(lvl);
                continue;
            }
            let old = w.last.unwrap_or(lvl);
            if old == lvl { continue; }
            self.watch[i].last = Some(lvl);
            self.evt(format!("{} p{} {}->{} dw0={:08x}", w.tag, w.pin, old as u8, lvl as u8, dw0));
            // transicao ATIVA? (pol 0: alta, 1: baixa, 2: ambas)
            let active = match w.pol { 0 => lvl, 1 => !lvl, _ => true };
            if active {
                let now = self.it.host.hw.now_ms();
                if w.role != 0 && now.wrapping_sub(w.t_last) > 120 { self.watch[i].t_last = now; self.events.push(if w.role == 1 { Btn::VolUp } else { Btn::VolDown }); }
                self.fire_pin(w.pin);
            }
        }
    }
    fn fire_pin(&mut self, pin: u16) {
        let Some(g) = self.gpio_dev else { return };
        let gp = self.it.path(g);
        if pin < 256 {
            for pre in ["_E", "_L"] {
                let p = format!("{}.{}", gp, name4(pre, pin as u8));
                if self.it.find(&p).is_some() { self.evt(format!("pino {} -> {}", pin, &p[p.len() - 3..])); self.run("pino", &p, &[]); self.drain_notifies(); return; }
            }
        }
        let p = format!("{}._EVT", gp);
        if self.it.find(&p).is_some() { self.evt(format!("pino {} -> _EVT", pin)); self.run("pino", &p, &[pin as u64]); } else { self.evt(format!("pino {} sem metodo", pin)); }
        self.drain_notifies();
    }

    // ---- detector passivo de GPIO ----
    fn rd(&mut self, a: u64) -> Option<u32> { self.it.host.hw.mem(a, 32, None).map(|v| v as u32) }
    /// C3.132: varre so a proxima comunidade de GPIO (rodizio).
    fn pad_scan_one(&mut self) {
        if !self.pad_ok { return; }
        let i = self.pad_next % GPIO_COMMS.len();
        self.pad_next = self.pad_next.wrapping_add(1);
        let (c, base) = GPIO_COMMS[i];
        for pad in 0..MAX_PADS {
            let Some(dw0) = self.rd(base + self.pad_base[i] + 16 * pad) else { return };
            let key = (c, pad as u16);
            if self.pad_noisy.contains(&key) { continue; }
            let st = dw0 >> 1 & 1 != 0;
            match self.pad_last.get(&key).copied() {
                None => { self.pad_last.insert(key, (st, 0)); }
                Some((old, n)) if old != st => {
                    let n = n + 1;
                    self.pad_last.insert(key, (st, n));
                    if n > 6 { self.pad_noisy.push(key); self.evt(format!("pino {}{} ruidoso", c, pad)); }
                    else { self.evt(format!("pino {}{} {}->{} dw0={:08x}", c, pad, old as u8, st as u8, dw0)); }
                }
                _ => {}
            }
        }
    }

    fn pad_scan(&mut self, first: bool) {
        if first {
            for (i, &(_, base)) in GPIO_COMMS.iter().enumerate() {
                match self.rd(base + 4) { Some(v) if v & 3 == 0 && (0x100..0x1000).contains(&(v & 0xFFFF)) => self.pad_base[i] = (v & 0xFFFF) as u64, Some(_) => {}, None => {} }
            }
            self.pad_ok = self.rd(GPIO_COMMS[0].1).is_some();
            if !self.pad_ok { self.say("GPIO: janela MMIO indisponivel".into()); return; }
        }
        if !self.pad_ok { return; }
        for (i, &(c, base)) in GPIO_COMMS.iter().enumerate() {
            for pad in 0..MAX_PADS {
                let Some(dw0) = self.rd(base + self.pad_base[i] + 16 * pad) else { return };
                let key = (c, pad as u16);
                if self.pad_noisy.contains(&key) { continue; }
                let st = (dw0 >> 1 & 1 != 0, 0u8);
                match self.pad_last.get(&key).copied() {
                    None => { self.pad_last.insert(key, (st.0, 0)); }
                    Some((old, n)) if old != st.0 => {
                        let n = n + 1;
                        self.pad_last.insert(key, (st.0, n));
                        if n > 6 { self.pad_noisy.push(key); self.evt(format!("pino {}{} ruidoso", c, pad)); }
                        else { self.evt(format!("pino {}{} {}->{} dw0={:08x}", c, pad, old as u8, st.0 as u8, dw0)); }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect::<Vec<_>>().join("") }
pub fn short(p: &str) -> String {
    let t = p.trim_start_matches("\\_SB_.").trim_start_matches('\\');
    t.replace("_.", ".").trim_end_matches('_').into()
}
