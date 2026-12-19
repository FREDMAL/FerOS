//! DRIVER DE BATERIA ACPI (independente do motor dos botoes).
//!
//! Le a bateria e o adaptador de energia como um SO faz: roda o AML do firmware (`_STA`, `_BIX`/`_BIF`, `_BST`, `_PSR`) sobre o
//! trait `Hw`. Diferente do que existia dentro de `engine`, este driver:
//!  * NAO depende dos botoes: nada de HIDD, GPIO, GPE, SCI_EN, SMI. So abre o EC (`_REG(3,1)`) e le;
//!  * valida cada leitura (EC mudo devolve zeros, capacidade 0xFFFFFFFF, restante absurdo) e NUNCA mostra um "0%" falso:
//!    sem leitura confiavel o icone some (`reading == None`);
//!  * segura a ultima leitura boa por `MAX_FAILS - 1` falhas seguidas, para o icone nao piscar por um erro isolado do EC;
//!  * reconhece a tomada (`_PSR`, a cada 2 s) e corrige o estado na hora, sem esperar o `_BST` (que em alguns Surface demora a mudar);
//!  * filtra o ruido do percentual (nao sobe descarregando, nao desce carregando, por menos de 3 pontos);
//!  * aceita `PNP0C0A` e `MSHW0146` (Surface Go 3) por `_HID` ou `_CID`, ou qualquer dispositivo com `_BST`; ate 4 baterias somadas;
//!  * guarda um relatorio de diagnostico (`report`) com os valores crus, para conferir no aparelho o que o firmware respondeu.
//!
//! NAO verificado em hardware real: o que esta testado e a logica (AML montado a mao + EC simulado).
use crate::engine::{short, EcHost, Hw};
use crate::{Interp, Val, E};
use alloc::{format, string::String, vec::Vec};

/// Identificadores ACPI de bateria (o Linux so conhece `PNP0C0A`; o Surface Go 3 usa `MSHW0146`).
pub const BATTERY_IDS: [&str; 2] = ["PNP0C0A", "MSHW0146"];
pub const AC_ID: &str = "ACPI0003";
pub const MAX_BATTERIES: usize = 4;
pub const AC_EVERY_MS: u64 = 2_000;
pub const BST_EVERY_MS: u64 = 10_000;
pub const INFO_EVERY_MS: u64 = 300_000;
/// Falhas seguidas ate a ultima leitura boa ser descartada (o icone some).
pub const MAX_FAILS: u32 = 3;
const UNKNOWN: u64 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerState {
    /// Na tomada e carregando.
    Charging,
    /// Na bateria.
    Discharging,
    /// Na tomada e em 100 %.
    Full,
    /// Na tomada, abaixo de 100 % e sem carregar (limite de carga, calibracao, firmware ainda atualizando).
    Idle,
}

impl PowerState {
    pub fn label(self) -> &'static str {
        match self { PowerState::Charging => "carregando", PowerState::Discharging => "descarregando", PowerState::Full => "carregada", PowerState::Idle => "na tomada" }
    }
}

/// Uma leitura confiavel (somadas todas as baterias).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub pct: u8,
    pub state: PowerState,
    /// Tomada ligada (`_PSR`); `None` se o firmware nao tem adaptador ou nao respondeu.
    pub ac: Option<bool>,
    /// Bit "critico" do `_BST`.
    pub critical: bool,
    /// Minutos ate esgotar (descarregando) ou ate encher (carregando), se a taxa for conhecida e plausivel.
    pub minutes: Option<u32>,
    pub volt_mv: u32,
    pub rate: u32,
    pub remaining: u32,
    pub full: u32,
    pub design: u32,
    pub count: u8,
    /// C25: capacidades em mAh (corrente) em vez de mWh (energia); a taxa então é em mA.
    pub unit_mah: bool,
    /// C25: tensão de projeto (mV, 0 = desconhecida) e ciclos de carga (`_BIX`; `None` = o firmware não informa).
    pub design_mv: u32,
    pub cycles: Option<u32>,
}

