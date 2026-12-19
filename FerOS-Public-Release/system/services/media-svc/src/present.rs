//! C3.175 — **nó de saída de vídeo do Media Kit** dentro do `media-svc`.
//!
//! Antes, o decodificador mandava `K_FRAME` assim que um quadro ficava pronto e a GUI ficava com a fila. Agora o
//! grafo é o do BeOS:
//!
//! ```text
//!  decodificador (thread principal, prioridade 20)  ──porta "fer:vout"──▶  saída de vídeo (thread, prioridade 100)
//!        ▲                                                                     │ K_FRAME no instante certo
//!        └──────────────── porta "fer:vout:recycle" (descartes, seek) ◀────────┘──────────────▶ GUI
//! ```
//!
//! Os pixels ficam nas superfícies compartilhadas (as "áreas" do grafo); pelas portas só passam cabeçalhos com o
//! carimbo de tempo. O relógio é uma **fonte de tempo do kernel** (`fer:media:clock`) que este serviço publica a partir
//! do `K_CLOCK` da GUI (o relógio do áudio) com um estimador de drift; a thread de saída acorda em
//! `real_for(pts) − latência` e entrega o quadro, ou o descarta se passou da tolerância (o buffer volta ao
//! decodificador pela porta de reciclagem). Com o relógio parado (antes do primeiro `K_CLOCK`, ou em pausa) entrega na
//! hora, como antes. Qualquer falha ao montar isso (porta, fonte de tempo, thread) deixa o caminho antigo.
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use fermedia::proto::{self, Frame};
use fer_mediagraph::buffer::BufferHeader;
use fer_mediagraph::event::{EventKind, TimedEvent};
use fer_mediagraph::node::{EventLooper, LatePolicy, MediaNode, Outbox};
use fer_mediagraph::priority::{suggest_thread_priority, Purpose, RtBudget};
use fer_mediagraph::rt::{self, KernelClock};
use fer_mediagraph::time::{ClockView, DriftEstimator};
use fer_mediagraph::wire::Msg;
use fer_rt::kernel_kit::{self as kk, Port, TimeSource};
use fer_rt::println;

/// Antecedência com que a GUI recebe o quadro. C3.176: 24 → 50 ms (um quadro e meio a 30 qps): a GUI só mostra o
/// quadro na hora dele, então chegar cedo não custa nada, e chegar tarde é travada.
const GUI_LEAD_US: u64 = 50_000;
/// Passou disso do instante ideal: o quadro é descartado. C3.176: 60 → 120 ms; a fila de prontos da GUI já pula
/// sozinha o quadro que ficou para trás, aqui só se descarta o que está claramente perdido.
const LATE_TOLERANCE_US: u64 = 120_000;
const MAX_OUT: usize = 16;

static CLIENT: AtomicU32 = AtomicU32::new(0);
static EPOCH: AtomicI32 = AtomicI32::new(1);
static OUT_VA: [AtomicU64; MAX_OUT] = [const { AtomicU64::new(0) }; MAX_OUT];
static OUT_GTT: [AtomicU32; MAX_OUT] = [const { AtomicU32::new(0) }; MAX_OUT];
pub static SHOWN: AtomicU64 = AtomicU64::new(0);
pub static DROPPED: AtomicU64 = AtomicU64::new(0);
pub static MAX_LATE_US: AtomicU64 = AtomicU64::new(0);
pub static THROTTLES: AtomicU64 = AtomicU64::new(0);
pub static RT_OK: AtomicU32 = AtomicU32::new(0);
/// C3.176: superfícies que o nó de saída devolveu e o decodificador ainda não pegou. Com zero, o decodificador pode
/// dormir na caixa de mensagens da GUI (acorda na hora com o `K_RELEASE`), como antes da C3.175.
pub static RECYCLE_PENDING: AtomicU32 = AtomicU32::new(0);
/// C3.177: travas de segurança do nó de saída (contadores para o diagnóstico).
/// Quadros cujo instante calculado estava longe demais no futuro (relógio errado): entregues na hora.
pub static CLOCK_BAD: AtomicU64 = AtomicU64::new(0);
/// Vezes que muitos descartes seguidos fizeram o nó parar de descartar por um tempo (a GUI decide sozinha).
pub static RELAXED: AtomicU64 = AtomicU64::new(0);
/// Quadros na fila do nó agora, instante (µs) da última entrega e o atraso calculado do último quadro.
pub static QUEUED: AtomicU32 = AtomicU32::new(0);
pub static LAST_SHOWN_US: AtomicU64 = AtomicU64::new(0);
pub static LAST_DUE_IN_US: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);
pub static CLOCKS: AtomicU64 = AtomicU64::new(0);
pub static PORT_ERRORS: AtomicU64 = AtomicU64::new(0);
/// Um quadro nunca espera mais que isto no nó (mesmo que o relógio diga o contrário).
/// C27.5: 400 -> 900 ms: agora há até 16 quadros prontos (0,67 s a 24 por segundo); mais que isto é relógio errado.
const MAX_HOLD_US: u64 = 900_000;
/// Descartes seguidos sem nenhuma entrega que desligam o descarte por `RELAX_US`.
const MAX_DROPS_IN_A_ROW: u64 = 6;
const RELAX_US: u64 = 2_000_000;

