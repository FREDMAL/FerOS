//! C22.9 — vídeo preso ao vblank (a parte pura, testável no host).
//!
//! Antes, a cada volta do laço (~3 ms), a interface escolhia o quadro pelo relógio do áudio e o escrevia na tela na
//! hora, sem olhar a varredura do painel (60 Hz). Um vídeo de 30 q/s deve ficar exatamente 2 varreduras em cada quadro;
//! com o instante da escrita variando alguns ms perto da borda de uma varredura, uns quadros ficavam 1 varredura e
//! outros 3: a "micro-travada" que se vê nos vídeos (e um rasgo onde a escrita cruzava o feixe).
//!
//! Agora o laço acorda pouco antes do próximo vblank, espera a borda (o contador de quadros 0x70040 anda no começo do
//! vblank), escolhe o quadro do instante e o copia logo em seguida, de cima para baixo, à frente do feixe. Este módulo:
//! - prevê o próximo vblank a partir da última borda vista (âncora) e do período;
//! - reancora quando o contador anda sem ninguém esperando (a volta chegou tarde);
//! - centra a fase: mede quanto o quadro escolhido já estava vencido na borda (`margem`) e ajusta, devagar, um
//!   deslocamento no relógio da escolha para a borda dos quadros cair no MEIO entre dois vblanks — longe dela, a
//!   variação do relógio não troca mais o quadro de varredura (o deslocamento fica dentro de ±¾ de varredura, ~12 ms,
//!   bem abaixo do que se percebe na sincronia com o som);
//! - mede a cadência: entre dois quadros escolhidos, quantas varreduras passaram contra quantas o tempo dos quadros pede.

/// Antes do vblank, a janela em que a volta espera a borda girando (µs).
pub const WINDOW_US: u64 = 2_000;
/// O laço acorda isto antes do vblank (µs): folga para o acordar atrasar sem perder a borda.
pub const PREWAKE_US: u64 = 1_600;

#[derive(Clone, Copy, Debug, Default)]
pub struct VStats {
    /// Quadros novos postos na tela.
    pub frames: u32,
    /// Quadros com a cadência quebrada (varreduras diferentes do que o tempo dos quadros pede, ou pulados).
    pub irregular: u32,
    /// Quadros que já estavam vencidos há mais de uma varredura na escolha (o decodificador entregou tarde).
    pub late_frames: u32,
    /// Vezes em que a volta chegou depois da borda (a cópia saiu tarde naquela varredura).
    pub late_edges: u32,
    /// Bordas esperadas girando e o tempo girando (µs).
    pub edges: u32,
    pub spin_us: u64,
    /// Tempo de cópia dos quadros (ms): soma e pior.
    pub blit_ms: f32,
    pub blit_max_ms: f32,
    /// Sonos do laço até a borda: quantos acordaram depois da borda (atrasados demais) e o pior atraso (µs) em
    /// relação ao combinado (`PREWAKE_US` antes do vblank).
    pub sleeps: u32,
    pub wake_late: u32,
    pub wake_late_max_us: u64,
    /// C22.9: desenhos da interface com o vídeo preso ao vblank (desenho + cópia para a tela, ms): quantos, soma, pior;
    /// e quantos esperaram a volta seguinte por não caberem antes da próxima borda.
    pub ui_draws: u32,
    pub ui_ms: f32,
    pub ui_max_ms: f32,
    pub ui_deferred: u32,
}

impl VStats {
    pub fn add(&mut self, o: &VStats) {
        self.frames += o.frames; self.irregular += o.irregular; self.late_frames += o.late_frames; self.late_edges += o.late_edges;
        self.edges += o.edges; self.spin_us += o.spin_us; self.blit_ms += o.blit_ms; self.blit_max_ms = self.blit_max_ms.max(o.blit_max_ms);
        self.sleeps += o.sleeps; self.wake_late += o.wake_late; self.wake_late_max_us = self.wake_late_max_us.max(o.wake_late_max_us);
        self.ui_draws += o.ui_draws; self.ui_ms += o.ui_ms; self.ui_max_ms = self.ui_max_ms.max(o.ui_max_ms); self.ui_deferred += o.ui_deferred;
    }
    /// Porcentagem de quadros com cadência regular.
    pub fn regular_pct(&self) -> f32 { if self.frames == 0 { 100.0 } else { 100.0 * (self.frames - self.irregular.min(self.frames)) as f32 / self.frames as f32 } }
}