impl Reading {
    /// O que o icone da barra de status precisa: `(percentual, raio)`. O raio aparece sempre que NAO esta descarregando (carregando, na tomada
    /// ou carregada em 100 % com o carregador ligado); assim a bateria nunca pisca em vermelho com o carregador ligado.
    pub fn icon(&self) -> (u8, bool) { (self.pct, self.state != PowerState::Discharging) }
}

/// Capacidades de projeto e da ultima carga cheia (`_BIX`/`_BIF`). 0 = desconhecida.
/// C25: mais a unidade (mAh ou mWh), a tensao de projeto e os ciclos de carga (so no `_BIX`).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Info { pub design: u32, pub full: u32, pub unit_mah: bool, pub design_mv: u32, pub cycles: Option<u32> }

impl Info {
    /// Do pacote `_BIX` (`bix = true`) ou `_BIF`, ja como inteiros (textos viram 0). Funcao pura.
    pub fn parse(v: &[u64], bix: bool) -> Option<Info> {
        let o = bix as usize; // o `_BIX` tem a revisao na frente
        if v.len() < 3 + o { return None; }
        let cycles = if bix && v.len() > 8 && v[8] < UNKNOWN { Some(v[8] as u32) } else { None };
        Some(Info { design: known(v[1 + o]).unwrap_or(0), full: known(v[2 + o]).unwrap_or(0), unit_mah: v[o] == 1, design_mv: v.get(4 + o).and_then(|&x| known(x)).unwrap_or(0), cycles })
    }
}

impl Reading {
    /// C25: saude da bateria (%): carga cheia de agora sobre a de projeto. `None` sem as duas.
    pub fn health_pct(&self) -> Option<u32> {
        if self.design == 0 || self.full == 0 || self.full >= UNKNOWN as u32 { return None; }
        Some(((self.full as u64 * 100 + self.design as u64 / 2) / self.design as u64).min(120) as u32)
    }
    /// C25: potencia (mW) que entra ou sai agora. Em mAh a taxa e corrente: multiplica pela tensao.
    pub fn power_mw(&self) -> Option<u32> {
        if self.rate == 0 || self.rate >= UNKNOWN as u32 { return None; }
        if self.unit_mah { if self.volt_mv == 0 { None } else { Some((self.rate as u64 * self.volt_mv as u64 / 1000) as u32) } } else { Some(self.rate) }
    }
    /// C25: capacidade em mWh (converte mAh pela tensao de projeto ou a atual).
    pub fn to_mwh(&self, cap: u32) -> u32 {
        if !self.unit_mah { return cap; }
        let mv = if self.design_mv != 0 { self.design_mv } else { self.volt_mv };
        (cap as u64 * mv as u64 / 1000) as u32
    }
}

/// Pacote `_BST`: estado (bit0 descarregando, bit1 carregando, bit2 critico), taxa, capacidade restante, tensao (mV).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Bst { pub state: u32, pub rate: u32, pub remaining: u32, pub volt: u32 }

fn to_u32(x: u64) -> u32 { if x > UNKNOWN { UNKNOWN as u32 } else { x as u32 } }
fn known(x: u64) -> Option<u32> { if x == 0 || x >= UNKNOWN { None } else { Some(x as u32) } }

impl Bst {
    pub fn parse(v: &[u64]) -> Option<Bst> {
        if v.len() < 4 { return None; }
        Some(Bst { state: (v[0] & 7) as u32, rate: to_u32(v[1]), remaining: to_u32(v[2]), volt: to_u32(v[3]) })
    }
}

