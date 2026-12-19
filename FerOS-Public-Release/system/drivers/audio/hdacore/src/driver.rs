//! Driver de saída de áudio HDA: sobe o controlador, enumera o codec, liga a saída e alimenta o fluxo cíclico de DMA.
use crate::codec::Codec;
use crate::ctrl::{self, Link};
use crate::hw::{reg, Hw, AUDIO_LEN, AUDIO_OFF};
use crate::mix::Mix;
use alloc::{format, string::String, vec, vec::Vec};

/// Quanto áudio fica escrito à frente do ponteiro de leitura do hardware (120 ms a 48 kHz estéreo 16 bits). C22.9: era
/// 80 ms; com os 4 processadores ligados, uma volta do serviço atrasada pela trava global não pode deixar o DMA alcançar
/// o que foi escrito (os sons novos entram pela volta atrás, `REWIND_MARGIN`, então isto não atrasa clique nenhum).
pub const AHEAD: u64 = 23040;
/// C3.125: bytes por segundo do fluxo de saída (48 kHz, 16 bits, estéreo: `FMT_48K_16_STEREO`).
pub const OUT_BYTES_PER_SEC: u32 = 48_000 * 4;
/// Um som novo entra a partir de tantos bytes à frente do ponteiro de leitura (~10 ms): o resto do que estava enfileirado é refeito.
pub const REWIND_MARGIN: u64 = 2048;
const MAX_CHECKPOINTS: usize = 64;
/// Parar o fluxo depois de tanto silêncio contínuo (ms).
pub const IDLE_STOP_MS: u64 = 2000;
/// Folga atrás do ponteiro do hardware antes de zerar o que já foi tocado (o controlador pode estar com bytes na fila interna).
const ZERO_GUARD: u64 = 1024;

pub struct Driver {
    pub link: Link,
    pub codec: Codec,
    pub sd: usize,
    pub running: bool,
    wpos: u64,
    played: u64,
    /// Tudo antes disso (posição absoluta) já foi zerado no anel depois de tocado.
    zeroed: u64,
    /// `quiesce` zerou o anel: o próximo `feed` ressincroniza sem contar estouro
    quiesced: bool,
    last_lpib: u32,
    silent_since: Option<u64>,
    checkpoints: Vec<(u64, Mix)>,
    pub underruns: u32,
    pub starts: u32,
    pub log: Vec<String>,
    /// C22.9: a menor folga (bytes escritos e ainda não tocados) vista antes de completar o anel, desde `take_low_ahead`.
    /// Perto de zero = o serviço quase chegou tarde (o estalo de estouro vem logo depois).
    low_ahead: u64,
}

pub struct InitError { pub msg: String, pub log: Vec<String> }

impl Driver {
    /// Reset do controlador, anéis, codec, caminho de saída e descritor do fluxo. Nada toca ainda.
    pub fn init(h: &mut dyn Hw) -> Result<Driver, InitError> {
        let mut log: Vec<String> = Vec::new();
        macro_rules! bail { ($m:expr) => {{ let m: String = $m.into(); log.push(format!("FALHOU: {}", m)); return Err(InitError { msg: m, log }); }}; }
        let gcap = h.rd(reg::GCAP, 2);
        if gcap == 0xFFFF || gcap == 0 { bail!(format!("GCAP = {:04x}: controlador ausente/desligado", gcap)); }
        let (iss, oss) = (((gcap >> 8) & 0xF) as usize, ((gcap >> 12) & 0xF) as usize);
        log.push(format!("GCAP {:04x}: {} fluxos de entrada, {} de saida, 64 bits {}", gcap, iss, oss, if gcap & 1 != 0 { "sim" } else { "nao" }));
        if oss == 0 { bail!("o controlador nao tem fluxo de saida"); }
        let st = match ctrl::reset_controller(h) { Ok(s) => s, Err(e) => bail!(e) };
        log.push(format!("reset do link ok; STATESTS {:04x}", st));
        if st == 0 { bail!("nenhum codec respondeu no link HDA (STATESTS=0): o codec do aparelho nao esta neste controlador, ou depende de DSP/firmware (SST)"); }
        let cad = (0..15u8).find(|i| st & (1 << i) != 0).unwrap();
        let mut link = Link::new(cad);
        if let Err(e) = ctrl::init_rings(h, &mut link) { bail!(e); }
        log.push(format!("CORB {} entradas, RIRB {} entradas", link.corb_n, link.rirb_n));
        let mut codec = match Codec::enumerate(h, &mut link) { Ok(c) => c, Err(e) => { log.push(format!("verbos enviados {}, timeouts {}", link.verbs, link.timeouts)); bail!(e) } };
        if codec.outputs.is_empty() { log.append(&mut codec.lines.clone()); bail!("o codec nao tem caminho pino -> DAC"); }
        let sd = iss; // o primeiro fluxo de saida vem depois de todos os de entrada
        if let Err(e) = ctrl::setup_stream(h, sd) { bail!(e); }
        codec.program(h, &mut link, ctrl::STREAM_TAG, ctrl::FMT_48K_16_STEREO);
        log.push(format!("verbos enviados {}, timeouts {}", link.verbs, link.timeouts));
        Ok(Driver { link, codec, sd, running: false, wpos: 0, played: 0, zeroed: 0, quiesced: false, last_lpib: 0, silent_since: None, checkpoints: Vec::new(), underruns: 0, starts: 0, log, low_ahead: u64::MAX })
    }