#[derive(Clone, Debug)]
pub struct VPace {
    pub period_us: u64,
    /// O contador de quadros do hardware existe (senão, uma grade de 60 Hz pelo relógio do sistema).
    pub hw: bool,
    /// Preso ao vblank. `false` = modo antigo (escolhe a cada volta, copia na hora), só medido (`video_vsync=0`).
    pub locked: bool,
    anchor_us: u64,
    anchor_count: Option<u32>,
    /// A borda (µs) da última varredura atendida (quadro escolhido/copiado para ela).
    handled_us: u64,
    bias_s: f64,
    margin_ema: Option<f64>,
    last: Option<(f64, u64)>,
    /// Desde a última leitura (`take_window`) e desde o começo do vídeo.
    pub window: VStats,
    pub total: VStats,
    /// C22.9: desenhos adiados seguidos (o teto garante que a interface nunca fica sem desenhar).
    ui_defers: u32,
}

/// C22.9: resposta de [`VPace::ui_gate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiGate {
    /// Desenha agora.
    Draw,
    /// A volta do vblank está a menos de `WINDOW_US`: ela vem primeiro (espera curta, sem dormir).
    AtEdge,
    /// Não cabe antes da próxima borda: desenha logo depois dela.
    Later,
}

/// C22.9: no máximo tantos adiados seguidos (~4 varreduras); o seguinte desenha de qualquer jeito.
pub const MAX_UI_DEFERS: u32 = 4;