/// Decide a leitura a partir dos pacotes das baterias e da tomada. Funcao pura (testada no host).
/// Baterias com dado invalido sao ignoradas; se nenhuma sobra, devolve o motivo da primeira.
pub fn evaluate(units: &[(Info, Bst)], ac: Option<bool>) -> Result<Reading, &'static str> {
    let (mut rem, mut full, mut design, mut flags, mut rate, mut volt, mut n) = (0u64, 0u64, 0u64, 0u32, 0u64, 0u32, 0u8);
    let (mut unit_mah, mut design_mv, mut cycles) = (false, 0u32, None::<u32>);
    let mut why = "sem bateria";
    for (info, b) in units {
        let Some(f) = known(info.full as u64).or(known(info.design as u64)) else { if n == 0 { why = "capacidade desconhecida" } continue };
        if b.remaining == UNKNOWN as u32 { if n == 0 { why = "restante desconhecido" } continue; }
        if b.remaining == 0 && b.volt == 0 && b.rate == 0 { if n == 0 { why = "leitura toda zerada (EC mudo?)" } continue; }
        if b.remaining as u64 > 2 * f as u64 { if n == 0 { why = "restante maior que o dobro da capacidade" } continue; }
        rem += b.remaining as u64;
        full += f as u64;
        // C25: projeto desconhecido fica 0 (a saude some), em vez de valer a carga cheia (saude falsa de 100%)
        design += known(info.design as u64).unwrap_or(0) as u64;
        flags |= b.state;
        if b.rate != UNKNOWN as u32 {
            // algumas placas informam a taxa de descarga como inteiro negativo de 32 bits
            rate += if b.rate & 0x8000_0000 != 0 { (!b.rate).wrapping_add(1) as u64 } else { b.rate as u64 };
        }
        if n == 0 || (b.volt != UNKNOWN as u32 && b.volt != 0) { volt = if b.volt == UNKNOWN as u32 { 0 } else { b.volt }; }
        if n == 0 { unit_mah = info.unit_mah; design_mv = info.design_mv; }
        // varias baterias: os ciclos que contam sao os da mais gasta
        if let Some(c) = info.cycles { cycles = Some(cycles.map_or(c, |x: u32| x.max(c))); }
        n += 1;
    }
    if n == 0 { return Err(why); }
    let pct = ((rem * 100 + full / 2) / full).min(100) as u8;
    let (dis, chg) = (flags & 1 != 0, flags & 2 != 0);
    let state = match ac {
        // sem tomada nao pode estar carregando, mesmo que o `_BST` ainda diga que sim (atraso do firmware)
        Some(false) => PowerState::Discharging,
        Some(true) => if pct >= 100 { PowerState::Full } else if chg { PowerState::Charging } else { PowerState::Idle },
        None => if dis { PowerState::Discharging } else if chg { PowerState::Charging } else if pct >= 100 { PowerState::Full } else { PowerState::Idle },
    };
    let minutes = match state {
        PowerState::Discharging if rate > 0 => Some(rem * 60 / rate),
        PowerState::Charging if rate > 0 && full > rem => Some((full - rem) * 60 / rate),
        _ => None,
    }.filter(|&m| m <= 48 * 60).map(|m| m as u32);
    Ok(Reading { pct, state, ac, critical: flags & 4 != 0, minutes, volt_mv: volt, rate: rate.min(UNKNOWN) as u32, remaining: rem.min(UNKNOWN) as u32, full: full.min(UNKNOWN) as u32, design: design.min(UNKNOWN) as u32, count: n, unit_mah, design_mv, cycles })
}

/// Tira o ruido do percentual: descarregando o valor nao sobe, carregando nao desce, a menos que a diferenca seja de 3 pontos ou mais
/// (recalibracao de verdade). Muda de estado = sem filtro.
pub fn smooth(prev: Option<&Reading>, new: &mut Reading) {
    let Some(p) = prev else { return };
    if p.state != new.state { return; }
    match new.state {
        PowerState::Discharging if new.pct > p.pct && new.pct - p.pct < 3 => new.pct = p.pct,
        PowerState::Charging if new.pct < p.pct && p.pct - new.pct < 3 => new.pct = p.pct,
        _ => {}
    }
}

struct Bat {
    path: String,
    present: bool,
    info: Info,
    info_ok: bool,
    raw_info: Vec<u64>,
    raw_bst: Vec<u64>,
    /// Acessos a regioes feitos pelo AML ao avaliar `_STA` (diagnostico).
    sta_trace: String,
    /// `_STA` disse ausente, mas o `_BST` trouxe dados validos: usada assim mesmo.
    forced: bool,
}

