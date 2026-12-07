//! Ponte entre o motor ACPI (`amlcore::engine`) e o hardware real (syscalls filtrados do kernel), mais o log de diagnostico.
//! O motor so liga quando o usuario toca em Ajustes -> Som -> "Botoes fisicos (experimental)". Grava `/downloads/botoes-1.txt`
//! (inicializacao) e `/downloads/botoes-2.txt` (eventos recentes), cada um com menos de 2 KiB (limite do ramfs).
use alloc::{format, string::String, vec::Vec};
use amlcore::engine::{Btn, Engine, Hw};
use fer_rt::sys;

pub struct GuiHw;
impl Hw for GuiHw {
    fn io(&mut self, port: u16, width: u8, write: Option<u32>) -> Option<u32> {
        let r = sys::acpi_io(port, width, write);
        (r >= 0).then_some(r as u32)
    }
    fn mem(&mut self, addr: u64, bits: u32, write: Option<u64>) -> Option<u64> {
        if (0xFDAC_0000..0xFDB0_0000).contains(&addr) {
            if bits != 32 { return None; }
            let r = sys::acpi_mmio(addr, write.map(|v| v as u32));
            return (r >= 0).then_some(r as u64);
        }
        if write.is_some() { return None; } // memoria ACPI e so leitura: o motor guarda as escritas numa copia local
        let n = (bits / 8).clamp(1, 8) as usize;
        let mut b = [0u8; 8];
        if sys::acpi_mem(addr, &mut b[..n]) < 0 { return None; }
        Some(u64::from_le_bytes(b))
    }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
    fn progress(&mut self, lines: &[String]) {
        let mut a = String::from("(parcial: se nao passar disso, travou aqui)\n");
        for l in lines { if a.len() + l.len() + 1 < 1990 { a.push_str(l); a.push('\n'); } }
        crate::arq::save_text("/downloads/botoes-1.txt", &a);
    }
}

pub struct Botoes {
    /// C3.125: por onde os botoes de volume chegam (diagnostico em botoes-1.txt).
    pub volume_via: &'static str,
    eng: Option<Engine<GuiHw>>,
    last_poll: u64,
    last_save: u64,
    pub status: String,
}

pub(crate) fn read_tables() -> Vec<([u8; 4], Vec<u8>)> {
    let mut raw = Vec::new();
    for i in 0..64u32 {
        let r = sys::acpi_list(i);
        if r < 0 { break; }
        let (sig, len) = ((r as u64 & 0xFFFF_FFFF) as u32, (r as u64 >> 32) as usize);
        let mut data = Vec::new();
        if len <= (2 << 20) {
            let (mut off, mut buf) = (0usize, [0u8; 4096]);
            while off < len { let n = sys::acpi_read(i, off as u32, &mut buf); if n <= 0 { break; } data.extend_from_slice(&buf[..n as usize]); off += n as usize; }
        }
        raw.push((sig.to_le_bytes(), data));
    }
    raw
}

impl Botoes {
    pub const fn new() -> Botoes { Botoes { volume_via: "teclado do firmware (motor ACPI ainda nao ligado)", eng: None, last_poll: 0, last_save: 0, status: String::new() } }
    /// C3.125: antes de desligar: `\_S5_` avaliado pelo AML e `\_PTS(5)`. `None` sem o motor (o kernel procura na DSDT).
    pub fn prepare_s5(&mut self) -> Option<(u8, u8)> { let r = self.eng.as_mut()?.prepare_s5(); self.save(true); r }
    /// Liga sozinho no boot: motor + modo ACPI (SCI_EN). Se a partida anterior travou no meio (o arquivo de progresso ainda diz
    /// "iniciando"), NAO tenta de novo (evita travar todo boot) e avisa no Monitor.
    pub fn auto(&mut self) -> String {
        if crate::arq::load_text("/downloads/botoes-1.txt").map_or(false, |t| t.starts_with("iniciando o motor")) {
            self.status = "automatico PULADO: a partida anterior travou ao carregar o AML (veja botoes-1.txt)".into();
            crate::arq::save_text("/downloads/botoes-1.txt", "pulado: a partida anterior travou; apague este arquivo para tentar de novo\n");
            return self.status.clone();
        }
        let m = self.start();
        let keep_legacy = crate::arq::load_text("/downloads/sem-acpi.txt").is_some();
        if let Some(e) = self.eng.as_mut() {
            let r = if keep_legacy { "modo ACPI NAO ligado: /downloads/sem-acpi.txt existe (volume pelo teclado do firmware; botao de energia nao funciona)".into() } else { e.set_acpi_mode(true) };
            e.sci_en = if r.contains("SCI_EN=1") { 1 } else { e.sci_en };
            fer_rt::println!("[botoes] {}", r);
            // C3.135.1: o modo ACPI FICA ligado (como na C3.119, em que o botao de energia funcionava). A C3.125 desfazia o
            // SCI_EN quando nao achava pinos de volume pelo GPIO; com SCI_EN=0 o firmware trata o botao de energia por SMI e
            // este motor nao o enxerga mais (nem PM1_STS.PWRBTN, nem Notify(PWRB, 0x80)): o botao de energia parava de
            // bloquear. Quem preferir o volume pelo teclado do firmware cria /downloads/sem-acpi.txt.
            if e.sci_en == 1 && !e.volume_pins_ok() {
                self.volume_via = "sem pinos de volume pelo GPIO (modo ACPI mantido pelo botao de energia; crie /downloads/sem-acpi.txt para o volume pelo teclado do firmware)";
            } else if e.sci_en == 1 {
                self.volume_via = "GPIO (pinos de volume do AML)";
            } else {
                self.volume_via = "teclado do firmware (modo ACPI desligado)";
            }
            fer_rt::println!("[botoes] volume chega por: {}", self.volume_via);
            self.save(true);
        }
        m
    }