impl VPace {
    pub fn new(period_us: u64, hw: bool) -> VPace {
        VPace { period_us: period_us.clamp(4_000, 50_000), hw, locked: true, anchor_us: 0, anchor_count: None, handled_us: 0, bias_s: 0.0, margin_ema: None, last: None, window: VStats::default(), total: VStats::default(), ui_defers: 0 }
    }
    pub fn anchored(&self) -> bool { self.anchor_us != 0 }
    pub fn anchor_count(&self) -> Option<u32> { self.anchor_count }
    /// O próximo vblank estritamente depois de `now` (µs). `None` = ainda sem âncora.
    pub fn next_vblank(&self, now: u64) -> Option<u64> {
        if self.anchor_us == 0 { return None; }
        let p = self.period_us;
        if now < self.anchor_us { return Some(self.anchor_us); }
        Some(self.anchor_us + ((now - self.anchor_us) / p + 1) * p)
    }
    pub fn time_to_next(&self, now: u64) -> Option<u64> { self.next_vblank(now).map(|n| n - now) }
    /// A borda mais recente que ainda não foi atendida e passou há no máximo meia varredura (a volta acordou atrasada).
    pub fn missed_edge(&self, now: u64) -> Option<u64> {
        let next = self.next_vblank(now)?;
        let prev = next.checked_sub(self.period_us)?;
        (prev > self.handled_us && prev <= now && now - prev <= self.period_us / 2).then_some(prev)
    }
    /// Esta volta é a do vblank (dentro da janela antes dele; ou uma borda que acabou de passar sem ser atendida; ou sem
    /// âncora ainda)? Antes só a janela contava: uma volta que acordava 2 ms atrasada perdia a troca daquela varredura e
    /// dormia até a seguinte (no QEMU, com o acordar atrasando vários ms, quase metade dos quadros sumia).
    pub fn due(&self, now: u64) -> bool {
        if !self.anchored() { return true; }
        self.missed_edge(now).is_some() || self.time_to_next(now).is_some_and(|d| d <= WINDOW_US)
    }
    /// Quanto dormir (µs) para acordar `PREWAKE_US` antes do próximo vblank (0 = não dorme; no máximo 20 ms).
    pub fn sleep_us(&self, now: u64) -> u64 {
        self.time_to_next(now).map_or(0, |d| d.saturating_sub(PREWAKE_US)).min(20_000)
    }
    /// Uma borda vista girando, no instante `at` (µs), com o contador valendo `count` (hardware).
    pub fn on_edge(&mut self, at: u64, count: Option<u32>, spun_us: u64) {
        self.anchor_us = at;
        self.handled_us = at;
        self.anchor_count = count;
        self.window.edges += 1;
        self.window.spin_us += spun_us;
    }
    /// A volta chegou depois da borda: o contador já andou `count - anchor_count` vezes. Reancora pela estimativa (o
    /// instante exato da borda não foi visto) e conta.
    pub fn on_late(&mut self, now: u64, count: Option<u32>) {
        let p = self.period_us;
        match (count, self.anchor_count) {
            (Some(c), Some(a)) => {
                let k = c.wrapping_sub(a) as u64;
                if (1..1000).contains(&k) { self.anchor_us += k * p; } else { self.anchor_us = now; }
                // a estimativa não pode passar do agora
                if self.anchor_us > now { self.anchor_us = now; }
                self.anchor_count = Some(c);
            }
            _ => { if let Some(prev) = self.missed_edge(now) { self.anchor_us = prev; } else if let Some(n) = self.next_vblank(now.saturating_sub(p)) { self.anchor_us = n.min(now); } }
        }
        self.handled_us = self.anchor_us;
        self.window.late_edges += 1;
    }
    /// Deslocamento a somar ao relógio na escolha do quadro (s).
    pub fn bias(&self) -> f64 { self.bias_s }
    /// O quadro `pts` foi escolhido na borda `edge_us` com o relógio `clock` (já com o deslocamento).
    pub fn note_pick(&mut self, pts: f64, clock: f64, edge_us: u64) {
        let p = self.period_us as f64 / 1e6;
        self.window.frames += 1;
        // margem: há quanto tempo (no relógio da escolha) o quadro estava vencido. Dentro de uma varredura = no tempo.
        let m = clock - pts;
        if (0.0..p).contains(&m) {
            let ema = match self.margin_ema { None => m, Some(e) => e + 0.1 * (m - e) };
            self.margin_ema = Some(ema);
            // empurra a margem média para o meio da varredura (devagar)
            self.bias_s = (self.bias_s + 0.08 * (p / 2.0 - ema)).clamp(-0.75 * p, 0.75 * p);
        } else if m >= p {
            self.window.late_frames += 1;
        }
        if let Some((lpts, ledge)) = self.last {
            // varreduras inteiras entre as duas bordas (arredondado; no_std não tem `round`)
            let n = ((edge_us.saturating_sub(ledge) + self.period_us / 2) / self.period_us) as f64;
            let want = (pts - lpts) / p;
            let diff = n - want;
            if want > 0.0 && (diff > 0.6 || diff < -0.6) { self.window.irregular += 1; }
        }
        self.last = Some((pts, edge_us));
    }
    /// O laço dormiu pedindo para acordar em `want` (µs) e acordou em `got`.
    pub fn note_wake(&mut self, want: u64, got: u64) {
        self.window.sleeps += 1;
        let late = got.saturating_sub(want);
        self.window.wake_late_max_us = self.window.wake_late_max_us.max(late);
        if late > PREWAKE_US { self.window.wake_late += 1; }
    }
    /// Instante da borda da varredura atendida por último.
    pub fn edge_us(&self) -> u64 { self.anchor_us }
    /// C22.9: um desenho da interface (desenho + apresentação) durante o vídeo.
    pub fn note_ui(&mut self, ms: f32) { self.window.ui_draws += 1; self.window.ui_ms += ms; self.window.ui_max_ms = self.window.ui_max_ms.max(ms); }
    /// C22.9: um desenho adiado para a volta seguinte (não cabia antes da borda).
    pub fn note_ui_deferred(&mut self) { self.window.ui_deferred += 1; }
    /// C22.9: uma borda foi atendida há menos de meia varredura (o melhor momento para desenhar: é quando sobra mais
    /// tempo até a próxima).
    pub fn just_after_edge(&self, now: u64) -> bool { self.handled_us != 0 && now >= self.handled_us && now - self.handled_us < self.period_us / 2 }
    /// C22.9: o desenho da interface (custo estimado `cost_us`) pode começar agora? Logo depois de uma borda atendida
    /// sempre pode; no meio da varredura, só se couber antes do acordar da próxima; e nunca fica mais de
    /// `MAX_UI_DEFERS` vezes seguidas sem desenhar. (Na C22.9 rodada 3 a regra era "só depois da volta do plano", e
    /// enquanto o plano não existia a interface nunca desenhava: o vídeo não começava.)
    pub fn ui_gate(&mut self, now: u64, cost_us: u64) -> UiGate {
        if self.anchored() && self.due(now) && !self.just_after_edge(now) { return UiGate::AtEdge; }
        if !self.anchored() || self.just_after_edge(now) || !self.ui_would_cross(now, cost_us) || self.ui_defers >= MAX_UI_DEFERS {
            self.ui_defers = 0;
            return UiGate::Draw;
        }
        self.ui_defers += 1;
        self.window.ui_deferred += 1;
        UiGate::Later
    }
    /// C22.9: o desenho de custo `cost_us` começando agora passaria do acordar da próxima borda? (Sem âncora: não.)
    pub fn ui_would_cross(&self, now: u64, cost_us: u64) -> bool { self.time_to_next(now).is_some_and(|t| t < PREWAKE_US + cost_us) }
    pub fn note_blit(&mut self, ms: f32) { self.window.blit_ms += ms; self.window.blit_max_ms = self.window.blit_max_ms.max(ms); }
    /// Pulo, pausa ou troca de vídeo: a cadência recomeça (o deslocamento e a âncora ficam).
    pub fn restart_cadence(&mut self) { self.last = None; }
    /// Lê e zera a janela (somando no total).
    pub fn take_window(&mut self) -> VStats { let w = self.window; self.total.add(&w); self.window = VStats::default(); w }
}