pub struct BatteryDriver<H: Hw> {
    pub it: Interp<EcHost<H>>,
    bats: Vec<Bat>,
    ac_node: Option<String>,
    ac: Option<bool>,
    units: Vec<(Info, Bst)>,
    /// Ultima leitura confiavel (`None` = sem bateria ou sem leitura: o icone some).
    pub reading: Option<Reading>,
    fails: u32,
    last_err: String,
    next_ac: u64,
    next_bst: u64,
    next_info: u64,
    pending: Vec<u64>,
    /// Linhas da inicializacao (descoberta de dispositivos, EC, primeiros valores).
    pub log: Vec<String>,
    ev: Vec<String>,
    ready: bool,
    pub polls: u32,
    ec_dumps: Vec<Vec<u8>>,
    dump2_at: u64,
    /// Acessos a regioes durante `_REG`, e durante o 1o `_BST` (diagnostico).
    reg_trace: String,
    bst_trace: String,
    ec_path: String,
    /// C25: (modelo, fabricante, quimica) da primeira bateria, como o firmware escreve (vazio = nao informado).
    pub names: (String, String, String),
}

impl<H: Hw> BatteryDriver<H> {
    fn say(&mut self, s: String) {
        if self.log.len() < 36 { self.log.push(s); }
        if !self.ready { let l = self.log.clone(); self.it.host.hw.progress(&l); }
    }
    fn evt(&mut self, s: String) {
        self.ev.push(s);
        if self.ev.len() > 8 { self.ev.remove(0); }
    }
    fn call(&mut self, path: &str, args: &[u64]) -> Result<Val, String> {
        if self.it.find(path).is_none() { return Err("nao existe".into()); }
        self.it.budget = 400_000;
        match self.it.call_path(path, args) {
            Ok(v) => Ok(v),
            Err(E::Msg(m)) => Err(m.chars().take(60).collect()),
            Err(_) => Err("fluxo inesperado".into()),
        }
    }
    fn pkg_vals(&mut self, path: &str) -> Result<Vec<Val>, String> {
        match self.call(path, &[])? {
            Val::Pkg(p) => Ok(p.borrow().clone()),
            _ => Err("nao devolveu pacote".into()),
        }
    }
    fn ints(&self, v: &[Val]) -> Vec<u64> { v.iter().map(|x| self.it.int(x)).collect() }
    fn pkg_ints(&mut self, path: &str) -> Result<Vec<u64>, String> {
        match self.call(path, &[])? {
            Val::Pkg(p) => { let v: Vec<Val> = p.borrow().clone(); Ok(v.iter().map(|x| self.it.int(x)).collect()) }
            _ => Err("nao devolveu pacote".into()),
        }
    }
    /// `_STA` do dispositivo; sem `_STA` = presente; erro = `u64::MAX` (trata como presente: o `_BST` dira).
    fn sta(&mut self, path: &str) -> u64 {
        let Some(n) = self.it.find(path) else { return 0x1F };
        match self.it.child(n, "_STA") {
            None => 0x1F,
            Some(s) => { self.it.budget = 300_000; match self.it.eval_node(s) { Ok(v) => self.it.int(&v), Err(_) => u64::MAX } }
        }
    }

    /// Carrega o AML, abre o EC, acha bateria(s) e adaptador e faz a primeira leitura.
    pub fn probe(tables: &[&[u8]], hw: H) -> BatteryDriver<H> {
        let mut it = Interp::new(EcHost::new(hw));
        for t in tables { it.load(t); }
        let mut d = BatteryDriver { it, bats: Vec::new(), ac_node: None, ac: None, units: Vec::new(), reading: None, fails: 0, last_err: String::new(), next_ac: 0, next_bst: 0, next_info: 0,
            pending: Vec::new(), log: Vec::new(), ev: Vec::new(), ready: false, polls: 0, ec_dumps: Vec::new(), dump2_at: 0, reg_trace: String::new(), bst_trace: String::new(), ec_path: String::new(), names: Default::default() };
        let (nodes, errs) = (d.it.node_count(), d.it.errors.len());
        d.say(format!("AML: {} nos, {} erros de carga", nodes, errs));
        for (p, a) in [("\\_PIC", &[1u64][..]), ("\\_SB._INI", &[][..])] {
            match d.call(p, a) { Ok(_) => d.say(format!("{} ok", p.trim_start_matches('\\'))), Err(e) if e == "nao existe" => d.say(format!("{} nao existe", p.trim_start_matches('\\'))), Err(e) => d.say(format!("{} erro: {}", p.trim_start_matches('\\'), e)) }
        }
        d.open_ec();
        d.discover();
        d.refresh(true);
        let denied = d.it.host.denied.join("; ");
        if !denied.is_empty() { d.say(format!("recusado: {}", denied.chars().take(120).collect::<String>())); }
        d.dump_ec();
        d.dump2_at = d.it.host.hw.now_ms() + 20_000;
        d.ready = true;
        d
    }

