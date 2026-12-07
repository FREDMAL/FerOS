//! Música de arquivos: varre `/usb/*` (pendrives) e `/musicas` atrás de `.mp3`/`.wav`, lê as tags aos poucos (um quadro nunca espera mais que
//! ~12 ms) e toca a faixa escolhida em fluxo: decodifica ~2 s à frente num anel que o driver HDA consome (`Som::set_stream`).
//! Arquivos de pendrive são lidos por pedaços (`Usb::u_read_at`); arquivos do kernel, inteiros para a RAM (o sistema de arquivos
//! do kernel só lê em sequência).
use crate::som::Som;
use crate::usb::Usb;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use hdacore::player::Ring;
use mp3core::diag::{self, Run};
use mp3core::{Audio, Mem, Source};
use fer_core::shell::{MusicTrack, Shell};
use fer_rt::sys;

const MAX_TRACKS: usize = 3000;
const MAX_DIRS: usize = 200;
const MAX_DEPTH: u8 = 6;
const BUDGET_MS: u64 = 12;
/// Depois de cada operação de varredura/miniatura, espera `PACE`× o tempo que ela levou antes da próxima (a tela fica livre ~75% do tempo).
const PACE: u64 = 3;
const AHEAD_SECS: f32 = 2.0;

// ───────────────────────── registro (/downloads/musica.txt) ─────────────────────────
static mut LOG: Vec<String> = Vec::new();
static mut LOG_DIRTY: bool = false;
static mut LOG_SAVED: u64 = 0;
fn note(msg: String) {
    unsafe {
        let l = &mut *core::ptr::addr_of_mut!(LOG);
        if l.len() < 120 { l.push(format!("{:>7.1} s  {}", sys::time_ms() as f32 / 1000.0, msg)); LOG_DIRTY = true; }
    }
}
/// Grava `/downloads/musica.txt` (no máximo a cada 3 s, só se houve novidade): o que a varredura achou e por que um arquivo não abriu.
pub fn flush_log() {
    unsafe {
        let now = sys::time_ms();
        if !LOG_DIRTY || now.saturating_sub(LOG_SAVED) < 3000 { return; }
        LOG_DIRTY = false;
        LOG_SAVED = now;
        let mut t = String::from("Musica de arquivos (varredura de pendrives e /musicas, abertura e reproducao)\n");
        for l in (*core::ptr::addr_of!(LOG)).iter() { t.push_str(l); t.push('\n'); }
        crate::touch::save_text("/downloads/musica.txt", &t);
    }
}

pub fn is_audio(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    (l.ends_with(".mp3") || l.ends_with(".wav") || l.ends_with(".flac") || l.ends_with(".ogg") || l.ends_with(".oga") || l.ends_with(".opus") || l.ends_with(".m4a") || l.ends_with(".aac") || l.ends_with(".weba") || l.ends_with(".mka")) && !l.starts_with("._")
}
fn stem(name: &str) -> String { name.rsplit_once('.').map_or(name, |x| x.0).to_string() }
fn join(dir: &str, name: &str) -> String { if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") } }

struct UsbSrc<'a> { usb: &'a mut Usb, path: &'a str, len: u64 }
impl Source for UsbSrc<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> { self.usb.u_read_at(self.path, off, buf).map_err(|_| ()) }
}

/// Um arquivo pronto para ler: inteiro na RAM, por pedaços do disco do sistema (`kf`, C22.5) ou por pedaços do pendrive.
/// `mem` é um `Rc` porque o arquivo pode ser o mesmo que o player de vídeo já leu (`crate::shared`).
struct Opened { path: String, mem: Option<Rc<Vec<u8>>>, len: u64, kf: Option<core::cell::RefCell<crate::kfile::KFile>> }
impl Opened {
    fn open(usb: &mut Usb, path: &str, size: u64) -> Option<Opened> {
        if let Some(v) = crate::shared::get(path) { let len = v.len() as u64; return Some(Opened { path: path.into(), mem: Some(v), len, kf: None }); }
        if crate::usb::is_usb_path(path) {
            let len = if size > 0 { size } else { usb.u_stat(path).ok()?.1 };
            return Some(Opened { path: path.into(), mem: None, len, kf: None });
        }
        // C22.5: arquivo do disco do sistema aos pedaços (antes: o arquivo inteiro para a RAM, 8 KiB por syscall, antes de
        // tocar o primeiro som; com o FerOS instalado, segundos de espera num vídeo ou música grande)
        let kf = crate::kfile::KFile::open(path)?;
        let len = mp3core::Source::len(&kf);
        Some(Opened { path: path.into(), mem: None, len, kf: Some(core::cell::RefCell::new(kf)) })
    }
    /// Como `run`, mas sem o pendrive à mão (uma tarefa de USB está em andamento): só arquivos já na RAM funcionam (`None` = tente depois).
    fn run_opt<T>(&self, usb: &mut Option<&mut Usb>, f: impl FnOnce(&mut dyn Source) -> T) -> Option<T> {
        if let Some(k) = &self.kf { return Some(f(&mut *k.borrow_mut())); }
        match (&self.mem, usb.as_deref_mut()) {
            (Some(v), _) => Some(f(&mut Mem(&v[..]))),
            (None, Some(u)) => Some(f(&mut UsbSrc { usb: u, path: &self.path, len: self.len })),
            (None, None) => None,
        }
    }
    fn run<T>(&self, usb: &mut Usb, f: impl FnOnce(&mut dyn Source) -> T) -> T {
        if let Some(k) = &self.kf { return f(&mut *k.borrow_mut()); }
        match &self.mem {
            Some(v) => f(&mut Mem(&v[..])),
            None => f(&mut UsbSrc { usb, path: &self.path, len: self.len }),
        }
    }
}

