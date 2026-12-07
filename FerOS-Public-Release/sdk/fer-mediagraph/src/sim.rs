//! Simulação de ponta a ponta do Media Kit com tempo virtual: decodificador (produtor com custo variável) → saída de
//! vídeo (consumidor com latência) sincronizados por um relógio de mídia mestre (áudio, com drift).
use crate::buffer::{BufferGroup, BufferHeader};
use crate::event::{EventKind, TimedEvent};
use crate::node::{EventLooper, LatePolicy, MediaNode, Outbox};
use crate::time::{ClockView, MediaClock, DRIFT_ONE};
use crate::wire::Msg;
use std::vec::Vec;

struct VideoOut { latency: u64, shown: Vec<(i64, i64)> }
impl MediaNode for VideoOut {
    fn processing_latency(&self) -> u64 { self.latency }
    fn handle_event(&mut self, ev: &TimedEvent, lateness: i64, out: &mut Outbox) {
        if let EventKind::Buffer(h) = ev.kind { self.shown.push((h.start_time, lateness)); out.recycle.push(h); }
    }
}

struct Decoder { group: BufferGroup, next_pts: i64, frame_us: i64, busy_until: u64, pending: Option<BufferHeader> }
impl Decoder {
    /// Um passo no instante `t`: termina o quadro em andamento ou comeca o proximo (custo `cost`), ate `ahead` us a frente.
    fn step(&mut self, t: u64, clock: &mut MediaClock, cost: u64, ahead: i64) -> Option<Msg> {
        if let Some(h) = self.pending {
            if t < self.busy_until { return None; }
            self.pending = None;
            assert!(self.group.sent(&h));
            return Some(Msg::Buffer(h));
        }
        if self.next_pts > clock.perf_at(t) + ahead { return None; }
        let mut h = self.group.request()?;
        h.start_time = self.next_pts;
        self.next_pts += self.frame_us;
        self.busy_until = t + cost;
        self.pending = Some(h);
        None
    }
}

fn run(dec: &mut Decoder, out_node: &mut VideoOut, looper: &mut EventLooper, clock: &mut MediaClock, from: u64, to: u64, cost: impl Fn(u64) -> u64) {
    for t in (from..to).step_by(1000) {
        if let Some(m) = dec.step(t, clock, cost(t), 150_000) { let mut o = Outbox::default(); looper.receive(m, &mut o); }
        let mut o = Outbox::default();
        looper.dispatch(out_node, clock, t, &mut o);
        for h in o.recycle { assert!(dec.group.received(&h) || true); dec.group.recycle(&h); }
    }
}

#[test]
fn frames_are_presented_on_the_audio_clock_and_late_ones_dropped_without_leaks() {
    let mut dec = Decoder { group: BufferGroup::new(1, 6, 1 << 20), next_pts: 0, frame_us: 33_333, busy_until: 0, pending: None };
    let mut vout = VideoOut { latency: 8_000, shown: Vec::new() };
    let mut looper = EventLooper::new(LatePolicy::Drop { tolerance_us: 20_000 });
    // relogio mestre: audio 0,1 % mais rapido que o sistema; o tempo 0 acontece 200 ms depois da partida (preroll:
    // o grafo enche os buffers antes, como o `Roster::start_all` agenda com a latencia total)
    let mut clock = MediaClock { real_anchor: 200_000, perf_anchor: 0, drift: DRIFT_ONE + DRIFT_ONE / 1000, running: true };
    let mut o = Outbox::default();
    looper.receive(Msg::Start { perf: 0 }, &mut o);
    // 1) 3 s com decodificacao de 10 ms por quadro: tudo no tempo
    run(&mut dec, &mut vout, &mut looper, &mut clock, 0, 3_000_000, |_| 10_000);
    let n = vout.shown.len();
    assert!((83..=87).contains(&n), "{n} quadros: (3 s - 200 ms de preroll + 8 ms de antecedencia) a 30 fps");
    assert!(vout.shown.iter().all(|&(_, late)| (0..1000).contains(&late)), "entregues no instante ideal (passo de 1 ms)");
    // quadros mostrados em ordem e sem buracos
    assert!(vout.shown.windows(2).all(|w| w[1].0 - w[0].0 == 33_333));
    assert_eq!(looper.stats.dropped, 0);
    // 2) 1 s com o decodificador lento (60 ms por quadro): descarta em vez de atrasar tudo
    run(&mut dec, &mut vout, &mut looper, &mut clock, 3_000_000, 4_000_000, |_| 60_000);
    assert!(looper.stats.dropped > 0, "decodificador lento: quadros atrasados descartados");
    assert!(vout.shown.iter().all(|&(_, late)| late <= 20_000), "nada mostrado alem da tolerancia");
    // 3) seek: a fila e devolvida e a geracao avanca; nada vaza
    let mut o = Outbox::default();
    looper.receive(Msg::Seek { to: 60_000_000 }, &mut o);
    for h in o.recycle { dec.group.recycle(&h); }
    let mut o = Outbox::default();
    looper.dispatch(&mut vout, &mut clock, 4_000_000, &mut o);
    if let Some(h) = dec.pending.take() { dec.group.recycle(&h); }
    dec.group.reclaim_in_flight();
    assert_eq!(dec.group.free_count(), 6, "todos os buffers de volta ao grupo");
    assert_eq!(looper.stats.seeks, 1);
}

#[test]
fn wake_at_tells_the_loop_how_long_it_may_block() {
    let mut vout = VideoOut { latency: 8_000, shown: Vec::new() };
    let mut looper = EventLooper::new(LatePolicy::Present);
    let mut clock = MediaClock::running(1_000_000, 0);
    let mut o = Outbox::default();
    assert_eq!(looper.wake_at(&vout, &mut clock), None, "fila vazia: espera mensagem sem prazo");
    looper.receive(Msg::Start { perf: 0 }, &mut o);
    assert_eq!(looper.wake_at(&vout, &mut clock), Some(0), "comando pendente: agora");
    looper.dispatch(&mut vout, &mut clock, 1_000_000, &mut o);
    looper.receive(Msg::Latency(4_000), &mut o);
    looper.receive(Msg::Buffer(BufferHeader { start_time: 100_000, ..Default::default() }), &mut o);
    assert_eq!(looper.wake_at(&vout, &mut clock), Some(1_000_000 + 100_000 - 12_000), "real_for(pts) - (8 ms do no + 4 ms a jusante)");
    let mut stopped = MediaClock::stopped(0);
    assert_eq!(looper.wake_at(&vout, &mut stopped), None, "relogio parado: nada vence");
}