    /// Acha o EC (PNP0C09), confere o status e roda `_REG(3,1)` (o firmware so libera os campos do EC depois disso).
    fn open_ec(&mut self) {
        let mut ec = None;
        for dev in self.it.devices() {
            let hid = self.it.hid_of(dev, false).or_else(|| self.it.hid_of(dev, true)).unwrap_or_default();
            if hid == "PNP0C09" { ec = Some(self.it.path(dev)); break; }
        }
        let Some(p) = ec else { self.say("sem EC (PNP0C09)".into()); return };
        let st = self.it.host.ec_status();
        self.say(format!("EC {} status {}", short(&p), st.map_or("recusado".into(), |v| format!("{:02x}", v))));
        if st.is_none() || st == Some(0xFF) { self.it.host.ec_ok = false; self.say("EC sem resposta: leituras do EC desligadas".into()); return; }
        self.ec_path = p.clone();
        self.it.host.trace = Some(Vec::new());
        let r = self.call(&format!("{}._REG", p), &[3, 1]);
        self.reg_trace = self.it.host.trace.take().unwrap_or_default().join(" ");
        match r { Ok(_) => self.say("EC _REG(3,1) ok".into()), Err(e) => self.say(format!("EC _REG erro: {}", e)) }
    }

    fn discover(&mut self) {
        for dev in self.it.devices() {
            let hid = self.it.hid_of(dev, false).unwrap_or_default();
            let cid = self.it.hid_of(dev, true).unwrap_or_default();
            let is_ac = hid == AC_ID || cid == AC_ID;
            let by_id = BATTERY_IDS.contains(&hid.as_str()) || BATTERY_IDS.contains(&cid.as_str());
            let by_method = self.it.child(dev, "_BST").is_some();
            let path = self.it.path(dev);
            if is_ac && self.ac_node.is_none() { self.say(format!("adaptador {} {}", short(&path), hid)); self.ac_node = Some(path); continue; }
            if (by_id || by_method) && self.bats.len() < MAX_BATTERIES {
                self.it.host.trace = Some(Vec::new());
                let sta = self.sta(&path);
                let trace = self.it.host.trace.take().unwrap_or_default().join(" ");
                self.say(format!("bateria {} {}{} _STA={:x}", short(&path), if hid.is_empty() { "?" } else { &hid }, if by_id { "" } else { " (so por _BST)" }, sta));
                self.bats.push(Bat { path, present: true, info: Info::default(), info_ok: false, raw_info: Vec::new(), raw_bst: Vec::new(), sta_trace: trace, forced: false });
            } else if self.ac_node.is_none() && self.it.child(dev, "_PSR").is_some() {
                self.say(format!("adaptador {} (so por _PSR)", short(&path)));
                self.ac_node = Some(path);
            }
        }
        if self.bats.is_empty() { self.say("sem bateria ACPI".into()); }
        if self.ac_node.is_none() { self.say("sem adaptador ACPI0003/_PSR: tomada deduzida do _BST".into()); }
        else { self.ac = self.read_ac(true); }
    }

    fn read_ac(&mut self, log: bool) -> Option<bool> {
        let p = format!("{}._PSR", self.ac_node.clone()?);
        match self.call(&p, &[]) {
            Ok(v) => Some(self.it.int(&v) != 0),
            Err(e) => { if log { self.say(format!("_PSR erro: {}", e)); } None }
        }
    }