// ───────────────────────── varredura ─────────────────────────
pub struct Scanner {
    vols: Vec<String>,
    queue: Vec<(String, u8)>,
    files: Vec<(String, u64)>,
    batch: Vec<MusicTrack>,
    found: usize,
    dirs_seen: usize,
    started_kernel: bool,
    reported: bool,
    next_at: u64,
}
impl Scanner {
    pub fn new() -> Scanner { Scanner { vols: Vec::new(), queue: Vec::new(), files: Vec::new(), batch: Vec::new(), found: 0, dirs_seen: 0, started_kernel: false, reported: false, next_at: 0 } }

    pub fn busy(&self) -> bool { !self.queue.is_empty() || !self.files.is_empty() }
    /// Texto curto para a faixa de status do app Música ("" quando não há nada a dizer).
    pub fn note(&self) -> String { if self.busy() { format!("Procurando músicas… {} encontradas", self.found) } else { String::new() } }

    /// Chamado quando a lista de unidades muda: varre as novas e esquece as que saíram.
    pub fn volumes(&mut self, names: &[String], shell: &mut Shell) {
        for old in self.vols.clone() {
            if !names.contains(&old) {
                let prefix = format!("/usb/{old}");
                shell.music_remove_under(&prefix);
                self.queue.retain(|q| !q.0.starts_with(&prefix));
                self.files.retain(|f| !f.0.starts_with(&prefix));
                self.batch.retain(|t| !t.path.starts_with(&prefix));
            }
        }
        for n in names {
            if !self.vols.contains(n) { self.queue.push((format!("/usb/{n}"), 0)); }
        }
        self.vols = names.to_vec();
    }

    /// Há trabalho para uma volta? (só com o app Música aberto, respeitando a espera `PACE` e o limite de faixas)
    pub fn can_step(&self, shell: &Shell) -> bool {
        shell.music_window_open() && sys::time_ms() >= self.next_at && shell.music_track_count() + self.batch.len() < MAX_TRACKS
            && (self.busy() || !self.started_kernel || !self.batch.is_empty() || !self.reported)
    }

    /// Uma operação (listar uma pasta OU ler as tags de um arquivo); roda dentro de uma corrotina (`jobs`), então as esperas do USB não
    /// congelam a tela. Depois de cada operação espera `PACE`× o tempo gasto.
    pub fn work(&mut self, usb: &mut Usb) {
        let now = sys::time_ms();
        if !self.started_kernel { self.started_kernel = true; self.queue.push(("/musicas".into(), 0)); }
        if self.busy() {
            if let Some((path, size)) = self.files.pop() {
                match read_tags(usb, &path, size) {
                    Some(t) => { self.found += 1; self.batch.push(t); }
                    None => note(format!("{path} ({size} bytes): NÃO abriu como MP3/WAV (formato não reconhecido ou leitura falhou)")),
                }
            } else if let Some((dir, depth)) = self.queue.pop() {
                self.dirs_seen += 1;
                if self.dirs_seen > MAX_DIRS { self.queue.clear(); note(format!("limite de {MAX_DIRS} pastas atingido: o resto não foi varrido")); }
                else {
                    match crate::list_any(usb, &dir) {
                        Err(e) => note(format!("pasta {dir}: erro {e} ao listar")),
                        Ok(list) => {
                            let n_audio = list.iter().filter(|e| !e.dir && is_audio(&e.name)).count();
                            // resumo da pasta para o musica.txt: quantas pastas, quantos áudios e as extensões dos outros arquivos (para ver o que há no pendrive)
                            let n_dirs = list.iter().filter(|e| e.dir).count();
                            let mut exts: Vec<String> = Vec::new();
                            for e in list.iter().filter(|e| !e.dir && !is_audio(&e.name)) {
                                let x = e.name.rsplit_once('.').map_or(String::from("(sem extensão)"), |p| p.1.to_ascii_lowercase());
                                if !exts.contains(&x) && exts.len() < 8 { exts.push(x); }
                            }
                            note(format!("pasta {dir}: {} itens ({n_dirs} pastas, {n_audio} de áudio){}", list.len(), if exts.is_empty() { String::new() } else { format!("; outras extensões: {}", exts.join(", ")) }));
                            // a pilha devolve o último primeiro: empilha na ordem inversa para varrer em ordem alfabética
                            let mut subs = Vec::new();
                            let mut fs = Vec::new();
                            for e in list {
                                if e.dir { if depth < MAX_DEPTH && !e.name.starts_with('.') { subs.push((join(&dir, &e.name), depth + 1)); } }
                                else if is_audio(&e.name) { fs.push((join(&dir, &e.name), e.size)); }
                            }
                            fs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                            subs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                            for s in subs.into_iter().rev() { self.queue.push(s); }
                            self.files.extend(fs.into_iter().rev());
                        }
                    }
                }
            }
            self.next_at = sys::time_ms() + PACE * sys::time_ms().saturating_sub(now);
            self.reported = false;
        }
    }

