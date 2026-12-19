//! C22: **cliente do `audio-svc`**. O driver de som (Intel HD Audio), o mixer e os sons do sistema saíram da interface
//! e rodam em processo próprio (`system/services/audio-svc`), numa thread de tempo real de lá. Esta é a mesma interface
//! de antes (`play`, `update`, `set_stream`, `audio_clock`...): os comandos vão como pedidos pequenos e o PCM da música
//! (decodificado aqui pelo `media::Playback`, ou as faixas embutidas) vai por um anel numa área compartilhada.
//!
//! Se o serviço cair, a vigia o recria e a música continua de onde estava; se travar (3 comandos seguidos sem
//! resposta), a interface o encerra e ele é recriado. A interface nunca espera o codec.
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use fer_core::sound::Sound;
use fer_core::supervisor::{Supervised, Verdict};
use fer_rt::kernel_kit::{self as kk, Area};
use fer_rt::svc::Client;
use fer_rt::svc_protocol::{self as sp, audio::*, Rsp};
use fer_rt::{println, sys};
use hdacore::player::{Ring, SharedRing};
use hdacore::wav::{self, Wav};

/// Número do programa no catálogo do kernel (`kernel/src/runtime/process.rs::PROG_AUDIO`).
pub const PROG_AUDIO: u32 = 26;
/// FS (/downloads/som.txt) | IPC | PCI | DMA (só o controlador HD Audio da lista do kernel).
pub const AUDIO_CAPS: u32 = 1 | 2 | 128 | 256;
/// Quanto do fluxo manter no anel do serviço (s). O anel compartilhado tem ~1,4 s a 44,1 kHz.
const AHEAD_SECS: f32 = 1.2;

/// Uma faixa embutida tocando: vai para o serviço como fluxo, convertida aos poucos.
struct Track { wav: Wav<'static>, next: usize }

struct Stream { ring: SharedRing, rate: u32, sent: u64, w: u64, eof_sent: bool }

pub struct Som {
    cli: Option<Client>,
    pub sup: Supervised,
    pcm: Option<Area>,
    pub status: String,
    ready: bool,
    hello: bool,
    stream: Option<Stream>,
    /// a música vem de um arquivo (o `media::Playback` enche o anel); senão, de uma faixa embutida
    stream_on: bool,
    track: Option<String>,
    embedded: Option<Track>,
    ctl: (u32, bool, bool),
    misses: u32,
    restream: Option<f32>,
    /// C22.9: um OP_STOP que não coube na fila do serviço (vai de novo na próxima volta)
    stop_pending: bool,
    pub crash_at: u64,
    /// teste: toca a 1a faixa embutida por uns segundos e confere a posição e o relógio que voltam do serviço
    pub selftest: bool,
    test_t0: u64,
    test_logged: u32,
}

impl Som {
    pub fn new() -> Som {
        Som { cli: None, sup: Supervised::new("audio-svc"), pcm: None, status: "som: ainda nao iniciado".into(), ready: false, hello: false,
              stream: None, stream_on: false, track: None, embedded: None, ctl: (u32::MAX, false, false), misses: 0, restream: None, stop_pending: false, crash_at: 0, selftest: false, test_t0: 0, test_logged: 0 }
    }