    fn read_info(&mut self, i: usize, log: bool) {
        let p = self.bats[i].path.clone();
        let r = match self.pkg_vals(&format!("{}._BIX", p)) {
            Ok(v) if v.len() > 3 => Info::parse(&self.ints(&v), true).map(|inf| (inf, v, true)),
            bix => {
                if let Err(e) = &bix { if log && e != "nao existe" { self.say(format!("_BIX erro: {}", e)); } }
                match self.pkg_vals(&format!("{}._BIF", p)) {
                    Ok(v) if v.len() > 2 => Info::parse(&self.ints(&v), false).map(|inf| (inf, v, false)),
                    Ok(_) => { if log { self.say("_BIF curto".into()); } None }
                    Err(e) => { if log { self.say(format!("_BIF erro: {}", e)); } None }
                }
            }
        };
        if let Some((info, vals, bix)) = r {
            // C25: textos do pacote: modelo, numero de serie (nao guardado), quimica e fabricante
            let o = bix as usize * 7;
            let txt = |k: usize| vals.get(k + o).and_then(|v| match v { Val::Str(s) => Some(s.trim().chars().take(40).collect::<String>()), _ => None }).unwrap_or_default();
            if i == 0 { self.names = (txt(9), txt(12), txt(11)); }
            let mut raw = self.ints(&vals);
            raw.truncate(9);
            let b = &mut self.bats[i];
            b.info = info;
            b.info_ok = info.design != 0 || info.full != 0;
            b.raw_info = raw;
        }
    }

    fn read_bst(&mut self, i: usize) -> Result<Bst, String> {
        let p = format!("{}._BST", self.bats[i].path);
        let v = self.pkg_ints(&p)?;
        self.bats[i].raw_bst = v.iter().copied().take(4).collect();
        Bst::parse(&v).ok_or_else(|| "_BST curto".into())
    }

    /// Le `_STA`/`_BIX`/`_BIF`/`_BST` de todas as baterias e recalcula. Devolve true se a leitura publicada mudou.
    fn refresh(&mut self, first: bool) -> bool {
        let now = self.it.host.hw.now_ms();
        self.next_bst = now + BST_EVERY_MS;
        let mut units = Vec::new();
        let mut err: Option<String> = None;
        let mut any_present = false;
        for i in 0..self.bats.len() {
            let p = self.bats[i].path.clone();
            let sta = self.sta(&p);
            let present = sta == u64::MAX || sta & 0x10 != 0;
            self.bats[i].present = present;
            // `_STA` diz ausente: o AML pode estar rodando sem parte do ambiente (PCI_Config, memoria do PCH...), entao confere o `_BST`;
            // so vale se vier com dado inteiro valido (restante e tensao diferentes de zero).
            if !self.bats[i].info_ok || now >= self.next_info { self.read_info(i, first); }
            if first && i == 0 { self.it.host.trace = Some(Vec::new()); }
            let rb = self.read_bst(i);
            if first && i == 0 { self.bst_trace = self.it.host.trace.take().unwrap_or_default().join(" "); }
            match rb {
                Ok(b) => {
                    let ok = present || (b.remaining != 0 && b.remaining != UNKNOWN as u32 && b.volt != 0 && evaluate(&[(self.bats[i].info, b)], None).is_ok());
                    if ok {
                        if !present && !self.bats[i].forced { let m = format!("_STA={:x} diz ausente, mas o _BST tem dado valido: usando", sta); self.say(m.clone()); self.evt(m); }
                        self.bats[i].forced = !present;
                        any_present = true;
                        units.push((self.bats[i].info, b));
                    } else { self.bats[i].forced = false; }
                }
                Err(e) => { if present && err.is_none() { err = Some(e); } }
            }
        }
        if now >= self.next_info { self.next_info = now + INFO_EVERY_MS; }
        if self.bats.is_empty() || !any_present {
            let had = self.reading.is_some();
            self.reading = None; self.fails = 0; self.units.clear(); self.last_err.clear();
            if had { self.evt("bateria ausente (_STA)".into()); }
            return had;
        }
        if units.is_empty() { return self.fail(err.unwrap_or_else(|| "sem leitura".into())); }
        self.units = units;
        self.recompute(first)
    }