/// C22.9: relógio do vídeo filtrado. Anda pelo tempo do sistema (contínuo, sem degraus) e é puxado devagar para o
/// relógio do áudio: um relógio de áudio que chega aos saltos (DMA que anda em blocos, serviço que publica atrasado)
/// não faz mais o quadro escolhido trocar de varredura. Desvio maior que `RESYNC_S` (pulo, pausa, troca) = ressincroniza.
#[derive(Clone, Copy, Debug, Default)]
pub struct SmoothClock { base: f64, base_us: u64, on: bool,
    /// Ressincronizações (desvio maior que `RESYNC_S`) e o maior desvio corrigido devagar (s), para o diagnóstico.
    pub resyncs: u32, pub worst_err: f64 }
pub const RESYNC_S: f64 = 0.1;
impl SmoothClock {
    /// O relógio do áudio agora é `audio` (s), no instante `now_us`; devolve o relógio filtrado.
    pub fn update(&mut self, audio: f64, now_us: u64) -> f64 {
        if !self.on { self.on = true; self.base = audio; self.base_us = now_us; return audio; }
        let pred = self.base + now_us.saturating_sub(self.base_us) as f64 / 1e6;
        let err = audio - pred;
        if !(-RESYNC_S..=RESYNC_S).contains(&err) { self.resyncs += 1; self.base = audio; self.base_us = now_us; return audio; }
        let a = if err < 0.0 { -err } else { err };
        if a > self.worst_err { self.worst_err = a; }
        // puxa 5% do erro por leitura (~60 por segundo): o ruído cai ~20x, um desvio constante some em ~1 s
        self.base = pred + 0.05 * err;
        self.base_us = now_us;
        self.base
    }
    pub fn reset(&mut self) { *self = SmoothClock::default(); }
}