/// O lado do decodificador (thread principal).
pub struct Presenter {
    frames: Port,
    recycle: Port,
    clock: TimeSource,
    est: DriftEstimator,
    last_perf: i64,
    epoch: i32,
    last_clock: (f64, u64, bool),
}

/// Prioridade da thread principal (decodificador). C3.176: `B_NORMAL` (10), abaixo da interface (15): quem decodifica
/// nunca toma o processador de quem põe o quadro na tela (na C3.175 era 20 e as faixas do plano esperavam por ele).
pub fn decoder_priority() {
    let p = suggest_thread_priority(Purpose::VideoDecode);
    match kk::set_thread_priority(0, p) {
        Ok(_) => println!("[fermedia] decodificador na prioridade {} (B_NORMAL, abaixo da interface)", p),
        Err(e) => println!("[fermedia] prioridade do decodificador recusada ({:?}); fica na normal", e),
    }
}

impl Presenter {
    pub fn start() -> Option<Presenter> {
        let frames = Port::create(16, "fer:vout").map_err(|e| println!("[fermedia] porta fer:vout: {:?}", e)).ok()?;
        let recycle = Port::create(32, "fer:vout:recycle").ok()?;
        let clock = TimeSource::create("fer:media:clock").map_err(|e| println!("[fermedia] fonte de tempo: {:?}", e)).ok()?;
        let (f, r, c) = (frames.id(), recycle.id(), clock.id());
        fer_rt::thread::spawn_with_stack(64 * 1024, move || output_main(f, r, c)).or_else(|| { println!("[fermedia] thread da saida de video nao subiu"); None })?;
        println!("[fermedia] Media Kit: saida de video em thread propria (porta {}, reciclagem {}, relogio {})", f, r, c);
        Some(Presenter { frames, recycle, clock, est: DriftEstimator::new(), last_perf: i64::MIN, epoch: 1, last_clock: (0.0, 0, false) })
    }

    /// Entrega um quadro ao nó de saída. `false` = fila cheia ou porta fechada: o chamador manda direto (caminho antigo).
    pub fn submit(&self, client: Option<u32>, idx: usize, gen: u16, pts_us: i64, va: u64, gtt: u32) -> bool {
        let Some(c) = client else { return false };
        if idx >= MAX_OUT { return false; }
        CLIENT.store(c, Ordering::Relaxed);
        OUT_VA[idx].store(va, Ordering::Relaxed);
        OUT_GTT[idx].store(gtt, Ordering::Relaxed);
        let h = BufferHeader { area: self.epoch, id: idx as u16, gen: gen as u32, size: 0, start_time: pts_us, flags: 0 };
        rt::try_send(&self.frames, &Msg::Buffer(h)).is_ok()
    }