    /// Reavalia com os ultimos pacotes e a tomada atual (tambem usado quando so a tomada mudou).
    fn recompute(&mut self, first: bool) -> bool {
        match evaluate(&self.units, self.ac) {
            Ok(mut r) => {
                smooth(self.reading.as_ref(), &mut r);
                self.fails = 0;
                self.last_err.clear();
                let prev = self.reading.clone();
                if first || prev.as_ref().map_or(true, |o| o.state != r.state || o.ac != r.ac) {
                    let m = format!("BAT {}% {} AC={} taxa={} rest={} cheia={} projeto={} {}mV", r.pct, r.state.label(), r.ac.map_or("?", |a| if a { "1" } else { "0" }), r.rate, r.remaining, r.full, r.design, r.volt_mv);
                    if first { self.say(m.clone()); }
                    self.evt(m);
                }
                let changed = prev.as_ref() != Some(&r);
                self.reading = Some(r);
                changed
            }
            Err(why) => self.fail(why.into()),
        }
    }

    fn fail(&mut self, why: String) -> bool {
        self.fails += 1;
        if self.fails == 1 || self.last_err != why { self.evt(format!("falha {}: {}", self.fails, why)); }
        if self.fails == 1 && self.log.len() < 36 && !self.ready { self.say(format!("leitura invalida: {}", why)); }
        self.last_err = why;
        if self.fails >= MAX_FAILS && self.reading.is_some() { self.reading = None; self.evt("leitura descartada: icone some".into()); return true; }
        false
    }

    /// Chamar com frequencia (a cada volta do laco serve; so trabalha nos prazos). Devolve true se a leitura mudou.
    pub fn poll(&mut self) -> bool {
        self.polls = self.polls.wrapping_add(1);
        let now = self.it.host.hw.now_ms();
        let mut changed = false;
        if self.ac_node.is_some() && now >= self.next_ac {
            self.next_ac = now + AC_EVERY_MS;
            if let Some(a) = self.read_ac(false) {
                if self.ac != Some(a) {
                    self.ac = Some(a);
                    self.evt(format!("tomada {}", if a { "ligada" } else { "desligada" }));
                    // o estado aparece na hora; o `_BST` e relido ja e de novo depois (alguns firmwares demoram a atualizar)
                    if !self.units.is_empty() { changed |= self.recompute(false); }
                    self.next_bst = now;
                    self.pending = alloc::vec![now + 1_500, now + 5_000];
                }
            }
        }
        let due = self.pending.iter().any(|&t| now >= t);
        if due { self.pending.retain(|&t| now < t); }
        if due || now >= self.next_bst { changed |= self.refresh(false); }
        if self.dump2_at != 0 && now >= self.dump2_at { self.dump2_at = 0; self.dump_ec(); }
        self.it.host.notifies.clear();
        changed
    }

    /// Despeja os 256 registradores do EC (so leitura, comando 0x80) para o diagnostico; `None` se o EC nao responde.
    fn dump_ec(&mut self) {
        if !self.it.host.ec_ok { return; }
        let mut v = Vec::with_capacity(256);
        for r in 0..=255u8 { match self.it.host.ec_read(r) { Some(b) => v.push(b), None => return } }
        self.ec_dumps.push(v);
    }

    /// Dois despejos do EC (na partida e ~20 s depois): o que mudou entre eles e tensao/corrente/carga.
    /// C3.132: quantos despejos do EC existem (sem montar o relatorio inteiro).
    pub fn ec_dump_count(&self) -> usize { self.ec_dumps.len() }

    pub fn ec_report(&self) -> String {
        let mut a = String::from("registradores do EC (16 por linha; 2o despejo ~20 s depois; * = linha mudou)\n");
        for (k, d) in self.ec_dumps.iter().enumerate() {
            a.push_str(&format!("despejo {}\n", k + 1));
            for (row, c) in d.chunks(16).enumerate() {
                let changed = k > 0 && self.ec_dumps[0].chunks(16).nth(row) != Some(c);
                a.push_str(&format!("{:02x}:{}{}\n", row * 16, c.iter().map(|x| format!("{:02x}", x)).collect::<String>(), if changed { " *" } else { "" }));
            }
        }
        if self.ec_dumps.is_empty() { a.push_str("(EC sem resposta)\n"); }
        a
    }