    /// Entrega à biblioteca o que foi achado (no laço principal, depois de `work`).
    pub fn deliver(&mut self, shell: &mut Shell) {
        if self.batch.len() >= 4 || (!self.busy() && !self.batch.is_empty()) { shell.music_add(core::mem::take(&mut self.batch)); }
        if !self.busy() && !self.reported && self.started_kernel { self.reported = true; note(format!("varredura terminou: {} faixas de arquivo na biblioteca ({} pastas lidas)", self.found, self.dirs_seen)); }
    }
}

/// Título/artista/álbum/duração de um arquivo, lendo só o começo (e os últimos 128 bytes do ID3v1).
pub fn read_tags(usb: &mut Usb, path: &str, size: u64) -> Option<MusicTrack> {
    let o = Opened::open(usb, path, size)?;
    let (m, _) = o.run(usb, |s| mp3core::open_audio(s))?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let parent = path.rsplit('/').nth(1).unwrap_or("Músicas");
    let title = if m.title.trim().is_empty() { stem(name) } else { m.title.trim().to_string() };
    let artist = if m.artist.trim().is_empty() { "Desconhecido".to_string() } else { m.artist.trim().to_string() };
    let album = if m.album.trim().is_empty() { parent.to_string() } else { m.album.trim().to_string() };
    Some(MusicTrack { artist, album, title, secs: m.secs, peaks: Vec::new(), path: path.into() })
}

// ───────────────────────── reprodução ─────────────────────────
struct Cur { path: String, opened: Opened, audio: Audio, ring: Rc<RefCell<Ring>> }
/// Arquivo do pendrive sendo copiado para a RAM, um pedaço por quadro (a leitura direta do USB durante a decodificação era a suspeita nº 1
/// de "abre a música e fica procurando": cada leitura pequena é uma transferência síncrona).
/// `len == 0`: o tamanho ainda não foi consultado (a primeira tarefa de USB faz isso). `stream`: arquivo grande demais para a RAM, lido direto do pendrive.
struct Loading { path: String, buf: Vec<u8>, len: u64, t0: u64, fails: u8, wait_until: u64, asked: bool, stream: bool }
/// Cada tarefa de USB lê este tanto do arquivo (em leituras de 64 KiB); a tela continua viva entre elas.
const LOAD_CHUNK: usize = 256 * 1024;
/// Tentativas de leitura antes de desistir da faixa, e a espera entre elas (o driver recusa pedidos por 15 s depois de uma falha demorada).
const LOAD_TRIES: u8 = 3;
const RETRY_MS: u64 = 16_000;

/// Resultado de uma tarefa de leitura: o que veio (mesmo se deu erro no meio), o erro e quanto demorou.
pub struct Chunk { pub path: String, pub off: u64, pub data: Vec<u8>, pub err: Option<i64>, pub ms: u64, pub size: u64 }
/// Lê até `LOAD_CHUNK` bytes de `path` a partir de `off` (roda dentro de uma tarefa de USB).
pub fn read_chunk(usb: &mut Usb, path: &str, off: u64, left: u64) -> Chunk {
    let t0 = sys::time_ms();
    if left == 0 {
        // primeira tarefa: só consulta o tamanho (antes isso rodava no laço da tela, sem nova tentativa e sem registro do erro)
        let (err, size) = match usb.u_stat(path) { Ok((false, n)) => (None, n), Ok((true, _)) => (Some(21), 0), Err(e) => (Some(e), 0) };
        return Chunk { path: path.into(), off, data: Vec::new(), err, ms: sys::time_ms().saturating_sub(t0), size };
    }
    let want = (left as usize).min(LOAD_CHUNK);
    let mut data: Vec<u8> = Vec::with_capacity(want);
    let mut buf = alloc::vec![0u8; 64 * 1024];
    let mut err = None;
    while data.len() < want {
        let n = (want - data.len()).min(buf.len());
        match usb.u_read_at(path, off + data.len() as u64, &mut buf[..n]) {
            Ok(0) => { err = Some(-1); break; } // o arquivo acabou antes do esperado
            Ok(k) => data.extend_from_slice(&buf[..k]),
            Err(e) => { err = Some(e); break; }
        }
    }
    Chunk { path: path.into(), off, data, err, ms: sys::time_ms().saturating_sub(t0), size: 0 }
}
const MAX_RAM_TRACK: u64 = 64 * 1024 * 1024;
pub struct Playback { cur: Option<Cur>, bad: Option<String>, last_sp: f32, peaks: Option<(String, Vec<u8>)>, loading: Option<Loading>, pub status: String,
    /// visor de diagnóstico (/downloads/mp3-diagnostico.txt): a última tentativa de MP3 e a última de WAV
    runs: [Option<Run>; 2], ri: usize, run_path: String, last_pump_ms: u64 }