    /// `K_CLOCK` da GUI: o tempo do áudio no instante real `real` (C3.176: carimbado pela GUI; sem ele, a hora da
    /// chegada). Parado no mesmo valor = pausa.
    pub fn clock(&mut self, secs: f64, real: Option<u64>) {
        let now = real.unwrap_or_else(kk::system_time);
        let perf = (secs * 1e6) as i64;
        let c = if perf == self.last_perf { self.est.pause(now) } else { self.est.observe(now, perf) };
        self.last_perf = perf;
        CLOCKS.fetch_add(1, Ordering::Relaxed);
        self.last_clock = (secs, now, c.running);
        let _ = self.clock.publish(c.perf_anchor, c.real_anchor, c.drift, c.running);
    }

    /// Seek, troca de motor, fechar: a fila do nó de saída volta inteira e quadros velhos não chegam mais à GUI.
    /// Esvazia a fila do nó. `new_pool`: as superfícies vão ser refeitas (abrir, fechar, trocar de motor) e nada da
    /// fila antiga pode voltar ao decodificador. C3.177: no "pular" (seek) o grupo é o mesmo e as superfícies que
    /// estavam na fila voltam normalmente (na C3.175/176 elas ficavam perdidas a cada pulo).
    pub fn flush_pool(&mut self, seek_to: Option<f64>, new_pool: bool) {
        if new_pool {
            self.epoch = self.epoch.wrapping_add(1).max(1);
            EPOCH.store(self.epoch, Ordering::Release);
        }
        let _ = rt::send(&self.frames, &Msg::Seek { to: seek_to.map_or(0, |t| (t * 1e6) as i64) });
        let now = kk::system_time();
        let c = match seek_to { Some(t) => { let c = self.est.reset(now, (t * 1e6) as i64); self.est.pause(now); c } None => self.est.pause(now) };
        self.last_perf = i64::MIN;
        let _ = self.clock.publish(c.perf_anchor, c.real_anchor, c.drift, false);
    }

    pub fn flush(&mut self, seek_to: Option<f64>) { self.flush_pool(seek_to, true) }

    /// C3.201: epoch associado ao pool de saída ativo.
    pub fn epoch(&self) -> i32 { self.epoch }

    /// Texto do diagnóstico (C3.177).
    pub fn diag(&self) -> alloc::string::String {
        let now = kk::system_time();
        let last = LAST_SHOWN_US.load(Ordering::Relaxed);
        let (secs, real, running) = self.last_clock;
        alloc::format!(
            "no de saida de video (prioridade 100: {}):\n  entregues {}  descartados {}  na fila agora {}  ultima entrega ha {} ms\n  relogio errado (entregues na hora) {}  descarte suspenso {} vez(es)  atraso maximo {} us  proximo quadro em {} ms\n  K_CLOCK recebidos {}  ultimo {:.3} s (carimbo de {} ms atras)  relogio {}\n  devolucoes pendentes {}  limitacoes de CPU {}\n",
            if RT_OK.load(Ordering::Relaxed) != 0 { "sim" } else { "RECUSADA" },
            SHOWN.load(Ordering::Relaxed), DROPPED.load(Ordering::Relaxed), QUEUED.load(Ordering::Relaxed),
            if last == 0 { -1 } else { (now.saturating_sub(last) / 1000) as i64 },
            CLOCK_BAD.load(Ordering::Relaxed), RELAXED.load(Ordering::Relaxed), MAX_LATE_US.load(Ordering::Relaxed),
            LAST_DUE_IN_US.load(Ordering::Relaxed) / 1000,
            CLOCKS.load(Ordering::Relaxed), secs, now.saturating_sub(real) / 1000, if running { "andando" } else { "parado (entrega na hora)" },
            RECYCLE_PENDING.load(Ordering::Relaxed), THROTTLES.load(Ordering::Relaxed)) + &alloc::format!("  erros na porta {}\n", PORT_ERRORS.load(Ordering::Relaxed))
    }

