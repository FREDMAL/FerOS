//! Registro de travadas: cada etapa do laço principal que passa de `LIMIT_MS` vira uma linha em `/downloads/travadas.txt`
//! ("quem travou a tela, quando e por quanto tempo"). Serve para achar a causa de congelamentos que só acontecem no aparelho.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::sys;

const LIMIT_MS: u64 = 120;
const MAX_LINES: usize = 80;
const FILE: &str = "/downloads/travadas.txt";
/// C3.132: etapas que passam de 25 ms (o que faz a volta passar de 33 ms e derruba quadros): as 30 mais recentes.
const FINE_MS: u64 = 25;
const FINE_LINES: usize = 30; // arquivo < 2 KiB (limite do ramfs)
const FINE_FILE: &str = "/downloads/travadas-curtas.txt";

pub struct Stalls { lines: Vec<String>, dirty: bool, last_save: u64, worst: u64, count: u32, events: Vec<(String, u64)>, fine: Vec<String>, fine_n: u32, fine_dirty: bool,
    /// C18: latencias medidas pelo kernel (trabalhador de arquivos, trava global, semaforos, portas): as mais recentes.
    lat: Vec<String>, lat_seq: u64, lat_total: u64,
    /// C27.3: há latências novas ainda não gravadas, e quando o arquivo foi gravado pela última vez.
    lat_dirty: bool, lat_saved: u64 }
/// C18: `/downloads/latencias.txt` (as linhas `[LAT]` que no QEMU saem no serial; no aparelho, so aqui).
const LAT_FILE: &str = "/downloads/latencias.txt";
const LAT_KEEP: usize = 40;
/// C27.3: o arquivo de latências é regravado no máximo a cada 60 s. Regravar a cada 3 s se alimentava sozinho: gravar
/// o arquivo num disco lento (o IDE do QEMU com KVM, um cartão SD) passava de 16 ms, o kernel anotava uma latência nova
/// por isso, e 3 s depois o arquivo era regravado de novo, para sempre (a interface ficava 99% ocupada gravando).
const LAT_SAVE_EVERY_MS: u64 = 60_000;
impl Stalls {
    pub fn new() -> Stalls { Stalls { lines: Vec::new(), dirty: false, last_save: 0, worst: 0, count: 0, events: Vec::new(), fine: Vec::new(), fine_n: 0, fine_dirty: false, lat: Vec::new(), lat_seq: 0, lat_total: 0, lat_dirty: false, lat_saved: 0 } }
    pub fn note(&mut self, what: &str, started: u64) {
        let now = sys::time_ms();
        let d = now.saturating_sub(started);
        if d >= FINE_MS {
            self.fine_n += 1;
            if self.fine.len() >= FINE_LINES { self.fine.remove(0); }
            self.fine.push(format!("{:>7.1} s  {:<28} {} ms", now as f32 / 1000.0, what, d));
            self.fine_dirty = true;
        }
        if d < LIMIT_MS { return; }
        // C18: tambem no serial (o arquivo so e gravado a cada 3 s e some num travamento de verdade)
        if self.count < 400 { fer_rt::println!("[fer] travada: {} {} ms", what, d); }
        self.count += 1;
        if self.events.len() < 32 { self.events.push((String::from(what), d)); }
        self.worst = self.worst.max(d);
        if self.lines.len() < MAX_LINES {
            self.lines.push(format!("{:>7.1} s  {:<28} {} ms", now as f32 / 1000.0, what, d));
            self.dirty = true;
        }
    }
    /// C18: busca as latencias novas do kernel; se houver, regrava `/downloads/latencias.txt`.
    fn pull_kernel_latencies(&mut self, now: u64) {
        let mut buf = [0u8; 4096];
        let n = sys::lat_read(&mut buf, self.lat_seq);
        if n > 0 { self.lat_dirty = true; }
        if !self.lat_dirty || (self.lat_saved != 0 && now.saturating_sub(self.lat_saved) < LAT_SAVE_EVERY_MS) {
            if n > 0 { self.absorb_latencies(&buf[..n as usize]); }
            return;
        }
        if n > 0 { self.absorb_latencies(&buf[..n as usize]); }
        self.lat_dirty = false;
        self.lat_saved = now.max(1);
        self.save_latencies();
    }
    fn absorb_latencies(&mut self, buf: &[u8]) {
        let text = core::str::from_utf8(buf).unwrap_or("");
        for l in text.lines() {
            let Some((num, msg)) = l.split_once('\t') else { continue };
            if let Ok(v) = num.parse::<u64>() { self.lat_seq = self.lat_seq.max(v); }
            self.lat_total += 1;
            if self.lat.len() >= LAT_KEEP { self.lat.remove(0); }
            self.lat.push(String::from(msg));
        }
    }
    fn save_latencies(&mut self) {
        let mut t = format!("Latencias medidas pelo kernel acima do limite (C18): a interface esperando arquivos > 16 ms, outros > 100 ms,
trava global > 16 ms, semaforos/portas > 16 ms. {} desde o boot; as {} mais recentes:
", self.lat_total, LAT_KEEP);
        for l in &self.lat { t.push_str(l); t.push('\n'); }
        crate::touch::save_text(LAT_FILE, &t);
    }

    /// Travadas novas desde a última chamada: `(etapa, ms)` (o supervisor de drivers as atribui aos drivers essenciais).
    pub fn take_events(&mut self) -> Vec<(String, u64)> { core::mem::take(&mut self.events) }
    /// Grava o arquivo (no máximo a cada 3 s, e só se houve novidade).
    pub fn flush(&mut self) {
        let now = sys::time_ms();
        if now.saturating_sub(self.last_save) < 3000 { return; }
        self.pull_kernel_latencies(now);
        if !self.dirty && !self.fine_dirty { return; }
        if self.fine_dirty {
            self.fine_dirty = false;
            let mut t = format!("Etapas do laco que passaram de {} ms (as {} mais recentes; {} no total desde o boot)\nquando      etapa                        duracao\n", FINE_MS, FINE_LINES, self.fine_n);
            for l in &self.fine { t.push_str(l); t.push('\n'); }
            crate::touch::save_text(FINE_FILE, &t);
        }
        if !self.dirty { self.last_save = now; return; }
        self.dirty = false;
        self.last_save = now;
        let mut t = format!("Travadas do laco principal (etapas que passaram de {} ms). {} no total, a pior de {} ms.\nquando      etapa                        duracao\n", LIMIT_MS, self.count, self.worst);
        for l in &self.lines { t.push_str(l); t.push('\n'); }
        crate::touch::save_text(FILE, &t);
    }
}

/// `timed!(stalls, "nome", expr)`: roda `expr` e anota se demorou.
macro_rules! timed {
    ($s:expr, $name:expr, $e:expr) => {{ let t0 = fer_rt::sys::time_ms(); let r = $e; $s.note($name, t0); r }};
}
pub(crate) use timed;