impl Playback {
    pub fn new() -> Playback { Playback { cur: None, bad: None, last_sp: 0.0, peaks: None, loading: None, status: String::new(), runs: [None, None], ri: 0, run_path: String::new(), last_pump_ms: 0 } }
    fn rlog(&mut self, msg: String) { let now = sys::time_ms(); if let Some(r) = self.runs[self.ri].as_mut() { r.log(now, msg); } }
    /// Grava o visor (só em marcos da faixa, nunca a cada quadro).
    fn flush(&self, som: &Som) {
        let extra = [som.diag_line(), format!("arquivo gerado aos {:.1} s de funcionamento", sys::time_ms() as f32 / 1000.0)];
        crate::touch::save_text("/downloads/mp3-diagnostico.txt", &diag::report(self.runs[0].as_ref(), self.runs[1].as_ref(), &extra));
    }
    pub fn loading(&self) -> bool { self.loading.is_some() }
    /// A faixa escolhida ainda não começou a tocar (e não falhou): o pendrive tem que ficar livre para ela (a varredura espera).
    pub fn pending(&self, shell: &Shell) -> bool {
        shell.music_path().filter(|p| !p.is_empty()).is_some_and(|p| self.cur.as_ref().map(|c| c.path.as_str()) != Some(p) && self.bad.as_deref() != Some(p))
    }

    fn finish(usb: &mut Usb, o: Opened, path: &str, at: f32) -> Option<Cur> {
        let (_, mut audio) = o.run(usb, |s| mp3core::open_audio(s))?;
        if at > 0.05 { audio.seek(at); }
        let ring = Rc::new(RefCell::new(Ring::new(audio.rate(), at)));
        Some(Cur { path: path.into(), opened: o, audio, ring })
    }

    /// O laço principal pergunta se há um pedaço do arquivo para ler numa tarefa de USB: `(caminho, posição, bytes que faltam)`.
    pub fn load_request(&mut self, now: u64) -> Option<(String, u64, u64)> {
        let l = self.loading.as_mut()?;
        if l.asked || now < l.wait_until || l.stream || (l.len > 0 && l.buf.len() as u64 >= l.len) { return None; }
        l.asked = true;
        Some((l.path.clone(), l.buf.len() as u64, l.len - l.buf.len() as u64)) // len 0 = "consulte o tamanho"
    }

    /// Chegou o resultado da tarefa de leitura: junta os bytes; em erro espera e tenta de novo (até `LOAD_TRIES`), registrando tudo no visor.
    pub fn load_done(&mut self, c: Chunk, usb_tail: Vec<String>, som: &mut Som, shell: &mut Shell) {
        let now = sys::time_ms();
        let Some(l) = self.loading.as_mut() else { return };
        l.asked = false;
        if l.path != c.path || c.off != l.buf.len() as u64 { return; } // resposta de um pedido antigo
        l.buf.extend_from_slice(&c.data);
        if c.err.is_none() && l.len == 0 && c.size > 0 {
            l.len = c.size;
            let size = c.size;
            // `try_reserve`: sem um bloco contiguo desse tamanho no heap, le direto do pendrive em vez de abortar a GUI
            if size > MAX_RAM_TRACK || l.buf.try_reserve_exact((size as usize).saturating_sub(l.buf.len())).is_err() { l.stream = true; l.buf = Vec::new(); }
            let stream = l.stream;
            note(format!("{}: {} bytes{}", c.path, size, if stream { " (grande demais para a RAM: lido direto do pendrive)" } else { "; copiando para a memória" }));
            if let Some(r) = self.runs[self.ri].as_mut() { r.size = size; r.log(now, format!("tamanho consultado no pendrive: {} bytes ({} ms){}", size, c.ms, if stream { "; grande demais para a RAM, lido direto" } else { "; copiando para a RAM" })); }
            self.status = "Carregando música… 0%".into();
            return;
        }
        let (done, total, path) = (l.buf.len() as u64, l.len, l.path.clone());
        let pct = done * 100 / total.max(1);
        let Some(e) = c.err else {
            self.status = format!("Carregando música… {pct}%");
            return;
        };
        l.fails += 1;
        let fails = l.fails;
        let msg = if total == 0 { format!("erro {e} ao consultar o tamanho do arquivo ({} ms); tentativa {fails}/{LOAD_TRIES}", c.ms) } else { format!("erro {e} lendo em {done} de {total} bytes ({pct}%); este pedaço trouxe {} bytes em {} ms; tentativa {fails}/{LOAD_TRIES}", c.data.len(), c.ms) };
        note(format!("tocar {path}: {msg}"));
        if let Some(r) = self.runs[self.ri].as_mut() { r.log(now, msg); r.usb = usb_tail; }
        if fails >= LOAD_TRIES {
            self.fail(som, shell, &path, &if total == 0 { format!("não consegui consultar o arquivo no pendrive (erro {e})") } else { format!("erro ao ler o pendrive (erro {e}, aos {pct}%)") });
        } else {
            if let Some(l) = self.loading.as_mut() { l.wait_until = now + RETRY_MS; }
            self.status = format!("O pendrive não respondeu ({pct}%); nova tentativa em {} s ({fails}/{LOAD_TRIES})…", RETRY_MS / 1000);
            self.flush(som);
        }
    }