/// Linha do Monitor sobre o vídeo (vazia sem quadros na janela).
pub fn monitor_line(w: &VStats, secs: f32, pace: Option<&VPace>) -> alloc::string::String {
    if w.frames == 0 { return alloc::string::String::new(); }
    let mode = match pace { Some(p) if !p.locked => "solto (video_vsync=0)", Some(p) if p.hw => "preso ao vblank (contador do painel)", Some(_) => "grade de 60 Hz (sem contador do painel)", None => "solto (sem vblank)" };
    alloc::format!("Vídeo: {:.1} q/s na tela · cadência regular {:.1}% · atrasados {} · cópia {:.1} ms (pior {:.1}) · {}{}",
        w.frames as f32 / secs.max(0.1), w.regular_pct(), w.late_frames, w.blit_ms / w.frames.max(1) as f32, w.blit_max_ms, mode,
        if w.late_edges > 0 { alloc::format!(" · {} borda(s) perdida(s)", w.late_edges) } else { alloc::string::String::new() })
        + &if w.ui_draws > 0 { alloc::format!(" · interface {} desenho(s), pior {:.1} ms", w.ui_draws, w.ui_max_ms) } else { alloc::string::String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u64 = 16_667;

    /// C22.9 (rodada 4): no aparelho, "quadros na tela: 0" e 1548 desenhos adiados: a interface só podia desenhar depois
    /// da volta do plano, e o plano só nasce de um desenho. Agora: logo depois de qualquer borda atendida desenha, e
    /// nunca mais de `MAX_UI_DEFERS` adiados seguidos.
    #[test]
    fn a_interface_nunca_fica_sem_desenhar() {
        let mut v = VPace::new(P, true);
        assert_eq!(v.ui_gate(1_000_000, 8_000), UiGate::Draw, "sem âncora desenha");
        v.on_edge(1_000_000, Some(1), 0);
        assert_eq!(v.ui_gate(1_000_500, 14_000), UiGate::Draw, "logo depois da borda atendida, mesmo caro");
        // laço que acorda sempre no meio da varredura com um desenho caro: adia no máximo MAX_UI_DEFERS vezes
        let mut drew = 0;
        let mut t = 1_000_000;
        for k in 0..40u64 {
            t = 1_000_000 + k * P + 10_000;
            if v.ui_gate(t, 14_000) == UiGate::Draw { drew += 1; }
        }
        assert!(drew >= 40 / (MAX_UI_DEFERS as usize + 1), "desenhou {drew} vezes");
        // perto da borda: a volta do vblank vem primeiro
        let edge = v.next_vblank(t).unwrap();
        assert_eq!(v.ui_gate(edge - 1_000, 1_000), UiGate::AtEdge);
    }

    #[test]
    fn desenho_que_nao_cabe_antes_da_borda_espera() {
        let mut v = VPace::new(P, true);
        assert!(!v.ui_would_cross(1_000_000, 8_000), "sem âncora não adia");
        v.on_edge(1_000_000, Some(1), 0);
        // logo depois da borda: 8 ms cabem (sobram ~15 ms)
        assert!(!v.ui_would_cross(1_002_000, 8_000));
        // no meio da varredura: 8 ms passariam do acordar da próxima borda
        assert!(v.ui_would_cross(1_009_000, 8_000));
        v.note_ui(3.0); v.note_ui(9.0); v.note_ui_deferred();
        let w = v.take_window();
        assert_eq!((w.ui_draws, w.ui_deferred), (2, 1));
        assert!((w.ui_ms - 12.0).abs() < 1e-3 && (w.ui_max_ms - 9.0).abs() < 1e-3);
    }

    #[test]
    fn preve_o_proximo_vblank_e_a_janela() {
        let mut v = VPace::new(P, true);
        assert!(v.due(1_000_000), "sem âncora: espera a borda já");
        v.on_edge(1_000_000, Some(10), 300);
        assert_eq!(v.next_vblank(1_000_001), Some(1_000_000 + P));
        assert_eq!(v.next_vblank(1_000_000 + P), Some(1_000_000 + 2 * P), "estritamente depois");
        assert!(!v.due(1_000_000 + 5_000));
        assert!(v.due(1_000_000 + P - 1_500));
        assert_eq!(v.sleep_us(1_000_000 + 5_000), P - 5_000 - PREWAKE_US);
        assert_eq!(v.sleep_us(1_000_000 + P - 1_000), 0);
    }

    #[test]
    fn volta_atrasada_ainda_atende_a_borda_que_acabou_de_passar() {
        let mut v = VPace::new(P, false);
        v.on_edge(1_000_000, None, 0);
        // acordou 3 ms DEPOIS da borda seguinte: ainda é a volta dela (antes: dormia até a outra e o quadro sumia)
        let now = 1_000_000 + P + 3_000;
        assert!(v.due(now));
        assert_eq!(v.missed_edge(now), Some(1_000_000 + P));
        v.on_late(now, None);
        assert!(!v.due(now + 100), "atendida: a próxima é só daqui a ~13 ms");
        // 10 ms depois da borda (mais que meia varredura): não atende a velha, espera a próxima
        let mut w = VPace::new(P, false);
        w.on_edge(1_000_000, None, 0);
        assert!(!w.due(1_000_000 + P + 10_000));
    }

    #[test]
    fn reancora_pelo_contador_quando_chega_tarde() {
        let mut v = VPace::new(P, true);
        v.on_edge(1_000_000, Some(100), 0);
        // chegou 3 ms depois da 2a borda seguinte
        let now = 1_000_000 + 2 * P + 3_000;
        v.on_late(now, Some(102));
        assert_eq!(v.anchor_count(), Some(102));
        assert_eq!(v.next_vblank(now), Some(1_000_000 + 3 * P));
        assert_eq!(v.take_window().late_edges, 1);
    }

    /// 30 q/s num painel de 60 Hz, com o relógio do áudio defasado de modo que a borda dos quadros caia a 0,3 ms de um
    /// vblank e com ±1 ms de ruído: sem o centro da fase, a cadência quebra o tempo todo; com ele, fica 2:2:2.
    #[test]
    fn centra_a_fase_e_a_cadencia_fica_regular_com_relogio_ruidoso() {
        fn run(center: bool) -> (VStats, f64) {
            let mut v = VPace::new(P, true);
            let fps = 30.0;
            let mut ready: alloc::collections::VecDeque<f64> = (0..2000).map(|k| k as f64 / fps).collect();
            let mut seed = 12345u32;
            let mut rnd = move || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; (seed as f64 / u32::MAX as f64) * 2.0 - 1.0 };
            let offset = 0.0003; // a borda dos quadros a 0,3 ms do vblank
            let mut stats = VStats::default();
            for e in 0..1200u64 {
                let edge_us = 1_000_000 + e * P;
                v.on_edge(edge_us, Some(e as u32), 0);
                let clock_real = (e * P) as f64 / 1e6 + offset + rnd() * 0.001;
                let t = clock_real + if center { v.bias() } else { 0.0 };
                // take_due: o mais novo com pts <= t
                let mut pick = None;
                while ready.front().is_some_and(|&p| p <= t) { pick = ready.pop_front(); }
                if let Some(pts) = pick { v.note_pick(pts, t, edge_us); }
                if e == 600 { v.take_window(); }
            }
            stats.add(&v.take_window());
            (stats, v.bias())
        }
        let (bad, _) = run(false);
        let (good, bias) = run(true);
        assert!(bad.irregular > 20, "sem centrar, a cadência quebra: {bad:?}");
        assert!(good.irregular <= 1, "centrado, 2:2:2: {good:?} (deslocamento {:.1} ms)", bias * 1e3);
        assert!(bias.abs() <= 0.75 * P as f64 / 1e6);
    }

    /// Relógio do áudio aos saltos (extrapolado, mas cada atualização de 20 ms chega com ±15 ms de erro): o filtrado anda liso (variação entre
    /// leituras de 16,7 ms perto de 16,7 ms) e acompanha o áudio; um pulo de 2 s ressincroniza na hora.
    #[test]
    fn relogio_filtrado_alisa_o_audio_aos_saltos_e_acompanha_pulos() {
        let mut c = SmoothClock::default();
        let mut seed = 777u32;
        let mut rnd = move || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; (seed as f64 / u32::MAX as f64) * 2.0 - 1.0 };
        let (mut last_audio, mut last_upd) = (0.0f64, 0u64);
        let mut prev: Option<f64> = None;
        let mut worst_step: f64 = 0.0;
        let mut worst_err: f64 = 0.0;
        for e in 0..600u64 {
            let now = e * P;
            // como o `audio_clock_now`: extrapola entre as atualizações, e cada atualização chega com erro de ±15 ms
            if now >= last_upd + 20_000 { last_upd = now; last_audio = now as f64 / 1e6 + rnd() * 0.015; }
            let f = c.update(last_audio + (now - last_upd) as f64 / 1e6, now);
            if e > 120 {
                if let Some(p) = prev { let d = (f - p) - P as f64 / 1e6; worst_step = worst_step.max(if d < 0.0 { -d } else { d }); }
                let err = f - now as f64 / 1e6; worst_err = worst_err.max(if err < 0.0 { -err } else { err });
            }
            prev = Some(f);
        }
        assert!(worst_step < 0.0015, "passo entre leituras varia no máximo 1,5 ms: {:.2} ms", worst_step * 1e3);
        assert!(worst_err < 0.006, "acompanha o áudio: erro {:.1} ms", worst_err * 1e3);
        let now = 600 * P;
        assert!((c.update(12.0, now) - 12.0).abs() < 1e-9, "pulo: ressincroniza");
    }

    #[test]
    fn conta_quadros_atrasados_e_pulados() {
        let mut v = VPace::new(P, true);
        v.on_edge(1_000_000, Some(0), 0);
        v.note_pick(0.0, 0.004, 1_000_000);
        // o seguinte (pts 0,0333) só veio 3 varreduras depois e já com 2 varreduras de atraso: irregular e atrasado
        v.note_pick(1.0 / 30.0, 1.0 / 30.0 + 0.040, 1_000_000 + 5 * P);
        let w = v.take_window();
        assert_eq!(w.irregular, 1);
        assert_eq!(w.late_frames, 1);
        let line = monitor_line(&w, 1.0, Some(&v));
        assert!(line.contains("q/s na tela") && line.contains("preso ao vblank"), "{line}");
    }
}