    /// Diagnostico do AML da primeira bateria: onde moram `ECOK`/`MBTS`, bytes de `_REG`, `_STA` e do comeco do `_BST`.
    pub fn aml_report(&self) -> String {
        let Some(b) = self.bats.first() else { return String::from("sem bateria\n") };
        let hex = |v: Vec<u8>, cap: usize| v.iter().take(cap).map(|x| format!("{:02x}", x)).collect::<String>();
        let mut a = String::new();
        for c in ["\\_SB_.ECOK", "\\ECOK", "\\_SB_.PCI0.ECOK", "\\_SB_.PCI0.LPCB.ECOK"] { if self.it.find(c).is_some() { a.push_str(&format!("{}: {}\n", c, self.it.describe(c))); } }
        let ecok = format!("{}.ECOK", self.ec_path);
        let mbts = format!("{}.MBTS", self.ec_path);
        for c in [&ecok, &mbts] { a.push_str(&format!("{}: {}\n", c, self.it.describe(c))); }
        for (p, cap) in [(format!("{}._REG", self.ec_path), 200usize), (format!("{}._STA", b.path), 60), (format!("{}._BST", b.path), 90)] {
            match self.it.method_bytes(&p) { Some(v) => a.push_str(&format!("{} ({} bytes{}): {}\n", short(&p), v.len(), if v.len() > cap { ", cortado" } else { "" }, hex(v, cap))), None => a.push_str(&format!("{}: nao e metodo\n", short(&p))) }
        }
        a
    }

    /// Para o icone da barra de status: `(percentual, raio)`; `None` = sem bateria/sem leitura confiavel.
    pub fn icon(&self) -> Option<(u8, bool)> { self.reading.as_ref().map(|r| r.icon()) }

    /// Uma linha para o Monitor do Sistema.
    pub fn summary(&self) -> String {
        match &self.reading {
            Some(r) => {
                let t = r.minutes.map_or(String::new(), |m| format!(" ~{}h{:02}", m / 60, m % 60));
                format!("{}% {} AC={} {}mV{}{}", r.pct, r.state.label(), r.ac.map_or("?", |a| if a { "sim" } else { "nao" }), r.volt_mv, t, if r.critical { " CRITICA" } else { "" })
            }
            None if self.bats.is_empty() => "sem bateria ACPI".into(),
            None if self.last_err.is_empty() => "sem bateria (_STA)".into(),
            None => format!("sem leitura: {}", self.last_err),
        }
    }

    /// Texto de diagnostico (cabe em `max` bytes, o ramfs aceita ~2 KiB): inicializacao, valores crus, eventos recentes.
    pub fn report(&self, max: usize) -> String {
        let mut a = String::new();
        let put = |a: &mut String, l: &str| { if a.len() + l.len() + 1 <= max { a.push_str(l); a.push('\n'); } };
        for l in &self.log { put(&mut a, l); }
        put(&mut a, &format!("agora: {} (falhas seguidas {})", self.summary(), self.fails));
        for (i, b) in self.bats.iter().enumerate() {
            let h = |v: &[u64]| v.iter().map(|x| format!("{:x}", x)).collect::<Vec<_>>().join(" ");
            put(&mut a, &format!("BAT{} presente={} info(projeto,cheia)={},{} BIX/BIF=[{}] BST=[{}]", i, b.present, b.info.design, b.info.full, h(&b.raw_info), h(&b.raw_bst)));
        }
        for (i, b) in self.bats.iter().enumerate() {
            if !b.sta_trace.is_empty() { put(&mut a, &format!("acessos do _STA{}: {}", i, b.sta_trace.chars().take(330).collect::<String>())); }
        }
        if !self.reg_trace.is_empty() { put(&mut a, &format!("acessos do _REG: {}", self.reg_trace.chars().take(200).collect::<String>())); }
        if !self.bst_trace.is_empty() { put(&mut a, &format!("acessos do 1o _BST: {}", self.bst_trace.chars().take(260).collect::<String>())); }
        if !self.ev.is_empty() { put(&mut a, "eventos:"); }
        for l in &self.ev { put(&mut a, &format!("  {}", l)); }
        a
    }
}