    /// Vai travar por muito tempo (mais que ~0,4 s: USB, ACPI, decodificação…): zera TODO o anel para o hardware tocar silêncio em vez de
    /// reler, a cada volta de 0,68 s, o pedaço de som que estava à frente. Custa o resto do som já escrito (≤ 80 ms).
    pub fn quiesce(&mut self, h: &mut dyn Hw) {
        if !self.running { return; }
        let lpib = ctrl::lpib(h, self.sd) % AUDIO_LEN as u32;
        let delta = (lpib + AUDIO_LEN as u32 - self.last_lpib) % AUDIO_LEN as u32;
        self.last_lpib = lpib;
        self.played += delta as u64;
        self.clear_ring(h, self.played, self.played + AUDIO_LEN as u64);
        self.wpos = self.played;
        self.zeroed = self.played;
        self.checkpoints.clear();
        self.quiesced = true;
    }

    /// Zera no anel as posições absolutas `[from, to)` (no máximo uma volta).
    fn clear_ring(&mut self, h: &mut dyn Hw, from: u64, to: u64) {
        let total = to.saturating_sub(from).min(AUDIO_LEN as u64) as usize;
        let zeros = [0u8; 4096];
        let mut o = (from % AUDIO_LEN as u64) as usize;
        let mut done = 0;
        while done < total {
            let n = (AUDIO_LEN - o).min(total - done).min(zeros.len());
            h.dma_wr(AUDIO_OFF + o, &zeros[..n]);
            done += n;
            o = (o + n) % AUDIO_LEN;
        }
    }

    fn write_ring(&mut self, h: &mut dyn Hw, mix: &mut Mix, bar: f32, playing: bool, bytes: usize) {
        if self.checkpoints.len() >= MAX_CHECKPOINTS { self.checkpoints.remove(0); }
        self.checkpoints.push((self.wpos, mix.clone()));
        let mut buf = vec![0u8; bytes];
        mix.render(&mut buf, bar, playing);
        let mut o = (self.wpos % AUDIO_LEN as u64) as usize;
        let mut done = 0;
        while done < bytes {
            let n = (AUDIO_LEN - o).min(bytes - done);
            h.dma_wr(AUDIO_OFF + o, &buf[done..done + n]);
            done += n;
            o = (o + n) % AUDIO_LEN;
        }
        self.wpos += bytes as u64;
    }