    fn h64(&self, off: usize) -> Option<&'static AtomicU64> {
        // SEGURANCA: área própria com PCM_PAGES páginas; campos alinhados a 8
        self.pcm.as_ref().map(|a| unsafe { &*(a.address().add(off) as *const AtomicU64) })
    }
    fn h32(&self, off: usize) -> Option<&'static AtomicU32> {
        self.pcm.as_ref().map(|a| unsafe { &*(a.address().add(off) as *const AtomicU32) })
    }
    fn hf(&self, off: usize) -> Option<f32> { self.h32(off).map(|v| f32::from_bits(v.load(Ordering::Acquire))) }

    /// Lança o serviço. Nunca espera: o "subi" chega depois, pelo `update`.
    pub fn start(&mut self) -> String {
        match sys::spawn(PROG_AUDIO, AUDIO_CAPS, fer_rt::app_protocol::TO_PARENT) {
            Ok((ep, pid)) => {
                crate::ipc::set_audio_ep(ep);
                self.sup.started(pid);
                let mut c = match Client::attach(ep, pid, "fer:gui:som") { Ok(c) => c, Err(e) => { self.status = format!("som: area recusada ({:?})", e); return self.status.clone(); } };
                if self.pcm.is_none() {
                    match Area::create("fer:gui:fluxo", PCM_PAGES, kk::B_READ_AREA | kk::B_WRITE_AREA | kk::B_CLONEABLE_AREA) {
                        Ok(a) => self.pcm = Some(a),
                        Err(e) => { self.status = format!("som: area do fluxo recusada ({:?})", e); return self.status.clone(); }
                    }
                }
                let _ = c.post(OP_PCM_AREA, self.pcm.as_ref().map_or(0, |a| a.id() as u64), 0);
                self.cli = Some(c);
                self.hello = false;
                self.ready = false;
                self.ctl = (u32::MAX, false, false);
                self.misses = 0;
                self.status = "som: iniciando o audio-svc".into();
                println!("[fer] audio-svc lancado (pid {}, endpoint {}): som fora da interface", pid, ep);
                format!("som: audio-svc lancado (pid {})", pid)
            }
            Err(e) => { self.status = format!("som: sem audio-svc (spawn errno {})", e); self.status.clone() }
        }
    }

    fn absorb(&mut self, m: &[u8; 72]) -> Option<Rsp> {
        let (k, p) = crate::ipc::parts(m);
        match k {
            sp::K_RSP => Rsp::decode(p),
            sp::K_HELLO => {
                self.status = String::from_utf8_lossy(p).into_owned();
                self.hello = true;
                println!("[fer] audio-svc: {}", self.status);
                None
            }
            _ => None,
        }
    }

    /// Pedido com resposta (só os que precisam: começar um fluxo). Prazo curto: o serviço responde em milissegundos.
    fn call(&mut self, op: u16, a: u64, b: u64) -> Option<i64> {
        let mut cli = self.cli.take()?;
        let me = self as *mut Som;
        let r = cli.call(op, a, b, &[], 400,
            // SEGURANCA: um fio só; `self` não é tocado por mais ninguém durante a chamada
            &mut || { crate::ipc::pump(); while let Some(m) = crate::ipc::next_audio() { if let Some(r) = unsafe { (*me).absorb(&m) } { return Some(r); } } None },
            &mut || crate::jobs::pause_reply());
        self.cli = Some(cli);
        match r {
            Ok((res, _)) => { self.misses = 0; Some(res) }
            Err(e) => {
                self.misses += 1;
                println!("[som] audio-svc sem resposta ({:?}; {} seguidas)", e, self.misses);
                // travado de vez: encerra para o supervisor recriar (o kernel solta o hardware dele)
                if self.misses >= 3 { if let Some(pid) = self.sup.pid { println!("[supervisor] audio-svc travado; encerrando para recriar"); let _ = sys::terminate(pid, 99); } }
                None
            }
        }
    }
    /// Comando sem resposta; `false` = não entrou na fila do serviço (cheia) ou sem serviço.
    fn post(&mut self, op: u16, a: u64, b: u64) -> bool { self.cli.as_mut().is_some_and(|c| c.post(op, a, b)) }

    /// Começa um fluxo no serviço a partir de `start` (s): o anel compartilhado volta a zero.
    fn begin(&mut self, ring: SharedRing, start: f32) {
        self.stop_pending = false; // o fluxo novo substitui o que havia: um OP_STOP velho não pode matá-lo
        let (rate, base) = { let r = ring.borrow(); (r.rate, r.base()) };
        let from = (start.max(0.0) as f64 * rate as f64) as u64;
        let mut start = start;
        // o serviço começa onde há dados aqui
        if from < base { start = base as f32 / rate as f32; }
        let ok = self.ready && self.call(OP_STREAM, rate as u64, start.to_bits() as u64) == Some(0);
        if !ok { self.restream = Some(start); }
        self.stream = Some(Stream { ring, rate, sent: (start as f64 * rate as f64) as u64, w: 0, eof_sent: false });
    }

    /// Passa para o anel compartilhado o que ainda não foi.
    fn transfer(&mut self) {
        let (Some(w), Some(r), Some(a)) = (self.h64(H_W), self.h64(H_R), self.pcm.as_ref()) else { return };
        let ahead = self.hf(H_AHEAD).unwrap_or(0.0);
        let Some(st) = self.stream.as_mut() else { return };
        let rv = r.load(Ordering::Acquire);
        // SEGURANCA: o anel começa em RING_OFF e tem RING_FRAMES quadros
        let base = unsafe { a.address().add(RING_OFF) as *mut i16 };
        let mut tmp = [0i16; 2048];
        let limit = (AHEAD_SECS * st.rate as f32) as u64;
        let mut budget = limit.saturating_sub((ahead * st.rate as f32) as u64 + st.w.saturating_sub(rv));
        while budget > 0 {
            let free = RING_FRAMES as u64 - st.w.saturating_sub(rv);
            if free == 0 { break; }
            let at = (st.w % RING_FRAMES as u64) as usize;
            let want = (free as usize).min(RING_FRAMES - at).min(tmp.len() / 2).min(budget as usize);
            let n = st.ring.borrow().copy_frames(st.sent, &mut tmp[..want * 2]);
            if n == 0 { break; }
            for k in 0..n * 2 { unsafe { core::ptr::write_volatile(base.add(at * 2 + k), tmp[k]) }; }
            st.w += n as u64;
            st.sent += n as u64;
            budget -= n as u64;
            w.store(st.w, Ordering::Release);
        }
        let done = { let rr = st.ring.borrow(); rr.eof && st.sent >= rr.end() };
        if done && !st.eof_sent { st.eof_sent = true; if !self.post(OP_EOF, 0, 0) { if let Some(st) = self.stream.as_mut() { st.eof_sent = false; } } }
    }

    /// Faixa embutida: converte aos poucos (mantém ~2 s à frente da posição do serviço).
    fn top_up(&mut self) {
        let pos = self.stream_pos();
        let (Some(t), Some(st)) = (self.embedded.as_mut(), self.stream.as_ref()) else { return };
        let mut ring = st.ring.borrow_mut();
        let goal = ((pos + 2.0) * t.wav.rate as f32) as u64;
        let mut buf = [0i16; 1024];
        while ring.end() < goal && t.next < t.wav.frames() {
            let n = (t.wav.frames() - t.next).min(buf.len() / 2);
            for k in 0..n {
                let (l, r) = t.wav.frame(t.next + k);
                buf[2 * k] = l.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                buf[2 * k + 1] = r.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            }
            ring.push(&buf[..n * 2]);
            t.next += n;
        }
        if t.next >= t.wav.frames() { ring.eof = true; }
    }

    fn set_embedded(&mut self, title: Option<&str>, pos: f32) {
        let w = title.and_then(|t| crate::music_data::TRACKS.iter().find(|x| x.2 == t)).and_then(|x| wav::parse(x.3).ok());
        match w {
            Some(wav) => {
                let start = pos.clamp(0.0, wav.seconds());
                let next = (start as f64 * wav.rate as f64) as usize;
                let ring: SharedRing = Rc::new(RefCell::new(Ring::new(wav.rate, start)));
                self.embedded = Some(Track { wav, next });
                self.begin(ring, start);
            }
            None => { self.embedded = None; self.stream = None; self.stop_pending = !self.post(OP_STOP, 0, 0); }
        }
    }

    /// Vigia o serviço: caiu? (pids não se repetem)
    fn supervise(&mut self, now: u64) {
        if let Some(pid) = self.sup.pid {
            if !sys::proc_alive_cached(pid) {
                self.cli = None;
                self.ready = false;
                crate::ipc::set_audio_ep(0);
                let v = self.sup.died(now);
                match v {
                    Verdict::Scheduled { at_ms } => println!("[supervisor] audio-svc caiu; recriando em {} ms", at_ms.saturating_sub(now)),
                    Verdict::Cooling { until_ms } => println!("[supervisor] audio-svc caiu varias vezes seguidas; nova tentativa em {} s", until_ms.saturating_sub(now) / 1000),
                    Verdict::GaveUp => println!("[supervisor] audio-svc caiu demais desde o boot; desisti"),
                    Verdict::Fine => {}
                }
                // a música continua de onde estava quando o serviço voltar
                if self.stream.is_some() { self.restream = Some(self.hf(H_POS).unwrap_or(0.0)); }
                self.status = "som: o driver caiu; recriando".into();
            }
        }
        if self.sup.pid.is_none() && self.sup.due(now) && self.sup.verdict() != Verdict::GaveUp {
            let fell = self.sup.fell_at;
            self.start();
            if self.cli.is_some() && self.sup.restarts > 0 { println!("[supervisor] audio-svc recriado em {} ms depois da queda ({}a vez)", sys::time_ms().saturating_sub(fell), self.sup.restarts); }
        }
    }

    /// A cada quadro. `title`/`pos`/`playing` vêm do app Música e `vol` é o volume do sistema (0..1, até 2 com o
    /// reforço liberado) e `envolvente` liga o realce do `hdacore::realce` (C27.5).
    pub fn update(&mut self, title: Option<&str>, pos: f32, playing: bool, vol: f32, envolvente: bool) {
        let now = sys::time_ms();
        self.supervise(now);
        if self.cli.is_none() { return; }
        crate::ipc::pump();
        while let Some(m) = crate::ipc::next_audio() { let _ = self.absorb(&m); }
        if self.crash_at != 0 && now >= self.crash_at {
            self.crash_at = 0;
            if let Some(c) = self.cli.as_ref() { println!("[supervisor] teste: derrubando o audio-svc de proposito"); let _ = sys::send(c.ep, sp::K_CRASH_TEST, &[]); }
        }
        if !self.ready {
            // pronto = o serviço disse "subi" e o driver ligou (bit 0 do cabeçalho)
            let up = self.hello && self.h32(H_FLAGS).is_some_and(|f| f.load(Ordering::Acquire) & 1 != 0);
            if !up { return; }
            self.ready = true;
            if let Some(start) = self.restream.take() {
                if let Some(st) = self.stream.take() { self.begin(st.ring, start); }
            }
        }
        // teste: a 1a faixa embutida por 4 s, duas vezes (antes e depois da queda de teste), tocando
        let (mut title, mut playing) = (title, playing);
        // C22.8: a 2a janela de 4 s só começa depois da queda de teste e com o serviço recriado pronto (antes ela podia
        // começar antes da queda e acabar 0,1 s depois da volta: a medida dependia do relógio da máquina)
        let wait_crash = self.test_logged == 1 && self.crash_at != 0;
        if self.selftest && self.test_logged < 2 && title.is_none() && !wait_crash {
            if self.test_t0 == 0 { self.test_t0 = now; }
            if now.saturating_sub(self.test_t0) < 4_000 { title = Some(crate::music_data::TRACKS[0].2); playing = true; }
            else {
                println!("[fer] teste som: faixa embutida pelo audio-svc: posicao {:.2} s, relogio {} ({})", self.stream_pos(),
                    self.audio_clock().map_or("nenhum".into(), |c| format!("{:.2} s", c)), self.diag_line());
                self.test_logged += 1;
                self.test_t0 = 0;
            }
        }
        if !self.stream_on {
            let cur = title.map(String::from);
            if cur != self.track {
                self.track = cur;
                self.set_embedded(title, pos);
            } else if self.embedded.is_some() && (pos - self.stream_pos()).abs() > 0.45 && self.audio_clock().is_some() {
                // pulo pedido pelo usuário que o som ainda não seguiu
                self.set_embedded(title, pos);
            }
            self.top_up();
        }
        // C22.9: parar e tocar/pausar não podem se perder (a fila do serviço cheia jogava o comando fora: o som do vídeo
        // seguia tocando depois de fechado). Sem vaga, tenta de novo na volta seguinte.
        if self.stop_pending && self.post(OP_STOP, 0, 0) { self.stop_pending = false; }
        let key = (vol.to_bits(), playing, envolvente);
        if key != self.ctl && self.post(OP_CTL, vol.to_bits() as u64, playing as u64 | (envolvente as u64) << 1) { self.ctl = key; }
        self.transfer();
        if !self.stream_on { self.trim_history(); }
    }

    /// Troca a música por um fluxo de PCM (arquivo MP3/WAV). O anel já nasce com `start_secs`.
    pub fn set_stream(&mut self, ring: SharedRing, start_secs: f32) {
        self.stream_on = true;
        self.embedded = None;
        self.begin(ring, start_secs);
    }
    /// Volta às faixas embutidas (a próxima `update` reconfigura a fonte pelo título).
    pub fn clear_stream(&mut self) {
        if self.stream_on { self.stream_on = false; self.track = None; self.stream = None; self.stop_pending = !self.post(OP_STOP, 0, 0); }
    }
    pub fn streaming(&self) -> bool { self.stream_on }
    pub fn stream_pos(&self) -> f32 { self.hf(H_POS).unwrap_or(0.0) }
    /// Quanto já está decodificado à frente do que toca (aqui e no serviço).
    pub fn stream_buffered(&self) -> f32 {
        let Some(st) = self.stream.as_ref() else { return 0.0 };
        (st.ring.borrow().end() as f32 / st.rate as f32 - self.stream_pos()).max(0.0)
    }
    /// Joga fora o que já tocou e já foi para o serviço (guarda 1 s).
    pub fn trim_history(&self) {
        let Some(st) = self.stream.as_ref() else { return };
        let pos = (self.stream_pos() as f64 * st.rate as f64) as u64;
        st.ring.borrow_mut().trim_before(st.sent.min(pos).saturating_sub(st.rate as u64));
    }
    pub fn sound_ready(&self) -> bool { self.ready }
    /// Relógio do áudio: o que já saiu pelo alto-falante (o app Música e o vídeo seguem este).
    /// C22.9: o relógio do áudio AGORA, em segundos: o último valor do serviço mais o tempo real desde que ele valia
    /// (o serviço anda em voltas de 5 ms; lido uma vez por volta da interface, o relógio vinha em degraus de até 5 ms, e
    /// o quadro escolhido por ele trocava de lugar perto da borda do vblank). `None` = sem relógio ou serviço antigo.
    pub fn audio_clock_now(&self) -> Option<f64> {
        let (seq, at) = (self.h32(H_CLOCK_SEQ)?, self.h64(H_CLOCK_AT)?);
        for _ in 0..4 {
            let s0 = seq.load(Ordering::Acquire);
            if s0 & 1 != 0 { core::hint::spin_loop(); continue; }
            let c = self.h32(H_CLOCK)?.load(Ordering::Acquire);
            let a = at.load(Ordering::Acquire);
            if seq.load(Ordering::Acquire) != s0 { continue; }
            if !self.ready || c == u32::MAX || a == 0 { return None; }
            let now = fer_rt::kernel_kit::system_time();
            // no máximo 60 ms adiante (o serviço parou de publicar: não inventa)
            let ahead = now.saturating_sub(a).min(60_000) as f64 / 1e6;
            return Some(f32::from_bits(c) as f64 + ahead);
        }
        None
    }
    pub fn audio_clock(&self) -> Option<f32> {
        let c = self.h32(H_CLOCK)?.load(Ordering::Acquire);
        (self.ready && c != u32::MAX).then(|| f32::from_bits(c))
    }
    pub fn diag_line(&self) -> String {
        if !self.ready { return format!("driver de som: NÃO iniciou ({})", self.status); }
        format!("driver de som: pronto em processo proprio (audio-svc, recriado {} vez(es)) | {} | fluxo ligado: {} | anel: {:.1} s à frente, posição {:.1} s | perdas {}",
            self.sup.restarts, self.status, if self.stream_on { "sim" } else { "não" }, self.stream_buffered(), self.stream_pos(),
            self.h32(H_UNDERRUNS).map_or(0, |u| u.load(Ordering::Relaxed)))
    }
    /// C22.9: linha "Som" do Monitor (vazia sem música tocando): falhas do fluxo, estouros do DMA, folga e atraso do
    /// serviço. Diz de onde vem um estalo: falta de música no anel (decodificação/interface), estouro (o serviço chegou
    /// tarde) ou nenhum dos dois (chiado de hardware: snoop/TCSEL, ver `/downloads/som.txt`).
    pub fn monitor_line(&self) -> String {
        if !self.ready || !self.ctl.1 || self.stream.is_none() { return String::new(); }
        let g = |o: usize| self.h32(o).map_or(0, |v| v.load(Ordering::Relaxed));
        let (starve, late, low, dma) = (g(H_STARVE), g(H_LATE_MAX), g(H_LOW_AHEAD), g(H_UNDERRUNS));
        format!("Som: faltas da música {} ms · estouros do DMA {} · folga mínima {} · pior atraso do serviço {:.1} ms · anel {:.1} s",
            starve / 48, dma, if low == u32::MAX { String::from("—") } else { format!("{:.0} ms", low as f32 / 1000.0) }, late as f32 / 1000.0, self.stream_buffered())
    }
    /// O som é alimentado pelo serviço em tempo real: nada a silenciar aqui.
    pub fn quiesce_now(&mut self) {}
    /// Toca um som do sistema (sem driver, o pedido é descartado).
    pub fn play(&mut self, s: Sound) {
        if !self.ready { return; }
        if let Some(i) = SOUNDS.iter().position(|&n| n == s.file()) { self.post(OP_SOUND, i as u64, 0); }
    }
    /// C30: banco de sons de um app `.fer` (área clonável com `G8BK` + WAVs): o serviço guarda os sons.
    pub fn load_bank(&mut self, area: i32) -> bool { self.ready && self.call(OP_BANK, area as u64, 0) == Some(0) }
    /// C30: toca/para um som do banco (`op`: 0 toca, 1 loop, 2 para o loop desse som, 3 para todos).
    pub fn bank_sound(&mut self, slot: u8, gain: f32, op: u8) {
        if !self.ready { return; }
        let g = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 0.0 };
        self.post(OP_BANK_SOUND, slot as u64 | (op as u64) << 8, g.to_bits() as u64);
    }
    /// Há fluxo indo para o serviço: o laço principal volta logo para manter o anel cheio.
    pub fn busy(&self) -> bool { self.stream.is_some() && self.ctl.1 } // C22.1: pausado não acelera o laço
}