    /// O arquivo inteiro já está na RAM? Entrega e encerra o carregamento.
    fn take_loaded(&mut self) -> Option<Opened> {
        if !self.loading.as_ref().is_some_and(|l| l.len > 0 && (l.stream || l.buf.len() as u64 >= l.len)) { return None; }
        let l = self.loading.take()?;
        if l.stream { return Some(Opened { path: l.path, mem: None, len: l.len, kf: None }); }
        let len = l.buf.len() as u64;
        let ms = sys::time_ms().saturating_sub(l.t0);
        if let Some(r) = self.runs[self.ri].as_mut() { r.load_ms = ms; r.log(sys::time_ms(), format!("arquivo carregado para a RAM: {} KB em {} ms", len / 1024, ms)); }
        Some(Opened { path: l.path, mem: Some(Rc::new(l.buf)), len, kf: None })
    }

    /// A faixa pedida pelo app ainda não está saindo pelo som (carregando, esperando o driver ou falhou): o relógio do app tem que ficar parado.
    pub fn holding(&self, shell: &Shell) -> bool {
        shell.music_path().filter(|p| !p.is_empty()).is_some_and(|p| self.cur.as_ref().map(|c| c.path.as_str()) != Some(p))
    }
    /// A faixa pedida já falhou (o app não deve ficar "tocando" em silêncio).
    pub fn failed(&self, shell: &Shell) -> bool {
        shell.music_path().filter(|p| !p.is_empty()).is_some_and(|p| self.bad.as_deref() == Some(p))
    }
    /// O pendrive foi ejetado/removido: esquece o que dependia dele.
    pub fn forget_under(&mut self, prefix: &str, som: &mut Som, shell: &mut Shell) {
        let under = |p: &str| p.starts_with(prefix);
        if self.loading.as_ref().is_some_and(|l| under(&l.path)) { self.loading = None; }
        if self.cur.as_ref().is_some_and(|c| under(&c.path)) { self.cur = None; som.clear_stream(); shell.music_stop(); }
        if self.bad.as_deref().is_some_and(under) { self.bad = None; }
        if under(&self.run_path) { self.run_path.clear(); }
        self.status.clear();
    }

    /// Uma vez por quadro: abre/troca a faixa, trata busca (o app andou para longe do áudio) e mantém ~2 s decodificados à frente.
    /// A forma de onda de `path` será calculada aos poucos, 2 pontos por quadro, pelo `pump`.
    pub fn want_peaks(&mut self, path: String) { self.peaks = Some((path, Vec::new())); }

    fn fail(&mut self, som: &mut Som, shell: &mut Shell, path: &str, why: &str) -> Option<(String, Vec<u8>)> {
        note(format!("tocar {path}: {why}"));
        { let now = sys::time_ms(); if let Some(r) = self.runs[self.ri].as_mut() { r.fail = Some(why.into()); r.log(now, format!("FALHOU: {why}")); } }
        self.flush(som);
        self.bad = Some(path.into()); self.loading = None;
        self.status = format!("Não toquei: {why}");
        som.clear_stream(); shell.music_stop();
        None
    }