    /// Buffers devolvidos pelo nó de saída (descartes e seek) desta sessão: `(superfície, geração)`.
    pub fn drain(&self, mut f: impl FnMut(i32, usize, u16)) {
        while let Ok(Some(m)) = rt::recv_until(&self.recycle, Some(0)) { self.take(m, &mut f); }
    }
    /// Espera até `us` por uma devolução (o decodificador ocioso dorme aqui em vez de girar).
    pub fn wait(&self, us: u64, mut f: impl FnMut(i32, usize, u16)) {
        if let Ok(Some(m)) = rt::recv_until(&self.recycle, Some(kk::system_time() + us)) { self.take(m, &mut f); }
        self.drain(f);
    }
    fn take(&self, m: Msg, f: &mut impl FnMut(i32, usize, u16)) {
        if let Msg::Recycle(h) = m {
            // C19: laço de compare_exchange (fetch_update virou try_update no Rust 1.9x; assim compila sem aviso em qualquer versão)
            let mut v = RECYCLE_PENDING.load(Ordering::Acquire);
            while let Err(cur) = RECYCLE_PENDING.compare_exchange_weak(v, v.saturating_sub(1), Ordering::AcqRel, Ordering::Acquire) { v = cur; }
            // C3.201: devoluções de epochs antigos pertencem aos pools aposentados, não devem ser descartadas.
            f(h.area, h.id as usize, h.gen as u16);
        }
    }

    pub fn report(&self) {
        println!("[fermedia-mediakit] saida de video: {} mostrados, {} descartados, atraso maximo {} us, prioridade 100 {}, {} limitacoes de CPU",
            SHOWN.load(Ordering::Relaxed), DROPPED.load(Ordering::Relaxed), MAX_LATE_US.load(Ordering::Relaxed),
            if RT_OK.load(Ordering::Relaxed) != 0 { "ativa" } else { "recusada" }, THROTTLES.load(Ordering::Relaxed));
    }
}

/// Relógio parado = entrega na hora (preroll e pausa: a GUI controla, como antes).
/// C3.177: e nenhum quadro espera mais que `MAX_HOLD_US`: se o relógio publicado mandar esperar mais que isso, ele
/// está errado (relógio da GUI parado, carimbo de tempo fora, estimativa torta) e o quadro sai agora — a GUI ainda
/// o mostra na hora dele pela fila de prontos. Assim o nó nunca segura o vídeo, que é o que se via: só o 1º quadro.
struct Preroll(KernelClock);
impl ClockView for Preroll {
    fn perf_at(&mut self, real: u64) -> i64 { self.0.perf_at(real) }
    fn real_for(&mut self, perf: i64) -> Option<u64> {
        let now = kk::system_time();
        match self.0.real_for(perf) {
            None => Some(0),
            Some(r) if r > now + MAX_HOLD_US + GUI_LEAD_US => {
                CLOCK_BAD.fetch_add(1, Ordering::Relaxed);
                LAST_DUE_IN_US.store((r - now) as i64, Ordering::Relaxed);
                Some(0)
            }
            Some(r) => { LAST_DUE_IN_US.store(r as i64 - now as i64, Ordering::Relaxed); Some(r) }
        }
    }
}

struct VideoOut { recycle: Port }
impl MediaNode for VideoOut {
    fn processing_latency(&self) -> u64 { 1_000 }
    fn handle_event(&mut self, ev: &TimedEvent, lateness: i64, out: &mut Outbox) {
        let EventKind::Buffer(h) = ev.kind else { return };
        let idx = h.id as usize;
        if h.area != EPOCH.load(Ordering::Acquire) || idx >= MAX_OUT { out.recycle.push(h); return; }
        let f = Frame { idx: idx as u8, gen: h.gen as u16, pts_us: h.start_time, va: OUT_VA[idx].load(Ordering::Relaxed), gtt: OUT_GTT[idx].load(Ordering::Relaxed), serial: h.area as u8 };
        let client = CLIENT.load(Ordering::Relaxed);
        let mut tries = 0;
        // C27: o quadro é evento na VOLTA da interface (os comandos dos apps vão pela ida e não o atrasam)
        while fer_rt::rodovia::avisar(client, proto::K_FRAME, &f.encode()) < 0 {
            tries += 1;
            if tries > 20 { out.recycle.push(h); return; }
            kk::snooze(1_000);
        }
        SHOWN.fetch_add(1, Ordering::Relaxed);
        LAST_SHOWN_US.store(kk::system_time(), Ordering::Relaxed);
        if lateness > 0 { MAX_LATE_US.fetch_max(lateness as u64, Ordering::Relaxed); }
    }
}
impl VideoOut {
    fn give_back(&self, out: Outbox) {
        for h in out.recycle { if rt::send(&self.recycle, &Msg::Recycle(h)).is_ok() { RECYCLE_PENDING.fetch_add(1, Ordering::AcqRel); } }
    }
}