    /// Liga o motor (uma vez). Devolve o texto de estado.
    pub fn start(&mut self) -> String {
        if self.eng.is_some() { return "Motor dos botões já está ligado".into(); }
        let raw = read_tables();
        let Some(dsdt) = raw.iter().find(|(s, _)| s == b"DSDT") else { self.status = "sem DSDT: não dá para ligar".into(); return self.status.clone() };
        let mut order: Vec<&[u8]> = alloc::vec![&dsdt.1[..]];
        for (s, d) in &raw { if s == b"SSDT" || s == b"PSDT" { order.push(d); } }
        let fadt: &[u8] = raw.iter().find(|(s, _)| s == b"FACP").map(|(_, d)| &d[..]).unwrap_or(&[]);
        fer_rt::println!("[botoes] ligando o motor ACPI");
        crate::arq::save_text("/downloads/botoes-1.txt", "iniciando o motor (se este texto nao mudar, travou ao carregar o AML)\n");
        let eng = Engine::start(&order, fadt, GuiHw);
        for l in &eng.log { fer_rt::println!("[botoes] {}", l); }
        let resumo = eng.log.iter().find(|l| l.starts_with("GPIO:")).cloned().unwrap_or_default();
        self.status = format!("Ligado ({}). Aperte os botões; o log está em /downloads/botoes-1.txt e botoes-2.txt", resumo);
        self.eng = Some(eng);
        self.last_save = 0;
        self.save(true);
        self.status.clone()
    }

    /// Chamar a cada volta do laco principal; faz uma rodada a cada ~25 ms e devolve botoes (0 energia, 1 vol+, 2 vol-).
    pub fn poll(&mut self, now: u64, out: &mut Vec<u8>) {
        let Some(e) = self.eng.as_mut() else { return };
        if now.wrapping_sub(self.last_poll) >= 25 {
            self.last_poll = now;
            e.poll();
            for b in e.events.drain(..) {
                fer_rt::println!("[botoes] botao {:?}", b);
                match b { Btn::Power => out.push(0), Btn::VolUp => out.push(1), Btn::VolDown => out.push(2), Btn::Other(c) => fer_rt::println!("[botoes] codigo desconhecido {:#x}", c) }
            }
            for l in &e.ev { let _ = l; }
        }
        self.save(false);
    }

    fn save(&mut self, force: bool) {
        let Some(e) = self.eng.as_mut() else { return };
        let now = sys::time_ms();
        // C18: so grava se o motor anotou algo novo (antes regravava os dois arquivos a cada 2 s; cada gravacao para a
        // interface enquanto o trabalhador de arquivos do kernel atende)
        if !force && (!e.dirty || now.wrapping_sub(self.last_save) < 2000) { return; }
        e.dirty = false;
        self.last_save = now;
        let mut a = format!("Fer {} — botoes (motor ACPI)\nvolume chega por: {}\n", env!("CARGO_PKG_VERSION"), self.volume_via);
        for l in &e.log { if a.len() + l.len() + 1 < 1990 { a.push_str(l); a.push('\n'); } }
        crate::arq::save_text("/downloads/botoes-1.txt", &a);
        let mut b = format!("eventos (rodadas {}, mais recentes no fim)\n", e.polls);
        let mut keep: Vec<&String> = Vec::new();
        let mut size = b.len();
        for l in e.ev.iter().rev() { if size + l.len() + 1 > 1990 { break; } size += l.len() + 1; keep.push(l); }
        for l in keep.into_iter().rev() { b.push_str(l); b.push('\n'); }
        crate::arq::save_text("/downloads/botoes-2.txt", &b);
    }
}