    /// `usb` é `None` enquanto uma tarefa de USB roda em segundo plano: aí só o que já está na RAM continua (o som não pode parar por causa do pendrive).
    pub fn pump(&mut self, mut usb: Option<&mut Usb>, som: &mut Som, shell: &mut Shell) -> Option<(String, Vec<u8>)> {
        let want = shell.music_path().filter(|p| !p.is_empty()).map(String::from);
        let Some(path) = want else {
            self.bad = None; self.loading = None; self.status.clear(); self.run_path.clear(); self.last_pump_ms = 0;
            if self.cur.take().is_some() || som.streaming() { som.clear_stream(); }
            self.peaks = None;
            return None;
        };
        if self.cur.as_ref().map(|c| &c.path) != Some(&path) {
            if self.bad.as_deref() == Some(&path) { return None; }
            self.cur = None;
            if self.run_path != path {
                let lower = path.to_ascii_lowercase();
                // diagnostico: o relatorio tem duas faixas (MP3 e "outro"); WAV e FLAC usam a segunda
                let ogg = lower.ends_with(".ogg") || lower.ends_with(".oga") || lower.ends_with(".opus") || lower.ends_with(".m4a") || lower.ends_with(".aac");
                self.ri = if lower.ends_with(".wav") || lower.ends_with(".flac") || ogg { 1 } else { 0 };
                let mut r = Run::new(if lower.ends_with(".flac") { "FLAC" } else if lower.ends_with(".m4a") || lower.ends_with(".aac") { "AAC" } else if lower.ends_with(".opus") { "Opus" } else if ogg { "Ogg" } else if self.ri == 1 { "WAV" } else { "MP3" }, &path);
                r.log(sys::time_ms(), "faixa pedida pelo app");
                self.runs[self.ri] = Some(r);
                self.run_path = path.clone();
            }
            if !som.sound_ready() {
                if self.status.is_empty() { note(format!("tocar {path}: esperando o driver de som ficar pronto")); self.rlog("esperando o driver de som ficar pronto".into()); self.flush(som); }
                self.status = "Esperando o driver de som…".into();
                return None;
            }
            if let Some(r) = self.runs[self.ri].as_mut() { r.sound_ready = true; }
            let Some(usb) = usb.as_deref_mut() else { return None };
            if self.loading.as_ref().is_some_and(|l| l.path != path) { self.loading = None; }
            let at = shell.music_pos();
            let opened = if self.loading.is_some() {
                match self.take_loaded() {
                    Some(o) => o,
                    None => return None, // a leitura roda numa tarefa de USB (`load_request`/`load_done`); a banner mostra o andamento
                }
            } else if let Some(o) = crate::shared::get(&path).map(|v| Opened { path: path.clone(), len: v.len() as u64, mem: Some(v), kf: None }) {
                // o player de vídeo já leu este arquivo inteiro: o som usa os mesmos bytes (nada de 2ª cópia nem de USB)
                note(format!("{path}: mesmo arquivo do vídeo, já na memória"));
                o
            } else if crate::usb::is_usb_path(&path) {
                // pendrive: o tamanho é consultado e o arquivo copiado em tarefas de USB (`load_request`); nada de USB no laço da tela
                note(format!("{path}: abrindo no pendrive"));
                self.loading = Some(Loading { path: path.clone(), buf: Vec::new(), len: 0, t0: sys::time_ms(), fails: 0, wait_until: 0, asked: false, stream: false });
                self.status = "Abrindo o arquivo no pendrive…".into();
                return None;
            } else {
                match Opened::open(usb, &path, 0) {
                    None => { return self.fail(som, shell, &path, "não consegui abrir o arquivo"); }
                    Some(o) if o.mem.is_none() && o.kf.is_none() && o.len <= MAX_RAM_TRACK => {
                        // Antes: `Vec::with_capacity(o.len)` — sem memoria contigua (heap de 96 MiB, blocos em potencia de 2)
                        // a alocacao falhava e a GUI ABORTAVA. Agora, sem espaco, toca lendo direto do pendrive.
                        let mut buf = Vec::new();
                        if buf.try_reserve_exact(o.len as usize).is_ok() {
                            { let now = sys::time_ms(); if let Some(r) = self.runs[self.ri].as_mut() { r.size = o.len; r.log(now, format!("arquivo aberto no pendrive: {} bytes; copiando para a RAM", o.len)); } }
                            note(format!("carregando {path} ({} KB) para a memória", o.len / 1024));
                            self.loading = Some(Loading { path: path.clone(), buf, len: o.len, t0: sys::time_ms(), fails: 0, wait_until: 0, asked: false, stream: false });
                            self.status = "Carregando música… 0%".into();
                            return None;
                        }
                        note(format!("{path}: sem memória contígua para {} KB; lido direto do pendrive", o.len / 1024));
                        o
                    }
                    Some(o) => o,
                }
            };
            // C22.5: o diagnóstico de MP3 procura quadros MPEG em até 4 MiB e abre como MP3: só para .mp3. Num vídeo (o som
            // de um .mp4/.webm vem por aqui) ele lia 8 MB do disco antes do primeiro som, e o vídeo espera o som começar.
            let ex = if self.ri == 0 && path.to_ascii_lowercase().ends_with(".mp3") { opened.run(usb, |s| diag::explain(s)) } else { Vec::new() };
            let osize = opened.len;
            let fin = Playback::finish(usb, opened, &path, at);
            { let now = sys::time_ms(); if let Some(r) = self.runs[self.ri].as_mut() {
                r.size = osize; r.explain = ex; r.recognized = Some(fin.is_some());
                if let Some(c) = fin.as_ref() { r.rate = c.audio.rate(); r.channels = c.audio.channels(); r.secs = c.audio.secs(); r.t_play_ms = Some(now); r.log(now, format!("reconhecido como {}: {} Hz, {:.1} s; começa a tocar em {:.1} s", r.kind, r.rate, r.secs, at)); }
                else { r.log(now, "open_audio devolveu None: formato não reconhecido"); }
            } }
            match fin {
                Some(c) => {
                    if let Some(k) = c.opened.kf.as_ref() { fer_rt::println!("[fer] musica: {} aberto aos pedacos do disco ({} leituras de {} KiB ate aqui)", path, k.borrow().reads, crate::kfile::BLOCK >> 10); }
                    self.last_sp = at; self.status.clear(); note(format!("tocando {path} a partir de {at:.1} s ({} Hz, {:.0} s)", c.audio.rate(), c.audio.secs())); som.set_stream(c.ring.clone(), at); self.cur = Some(c); self.bad = None; }
                None => { return self.fail(som, shell, &path, "formato de áudio não reconhecido (só MP3 e WAV)"); }
            }
        }
        let Some(c) = self.cur.as_mut() else { return None };
        // o usuário tocou na barra de progresso: o áudio fica para trás/à frente do relógio do app
        let (sp, ap) = (shell.music_pos(), som.stream_pos());
        // busca = o relógio do app PULOU (toque na barra); se o áudio só ficou para trás por lentidão, recomeçar pioraria tudo
        let jumped = (sp - self.last_sp).abs() > 1.0;
        self.last_sp = sp;
        if jumped && (sp - ap).abs() > 1.0 {
            note(format!("busca: relógio {sp:.1} s, áudio {ap:.1} s -> recomeça em {sp:.1} s"));
            c.audio.seek(sp);
            c.ring = Rc::new(RefCell::new(Ring::new(c.audio.rate(), sp)));
            som.set_stream(c.ring.clone(), sp);
        }
        som.trim_history();
        let t0 = sys::time_ms();
        let Cur { opened, audio, ring, .. } = c;
        let (mut got, mut hit_eof) = (0u64, false);
        while !ring.borrow().eof && som.stream_buffered() < AHEAD_SECS && sys::time_ms().saturating_sub(t0) < BUDGET_MS {
            let mut pcm = Vec::new();
            let Some(n) = opened.run_opt(&mut usb, |s| audio.read(s, &mut pcm, 2048)) else { break };
            if n == 0 { ring.borrow_mut().eof = true; hit_eof = true; break; }
            got += n as u64;
            ring.borrow_mut().push(&pcm);
        }
        // visor: velocidade da decodificação, fim do arquivo e medidas do som (1 s, 3 s e 8 s tocando)
        {
            let now = sys::time_ms();
            let dt = if self.last_pump_ms > 0 { now.saturating_sub(self.last_pump_ms).min(100) } else { 0 };
            self.last_pump_ms = now;
            let playing = shell.music_playing();
            let mut dirty = hit_eof;
            if let Some(r) = self.runs[self.ri].as_mut() {
                if got > 0 { r.decoded += got; r.decode_ms += now.saturating_sub(t0); }
                if playing { r.played_s += dt as f32 / 1000.0; }
                r.stats = audio.stats().cloned();
                if hit_eof && r.eof_at.is_none() { r.eof_at = Some(r.audio_secs()); r.log(now, format!("fim do arquivo: {:.1} s decodificados de {:.1} s", r.audio_secs(), r.secs)); }
                let due = [1.0f32, 3.0, 8.0];
                if r.marks.len() < 3 && r.played_s >= due[r.marks.len()] { r.marks.push((r.played_s, som.stream_buffered(), som.stream_pos())); dirty = true; }
            }
            if dirty { self.flush(som); }
        }
        // forma de onda aos poucos (cada ponto é uma leitura pequena do arquivo)
        let n = fer_core::shell::MUSIC_PEAKS;
        if let (Some((pp, v)), Some(c)) = (self.peaks.as_mut(), self.cur.as_ref()) {
            if *pp == c.path {
                for _ in 0..2 {
                    if v.len() >= n { break; }
                    let i = v.len();
                    let Some(pk) = c.opened.run_opt(&mut usb, |s| c.audio.peak_at(s, i, n)) else { break };
                    v.push(pk);
                }
                if v.len() >= n { let (p, v) = self.peaks.take().unwrap(); return Some((p, v)); }
            } else { self.peaks = None; }
        }
        None
    }
}