fn output_main(frames: i32, recycle: i32, ts: i32) -> i64 {
    let prio = suggest_thread_priority(Purpose::VideoPlayback);
    if kk::set_thread_priority(0, prio).is_ok() { RT_OK.store(1, Ordering::Relaxed); }
    let frames = Port::from_id(frames);
    let mut node = VideoOut { recycle: Port::from_id(recycle) };
    let mut clock = Preroll(KernelClock { ts: TimeSource::from_id(ts) });
    let mut looper = EventLooper::new(LatePolicy::Drop { tolerance_us: LATE_TOLERANCE_US });
    looper.downstream_latency = GUI_LEAD_US;
    looper.running = true;
    // tempo real estrito: no maximo 20 % de cada 100 ms (entregar um quadro custa microssegundos; isto so pega um laco)
    let mut budget = RtBudget::new(100_000, 200);
    let (mut drops_in_a_row, mut relax_until) = (0u64, 0u64);
    loop {
        let deadline = looper.wake_at(&node, &mut clock);
        // C3.177: um erro na porta nao derruba a thread (se ela saisse, as superficies na fila dela nunca mais voltariam
        // ao decodificador e o video pararia no primeiro quadro); conta, espera 1 ms e segue
        let m = match rt::recv_until(&frames, deadline) {
            Ok(m) => m,
            Err(e) => { PORT_ERRORS.fetch_add(1, Ordering::Relaxed); if PORT_ERRORS.load(Ordering::Relaxed) < 4 { println!("[fermedia] no de saida: erro na porta {:?}", e); } kk::snooze(1_000); continue; }
        };
        let t0 = kk::system_time();
        let mut out = Outbox::default();
        if let Some(m) = m {
            if looper.receive(m, &mut out) == Some(Msg::Quit) { node.give_back(out); break; }
            // depois de um seek a fila foi devolvida; o laco continua rodando
            looper.running = true;
        }
        let (dropped, shown) = (looper.stats.dropped, SHOWN.load(Ordering::Relaxed));
        let now = kk::system_time();
        // C3.177: descartando tudo (decodificador atrás do relógio, ou relógio adiantado): para de descartar por 2 s e
        // deixa a GUI escolher o quadro; antes a tela ficava parada no último quadro mostrado
        if relax_until != 0 && now >= relax_until { relax_until = 0; looper.policy = LatePolicy::Drop { tolerance_us: LATE_TOLERANCE_US }; }
        looper.dispatch(&mut node, &mut clock, now, &mut out);
        let d = looper.stats.dropped - dropped;
        DROPPED.fetch_add(d, Ordering::Relaxed);
        if SHOWN.load(Ordering::Relaxed) != shown { drops_in_a_row = 0; } else { drops_in_a_row += d; }
        if drops_in_a_row >= MAX_DROPS_IN_A_ROW && relax_until == 0 {
            drops_in_a_row = 0;
            relax_until = now + RELAX_US;
            looper.policy = LatePolicy::Present;
            RELAXED.fetch_add(1, Ordering::Relaxed);
        }
        QUEUED.store(looper.queue.len() as u32, Ordering::Relaxed);
        node.give_back(out);
        let t1 = kk::system_time();
        if let Some(until) = budget.note(t1, t1 - t0) { THROTTLES.fetch_add(1, Ordering::Relaxed); kk::snooze_until(until); }
    }
    0
}