    /// Chamado a cada quadro da GUI: mantém ~80 ms de áudio à frente da leitura do hardware. Liga o fluxo quando há som para tocar
    /// e o desliga depois de 2 s de silêncio. `bar` = volume do sistema; `playing` = a música está tocando.
    pub fn feed(&mut self, h: &mut dyn Hw, mix: &mut Mix, bar: f32, playing: bool, now_ms: u64) {
        let want = mix.active(playing);
        if !self.running {
            if !want { return; }
            mix.activate_pending();
            self.wpos = 0;
            self.played = 0;
            self.zeroed = 0;
            self.last_lpib = 0;
            self.clear_ring(h, 0, AUDIO_LEN as u64);
            self.silent_since = None;
            self.checkpoints.clear();
            if let Err(e) = ctrl::setup_stream(h, self.sd) { self.log.push(format!("falha ao preparar o fluxo: {}", e)); return; }
            self.write_ring(h, mix, bar, playing, AHEAD as usize);
            if !ctrl::stream_run(h, self.sd, true) { self.log.push("o fluxo nao ligou (RUN)".into()); return; }
            self.running = true;
            self.starts += 1;
            return;
        }
        let lpib = ctrl::lpib(h, self.sd) % AUDIO_LEN as u32;
        let delta = (lpib + AUDIO_LEN as u32 - self.last_lpib) % AUDIO_LEN as u32;
        self.last_lpib = lpib;
        self.played += delta as u64;
        if self.played > self.wpos {
            // o hardware passou do que escrevemos: ressincroniza (estalo unico)
            if !self.quiesced { self.underruns += 1; }
            self.quiesced = false;
            self.wpos = self.played;
            self.checkpoints.clear();
        }
        self.checkpoints.retain(|(w, _)| *w >= self.played);
        // o anel é cíclico: se a GUI travar, o hardware alcança o que escrevemos e relê o que sobrou de uma volta atrás (o clique
        // saía 4-5 vezes seguidas). Por isso o que já foi tocado é zerado: passando do escrito, só sai silêncio.
        let safe = self.played.saturating_sub(ZERO_GUARD);
        if safe > self.zeroed {
            let from = self.zeroed.max(safe.saturating_sub(AUDIO_LEN as u64));
            self.clear_ring(h, from, safe);
            self.zeroed = safe;
        }
        if mix.rewind_pending() {
            // som novo: volta ao primeiro ponto salvo que ainda nao foi lido (com margem) e refaz dali, ja com o som incluido
            let min_w = self.played + REWIND_MARGIN;
            if let Some(i) = self.checkpoints.iter().position(|(w, _)| *w >= min_w) {
                let (w, mut cp) = self.checkpoints[i].clone();
                self.checkpoints.truncate(i);
                let (pending, cur_music, cur_epoch) = (mix.take_pending(), mix.music.clone(), mix.music_epoch);
                if cp.music_epoch != cur_epoch { cp.music = cur_music; cp.music_epoch = cur_epoch; }
                cp.set_enhanced(mix.enhanced()); // C27.5: a cópia é de antes de o usuário ligar/desligar o realce
                *mix = cp;
                mix.set_pending(pending);
                self.wpos = w;
            }
            let _ = mix.take_cut();
            mix.activate_pending();
        }
        let ahead = self.wpos.saturating_sub(self.played);
        self.low_ahead = self.low_ahead.min(ahead);
        if ahead < AHEAD {
            let bytes = ((AHEAD - ahead) as usize) & !3;
            if bytes > 0 { self.write_ring(h, mix, bar, playing, bytes); }
        }
        if want { self.silent_since = None; } else {
            let t0 = *self.silent_since.get_or_insert(now_ms);
            if now_ms.saturating_sub(t0) >= IDLE_STOP_MS {
                ctrl::stream_run(h, self.sd, false);
                self.running = false;
                self.silent_since = None;
            }
        }
    }

    /// Chamado de vez em quando (~1 s): reavalia fone/alto-falante.
    pub fn poll_jack(&mut self, h: &mut dyn Hw) -> bool { self.codec.apply_pins(h, &mut self.link, false) }

    pub fn stop(&mut self, h: &mut dyn Hw) { if self.running { ctrl::stream_run(h, self.sd, false); self.running = false; } }

    /// C3.125: som já escrito no anel e AINDA NÃO TOCADO (s): a diferença entre o que o mixer leu e o que saiu pelo
    /// alto-falante (o LPIB do DMA diz o que o hardware consumiu). É o que separa a posição do mixer do relógio de áudio.
    pub fn queued_secs(&self) -> f32 { if self.running { self.wpos.saturating_sub(self.played) as f32 / OUT_BYTES_PER_SEC as f32 } else { 0.0 } }

    /// C22.9: menor folga desde a última leitura (µs; `None` = nenhuma volta tocando) e recomeça a contagem.
    pub fn take_low_ahead(&mut self) -> Option<u64> {
        let v = core::mem::replace(&mut self.low_ahead, u64::MAX);
        (v != u64::MAX).then(|| v * 1_000_000 / OUT_BYTES_PER_SEC as u64)
    }
    pub fn summary(&self) -> String {
        let outs: Vec<String> = self.codec.outputs.iter().map(|o| format!("{:?}{}", o.kind, if o.enabled { "" } else { "(mudo)" })).collect();
        format!("audio HDA: codec {:08x}, saidas {}; {}; reinicios {}, estouros {}", self.codec.vendor, outs.join("+"), if self.running { "tocando" } else { "parado" }, self.starts, self.underruns)
    }
}