// ───────────────────────── imagens (app Imagens e miniaturas) ─────────────────────────
use fer_core::shell::{PhotoData, PhotoReq};

const MAX_IMAGE_FILE: u64 = 48 * 1024 * 1024;
const JPEG_PIXEL_CAP: u64 = 60_000_000;
const PNG_PIXEL_CAP: u64 = 120_000_000;
const THUMB_MAX_FILE: u64 = 8 * 1024 * 1024;
const THUMB_PNG_MAX_FILE: u64 = 3 * 1024 * 1024;
const THUMB_HEAD: usize = 128 * 1024;
pub const THUMB_PX: u32 = fer_core::shell::THUMB_SIDE as u32;

/// Lê até `max` bytes do começo do arquivo (pendrive: por pedaços; kernel: em sequência).
fn read_head(usb: &mut Usb, path: &str, max: usize) -> Option<Vec<u8>> {
    let mut v: Vec<u8> = Vec::new();
    if crate::usb::is_usb_path(path) {
        let mut buf = alloc::vec![0u8; 64 * 1024];
        while v.len() < max {
            let want = (max - v.len()).min(buf.len());
            let n = usb.u_read_at(path, v.len() as u64, &mut buf[..want]).ok()?;
            if n == 0 { break; }
            v.try_reserve(n).ok()?; // sem memoria: "nao consegui ler" em vez de abortar a GUI (fotos de ate 48 MB)
            v.extend_from_slice(&buf[..n]);
        }
    } else {
        let fd = sys::open(path, fer_rt::abi::O_READ);
        if fd < 0 { return None; }
        let mut buf = [0u8; 8192];
        while v.len() < max {
            let n = sys::read(fd as u64, &mut buf);
            if n <= 0 { break; }
            let n = (n as usize).min(max - v.len());
            if v.try_reserve(n).is_err() { sys::close(fd as u64); return None; }
            v.extend_from_slice(&buf[..n]);
        }
        sys::close(fd as u64);
    }
    Some(v)
}

