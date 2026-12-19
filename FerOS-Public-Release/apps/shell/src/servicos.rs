//! C21: **serviços supervisionados**. A interface lança os serviços (bateria e botões, rede, mídia) como processos
//! comuns e os vigia: se um cai, ele é recriado sozinho em frações de segundo (regra em `fer_core::supervisor`) e a
//! interface continua respondendo. Aqui ficam o cliente do `acpi-svc` e a vigia.
use alloc::string::String;
use fer_core::shell::Shell;
use fer_core::supervisor::{Supervised, Verdict};
use fer_rt::acpi_protocol as ap;
use fer_rt::{app_protocol, println, sys};

/// Número do programa no catálogo do kernel (`kernel/src/runtime/process.rs::PROG_ACPI`).
pub const PROG_ACPI: u32 = 24;
/// FS (diagnósticos em /downloads) | IPC | PCI (as syscalls filtradas de ACPI).
pub const ACPI_CAPS: u32 = 1 | 2 | 128;

/// `fer.test.crash=acpi,net,media` no cmdline do kernel: o teste de auto-recuperação manda esses serviços caírem de
/// propósito alguns segundos depois de subirem (`tools/qemu/test-selfheal.py`). Vazio fora do teste.
pub fn crash_test_list() -> String {
    let mut b = [0u8; 1024];
    let n = sys::boot_info(&mut b);
    if n <= 0 { return String::new(); }
    let t = String::from_utf8_lossy(&b[..(n as usize).min(b.len())]).into_owned();
    t.lines().find_map(|l| l.strip_prefix("cmdline="))
        .and_then(|c| c.split_whitespace().find_map(|w| w.strip_prefix("fer.test.crash=")).map(String::from))
        .unwrap_or_default()
}

/// Avisa a quem o serviço caiu e o que vai acontecer (log serial e Monitor).
pub fn report(shell: &mut Shell, name: &str, v: Verdict, now: u64) {
    match v {
        Verdict::Scheduled { at_ms } => println!("[supervisor] {} caiu; recriando em {} ms", name, at_ms.saturating_sub(now)),
        Verdict::Cooling { until_ms } => { println!("[supervisor] {} caiu varias vezes seguidas; nova tentativa em {} s", name, until_ms.saturating_sub(now) / 1000); shell.notify(alloc::format!("{}: caiu várias vezes; nova tentativa em 2 min", name)); }
        Verdict::GaveUp => { println!("[supervisor] {} caiu demais desde o boot; desisti", name); shell.notify(alloc::format!("{}: desligado depois de cair muitas vezes", name)); }
        Verdict::Fine => {}
    }
}

/// Cliente do `acpi-svc`: bateria e botões físicos fora da interface.
pub struct Acpi {
    pub ep: Option<u32>,
    pub sup: Supervised,
    pub battery: Option<(u8, bool)>,
    /// C25: o detalhe da bateria (saúde, ciclos, consumo) e os nomes (`modelo\tfabricante\tquímica`) novos.
    pub detail: Option<ap::BatteryDetail>,
    pub names: Option<String>,
    test_crash_at: u64,
}

impl Acpi {
    pub fn new() -> Acpi { Acpi { ep: None, sup: Supervised::new("acpi-svc"), battery: None, detail: None, names: None, test_crash_at: 0 } }

    /// Lança (ou relança) o serviço e manda o "eu sou o seu pai". Nunca espera.
    pub fn start(&mut self) -> bool {
        match sys::spawn(PROG_ACPI, ACPI_CAPS, app_protocol::TO_PARENT) {
            Ok((ep, pid)) => {
                self.ep = Some(ep);
                crate::ipc::set_acpi_ep(ep);
                self.sup.started(pid);
                let _ = sys::send(ep, app_protocol::KIND_PARENT, &[app_protocol::VERSION]);
                println!("[fer] acpi-svc lancado (pid {}, endpoint {}): bateria e botoes fora da interface", pid, ep);
                true
            }
            Err(e) => { println!("[fer] sem acpi-svc (spawn errno {}): sem bateria nem botoes fisicos", e); self.ep = None; false }
        }
    }

    /// `fer.test.crash=acpi`: manda o serviço cair `after_ms` depois de subir (teste de auto-recuperação).
    pub fn arm_crash_test(&mut self, at_ms: u64) { self.test_crash_at = at_ms; }

    /// A cada volta: mensagens do serviço (bateria, botões, estado) e a vigia. Botões apertados vão para `pressed`.
    pub fn poll(&mut self, shell: &mut Shell, now: u64, pressed: &mut alloc::vec::Vec<u8>) {
        while let Some(m) = crate::ipc::next_acpi() {
            let (k, p) = crate::ipc::parts(&m);
            match k {
                ap::K_BATTERY => { self.battery = ap::decode_battery(p); if self.battery.is_none() { self.detail = None; } }
                ap::K_BATTERY_INFO => self.detail = ap::BatteryDetail::decode(p),
                ap::K_BATTERY_NAME => self.names = Some(String::from_utf8_lossy(p).into_owned()),
                ap::K_BUTTON if !p.is_empty() => pressed.push(p[0]),
                ap::K_STATUS => println!("[acpi-svc] {}", String::from_utf8_lossy(p)),
                _ => {}
            }
        }
        if self.test_crash_at != 0 && now >= self.test_crash_at {
            self.test_crash_at = 0;
            if let Some(ep) = self.ep { println!("[supervisor] teste: derrubando o acpi-svc de proposito"); let _ = sys::send(ep, ap::K_CRASH_TEST, &[]); }
        }
        // vigia: o kernel diz se o processo ainda vive (pids não se repetem)
        if let Some(pid) = self.sup.pid {
            if !sys::proc_alive(pid) {
                self.ep = None;
                crate::ipc::set_acpi_ep(0);
                let v = self.sup.died(now);
                report(shell, "acpi-svc (bateria e botões)", v, now);
            }
        }
        if self.sup.pid.is_none() && self.sup.due(now) {
            let t0 = sys::time_ms();
            if self.start() { println!("[supervisor] acpi-svc recriado em {} ms depois da queda ({}a vez)", t0.saturating_sub(self.sup.fell_at), self.sup.restarts); }
            else { let v = self.sup.died(now); report(shell, "acpi-svc", v, now); }
        }
    }

    /// Antes de desligar: `\_S5_` pelo AML (espera a resposta até 400 ms; sem o serviço, o kernel procura na DSDT).
    pub fn prepare_s5(&mut self) -> Option<(u8, u8)> {
        let ep = self.ep?;
        // C27: pedido pela ida do acpi-svc, com o lugar da resposta reservado na volta da interface
        if fer_rt::rodovia::pedir(ep, ap::K_PREPARE_S5, &[]) < 0 { return None; }
        let t0 = sys::time_ms();
        while sys::time_ms().saturating_sub(t0) < 400 {
            crate::ipc::pump();
            while let Some(m) = crate::ipc::next_acpi() {
                let (k, p) = crate::ipc::parts(&m);
                if k == ap::K_S5 && p.len() >= 3 { return (p[0] == 1).then_some((p[1], p[2])); }
            }
            // a resposta acorda a espera na hora (antes: olhava a cada 2 ms)
            crate::ipc::wait(20_000, false);
        }
        None
    }
}
