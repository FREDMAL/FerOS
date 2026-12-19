//! Ponte entre o driver de bateria (`amlcore::battery`) e o hardware real (syscalls filtrados do kernel).
//! Independente dos botoes fisicos: liga sozinho no boot, so fala com o EC (portas 0x62/0x66) e le a memoria ACPI.
//! Grava o diagnostico em `/downloads/bateria.txt` (< 2 KiB, limite do ramfs). Se a partida anterior travou no meio (o arquivo
//! ainda diz "iniciando"), NAO tenta de novo e avisa no Monitor.
use alloc::{string::String, vec::Vec};
use amlcore::battery::BatteryDriver;
use amlcore::engine::Hw;
use fer_rt::sys;

const LOG: &str = "/downloads/bateria.txt";
const START_MARK: &str = "iniciando o driver de bateria";

/// Hardware da bateria: SO o EC. Qualquer outra porta (PM1, GPE, SMI, 0x80...) e recusada aqui, alem do filtro do kernel;
/// memoria so leitura de regioes ACPI (nunca GPIO, nunca escrita).
pub struct BatHw;
impl Hw for BatHw {
    fn io(&mut self, port: u16, width: u8, write: Option<u32>) -> Option<u32> {
        if port != 0x62 && port != 0x66 { return None; }
        let r = sys::acpi_io(port, width, write);
        (r >= 0).then_some(r as u32)
    }
    fn mem(&mut self, addr: u64, bits: u32, write: Option<u64>) -> Option<u64> {
        if write.is_some() { return None; }
        // EMEM: janela de memoria do EC (presenca, tensao, carga...). Leitura de 1/2/4 bytes pelo syscall filtrado; 64 bits = 2 leituras.
        if (0xFE70_8000..0xFE70_9000).contains(&addr) {
            let rd = |a: u64, w: u8| { let r = sys::acpi_mmio_read(a, w); (r >= 0).then_some(r as u64 & 0xFFFF_FFFF) };
            return match bits { 8 => rd(addr, 1), 16 => rd(addr, 2), 32 => rd(addr, 4), 64 => Some(rd(addr, 4)? | rd(addr + 4, 4)? << 32), _ => None };
        }
        let n = (bits / 8).clamp(1, 8) as usize;
        let mut b = [0u8; 8];
        if sys::acpi_mem(addr, &mut b[..n]) < 0 { return None; }
        Some(u64::from_le_bytes(b))
    }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
    fn progress(&mut self, lines: &[String]) {
        let mut a = String::from("(parcial: se nao passar disso, travou aqui)\n");
        for l in lines { if a.len() + l.len() + 1 < 1990 { a.push_str(l); a.push('\n'); } }
        crate::arq::save_text(LOG, &a);
    }
}

pub struct Bateria {
    drv: Option<BatteryDriver<BatHw>>,
    status: String,
    last_save: u64,
    dirty: bool,
    ec_n: usize,
}

impl Bateria {
    pub const fn new() -> Bateria { Bateria { drv: None, status: String::new(), last_save: 0, dirty: false, ec_n: 0 } }

    /// Liga o driver (uma vez). Devolve o texto de estado.
    pub fn start(&mut self) -> String {
        if self.drv.is_some() { return "driver de bateria ja esta ligado".into(); }
        if crate::arq::load_text(LOG).map_or(false, |t| t.starts_with(START_MARK) || t.starts_with("(parcial")) {
            self.status = "PULADO: a partida anterior travou ao carregar o AML (veja bateria.txt)".into();
            crate::arq::save_text(LOG, "pulado: a partida anterior travou; apague este arquivo para tentar de novo\n");
            return self.status.clone();
        }
        let raw = crate::botoes::read_tables();
        let Some(dsdt) = raw.iter().find(|(s, _)| s == b"DSDT") else { self.status = "sem DSDT: sem driver de bateria".into(); return self.status.clone() };
        let mut order: Vec<&[u8]> = alloc::vec![&dsdt.1[..]];
        for (s, d) in &raw { if s == b"SSDT" || s == b"PSDT" { order.push(d); } }
        fer_rt::println!("[bateria] ligando o driver ACPI");
        crate::arq::save_text(LOG, &alloc::format!("{} (se este texto nao mudar, travou ao carregar o AML)\n", START_MARK));
        let drv = BatteryDriver::probe(&order, BatHw);
        for l in &drv.log { fer_rt::println!("[bateria] {}", l); }
        self.status = drv.summary();
        self.drv = Some(drv);
        self.last_save = 0;
        self.dirty = true;
        self.save(true);
        if let Some(d) = self.drv.as_ref() { crate::arq::save_text("/downloads/bateria-aml.txt", &d.aml_report()); }
        self.status.clone()
    }

    /// Chamar a cada volta do laco principal (o driver so trabalha nos prazos dele).
    pub fn poll(&mut self) {
        let Some(d) = self.drv.as_mut() else { return };
        if d.poll() { self.dirty = true; fer_rt::println!("[bateria] {}", d.summary()); }
        // despejo do EC (1 na partida, 1 depois de ~20 s): grava quando o segundo aparece
        // C3.132: so conta os despejos (antes montava o relatorio inteiro do EC a cada volta do laco so para contar)
        let n = d.ec_dump_count();
        if n != self.ec_n { self.ec_n = n; crate::arq::save_text("/downloads/bateria-ec.txt", &d.ec_report()); }
        self.save(false);
    }

    /// C25: o detalhe para Configurações → Bateria e o testador do Monitor (capacidades em mWh).
    pub fn detail(&self) -> Option<fer_rt::acpi_protocol::BatteryDetail> {
        use amlcore::battery::PowerState;
        let r = self.drv.as_ref()?.reading.as_ref()?;
        Some(fer_rt::acpi_protocol::BatteryDetail {
            pct: r.pct, state: match r.state { PowerState::Discharging => 0, PowerState::Charging => 1, PowerState::Full => 2, PowerState::Idle => 3 },
            ac: r.ac, critical: r.critical, count: r.count, minutes: r.minutes, volt_mv: r.volt_mv, power_mw: r.power_mw(),
            remaining_mwh: r.to_mwh(r.remaining), full_mwh: r.to_mwh(r.full), design_mwh: r.to_mwh(r.design), design_mv: r.design_mv, cycles: r.cycles,
        })
    }
    /// C25: `modelo\tfabricante\tquímica` (vazio = o firmware não informa).
    pub fn names(&self) -> String {
        let Some(d) = self.drv.as_ref() else { return String::new() };
        alloc::format!("{}\t{}\t{}", d.names.0, d.names.1, d.names.2)
    }

    /// `(percentual, carregando/na tomada)` para o icone; `None` = sem bateria ou sem leitura confiavel (o icone some).
    pub fn icon(&self) -> Option<(u8, bool)> { self.drv.as_ref().and_then(|d| d.icon()) }

    fn save(&mut self, force: bool) {
        let Some(d) = self.drv.as_ref() else { return };
        let now = sys::time_ms();
        if !(force || (self.dirty && now.wrapping_sub(self.last_save) >= 2000)) { return; }
        self.dirty = false;
        self.last_save = now;
        let head = alloc::format!("Fer {} — bateria (driver ACPI)\n", env!("CARGO_PKG_VERSION"));
        let body = d.report(1990usize.saturating_sub(head.len()));
        crate::arq::save_text(LOG, &alloc::format!("{}{}", head, body));
    }
}