fn jpeg_err(e: jpegcore::Error) -> String {
    match e {
        jpegcore::Error::NotJpeg => "não é um JPEG".into(),
        jpegcore::Error::Corrupt => "o arquivo JPEG está corrompido".into(),
        jpegcore::Error::Unsupported => "este tipo de JPEG (aritmético/sem perdas/CMYK) não é suportado".into(),
        jpegcore::Error::TooBig => "a imagem é grande demais para a memória".into(),
    }
}

/// Decodifica a imagem pedida pelo app Imagens, já reduzida para caber em `max_w`×`max_h` e com a orientação EXIF aplicada.
pub fn load_photo(usb: &mut Usb, req: &PhotoReq) -> Result<PhotoData, String> {
    let bytes = read_head(usb, &req.path, MAX_IMAGE_FILE as usize + 1).ok_or_else(|| String::from("não consegui ler o arquivo"))?;
    if bytes.len() as u64 > MAX_IMAGE_FILE { return Err("arquivo grande demais (mais de 48 MB)".into()); }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let inf = jpegcore::info(&bytes).map_err(jpeg_err)?;
        let (ow, oh) = if (5..=8).contains(&inf.orientation) { (inf.h, inf.w) } else { (inf.w, inf.h) };
        let img = jpegcore::decode(&bytes, req.max_w, req.max_h, JPEG_PIXEL_CAP).map_err(jpeg_err)?;
        return Ok(PhotoData { w: img.w as u32, h: img.h as u32, px: img.px, orig_w: ow as u32, orig_h: oh as u32 });
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let (ow, oh) = netcore::image::dimensions(&bytes).unwrap_or((0, 0));
        let (img, _) = netcore::image::decode_png_fit(&bytes, req.max_w, req.max_h, PNG_PIXEL_CAP).map_err(|e| match e {
            netcore::image::ImgError::TooBig => "a imagem PNG é grande demais (mais de 120 megapixels)".to_string(),
            netcore::image::ImgError::Unsupported => "este tipo de PNG (entrelaçado) não é suportado".to_string(),
            netcore::image::ImgError::Corrupt => "o arquivo PNG está corrompido".to_string(),
        })?;
        return Ok(PhotoData { w: img.w, h: img.h, px: img.px, orig_w: ow, orig_h: oh });
    }
    Err("formato de imagem não suportado (só JPEG e PNG)".into())
}

/// Miniatura `THUMB_PX`: JPEG com miniatura EXIF → lê só os primeiros 128 KB; senão decodifica a foto reduzida (arquivos até 8 MB).
pub fn make_thumb(usb: &mut Usb, path: &str, size: u64) -> Option<(u32, u32, Vec<u32>)> {
    if size == 0 || size > THUMB_MAX_FILE { return None; }
    let low = path.to_ascii_lowercase();
    if low.ends_with(".png") {
        if size > THUMB_PNG_MAX_FILE { return None; }
        let b = read_head(usb, path, size as usize)?;
        let img = netcore::image::decode_png_cap(&b, THUMB_PX, THUMB_PX, 4_000_000).ok()?;
        return Some((img.w, img.h, img.px));
    }
    let head = read_head(usb, path, THUMB_HEAD.min(size as usize))?;
    if let Ok(inf) = jpegcore::info(&head) {
        if inf.thumb.is_some_and(|(o, n)| o + n <= head.len()) {
            if let Ok(img) = jpegcore::thumbnail(&head, THUMB_PX, JPEG_PIXEL_CAP) { return Some((img.w as u32, img.h as u32, img.px)); }
        }
    }
    let all = if head.len() as u64 >= size { head } else { read_head(usb, path, size as usize)? };
    let img = jpegcore::thumbnail(&all, THUMB_PX, JPEG_PIXEL_CAP).ok()?;
    Some((img.w as u32, img.h as u32, img.px))
}
