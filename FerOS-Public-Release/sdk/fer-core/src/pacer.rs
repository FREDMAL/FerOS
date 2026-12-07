//! **Ritmo do laço da GUI** (C3.123): a interface tem prioridade sobre o trabalho de fundo.
//!
//! O laço da GUI roda tudo numa linha só (toque, decodificar vídeo, layout, desenhar). A preempção do kernel reparte a
//! CPU entre PROCESSOS, mas dentro deste processo um passo longo (um quadro AV1 de 60 ms, por exemplo) atrasa a
//! próxima leitura do toque pelo mesmo tanto. Este módulo decide, a cada volta, se uma tarefa de fundo pode rodar:
//!
//! - **Fora de interação**, tudo roda como antes.
//! - **Em interação** (dedo na tela, ou alguma entrada nos últimos `INTERACTIVE_MS`): uma tarefa cujo custo típico
//!   (média móvel do que ela levou) passa de `SLICE_MS` espera, para o toque e o desenho virem antes.
//! - **Sem fome**: nenhuma tarefa espera mais que `MAX_DEFER_MS` seguidos; aí ela roda mesmo durante a interação.
//!
//! E mede o que interessa ao usuário: a **latência entrada → tela** (do primeiro evento ainda não mostrado até o próximo
//! quadro apresentado), para testar a responsividade real sob carga no aparelho.

/// Entrada recente: até quanto tempo depois do último evento a GUI continua "em interação".
pub const INTERACTIVE_MS: u64 = 250;
/// Fatia que uma tarefa de fundo pode usar seguida durante a interação (≈ meio quadro de 60 Hz).
pub const SLICE_MS: u32 = 8;
/// Teto de espera de uma tarefa adiada (o vídeo cai para ~10 quadros/s enquanto o dedo arrasta, mas não para).
pub const MAX_DEFER_MS: u64 = 100;

/// Tarefas de fundo que o laço consulta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task { VideoDecode = 0, Library = 1, FsWork = 2 }
const NTASK: usize = 3;

#[derive(Clone, Copy, Default)]
struct Cost { ema_ms: f32, seen: bool, last_run: u64, deferred: u32 }

#[derive(Default)]
pub struct Pacer {
    last_input: Option<u64>,
    cost: [Cost; NTASK],
    /// Primeiro evento de entrada ainda não refletido num quadro apresentado.
    pending_input: Option<u64>,
    lat_n: u32,
    lat_sum: u64,
    lat_max: u64,
    over_50: u32,
}

/// Resumo da janela de medição (zerada a cada `take_report`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report { pub samples: u32, pub avg_ms: f32, pub max_ms: u64, pub over_50ms: u32, pub deferred: [u32; NTASK] }

impl Pacer {
    pub fn new() -> Pacer { Pacer::default() }

    /// Chegou entrada (toque, mouse, tecla) agora.
    pub fn note_input(&mut self, now: u64) {
        self.last_input = Some(now);
        if self.pending_input.is_none() { self.pending_input = Some(now); }
    }
    /// A GUI está em interação: dedo na tela ou entrada há menos de `INTERACTIVE_MS`.
    pub fn interactive(&self, now: u64, finger_down: bool) -> bool {
        finger_down || self.last_input.is_some_and(|t| now.saturating_sub(t) < INTERACTIVE_MS)
    }
    /// A tarefa pode rodar nesta volta? (Se não, conta como adiada.)
    pub fn may_run(&mut self, task: Task, now: u64, finger_down: bool) -> bool {
        let c = &mut self.cost[task as usize];
        let ok = !(finger_down || self.last_input.is_some_and(|t| now.saturating_sub(t) < INTERACTIVE_MS))
            || !c.seen
            || c.ema_ms <= SLICE_MS as f32
            || now.saturating_sub(c.last_run) >= MAX_DEFER_MS;
        if !ok { c.deferred += 1; }
        ok
    }
    /// A tarefa rodou e levou `took_ms` (atualiza o custo típico: média móvel, 1/4 do novo).
    pub fn ran(&mut self, task: Task, now: u64, took_ms: u64) {
        let c = &mut self.cost[task as usize];
        let t = took_ms as f32;
        c.ema_ms = if c.seen { c.ema_ms * 0.75 + t * 0.25 } else { t };
        c.seen = true;
        c.last_run = now;
    }
    /// Custo típico atual da tarefa (ms).
    pub fn cost_ms(&self, task: Task) -> f32 { self.cost[task as usize].ema_ms }
    /// Um quadro foi apresentado agora: fecha a medição da entrada pendente.
    pub fn presented(&mut self, now: u64) {
        if let Some(t) = self.pending_input.take() {
            let d = now.saturating_sub(t);
            self.lat_n += 1;
            self.lat_sum += d;
            self.lat_max = self.lat_max.max(d);
            if d > 50 { self.over_50 += 1; }
        }
    }
    /// Resumo desde o último pedido (None se não houve entrada medida).
    pub fn take_report(&mut self) -> Option<Report> {
        let deferred = [self.cost[0].deferred, self.cost[1].deferred, self.cost[2].deferred];
        for c in &mut self.cost { c.deferred = 0; }
        if self.lat_n == 0 && deferred.iter().all(|&d| d == 0) { return None; }
        let r = Report { samples: self.lat_n, avg_ms: if self.lat_n > 0 { self.lat_sum as f32 / self.lat_n as f32 } else { 0.0 }, max_ms: self.lat_max, over_50ms: self.over_50, deferred };
        self.lat_n = 0; self.lat_sum = 0; self.lat_max = 0; self.over_50 = 0;
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_runs_everything_and_learns_the_cost() {
        let mut p = Pacer::new();
        assert!(p.may_run(Task::VideoDecode, 0, false));
        p.ran(Task::VideoDecode, 0, 60);
        assert!(p.may_run(Task::VideoDecode, 10, false), "sem interação, nada espera");
        assert_eq!(p.cost_ms(Task::VideoDecode), 60.0);
        p.ran(Task::VideoDecode, 20, 20);
        assert_eq!(p.cost_ms(Task::VideoDecode), 50.0, "média móvel");
    }

    #[test]
    fn heavy_background_work_waits_while_the_finger_is_down_but_never_starves() {
        let mut p = Pacer::new();
        p.ran(Task::VideoDecode, 0, 60); // quadro pesado
        p.ran(Task::FsWork, 0, 3);       // tarefa leve
        let mut runs = alloc::vec::Vec::new();
        // dedo arrastando por 500 ms, laço a cada 8 ms
        for t in (8..=500).step_by(8) {
            if p.may_run(Task::VideoDecode, t, true) { runs.push(t); p.ran(Task::VideoDecode, t, 60); }
            assert!(p.may_run(Task::FsWork, t, true), "tarefa leve nunca espera");
        }
        assert!(runs.len() >= 4 && runs.len() <= 6, "vídeo roda ~a cada 100 ms durante o arraste: {runs:?}");
        assert!(runs.windows(2).all(|w| w[1] - w[0] >= MAX_DEFER_MS && w[1] - w[0] < MAX_DEFER_MS + 8), "{runs:?}");
        // soltou o dedo: 250 ms depois do último evento volta a rodar sempre
        p.ran(Task::VideoDecode, 500, 60);
        p.note_input(500);
        assert!(!p.may_run(Task::VideoDecode, 520, false), "entrada recente ainda conta como interação");
        assert!(p.may_run(Task::VideoDecode, 500 + INTERACTIVE_MS, false));
        let r = p.take_report().unwrap();
        assert!(r.deferred[Task::VideoDecode as usize] > 40);
        assert_eq!(r.deferred[Task::FsWork as usize], 0);
    }

    #[test]
    fn input_to_screen_latency_is_measured_from_the_first_pending_event() {
        let mut p = Pacer::new();
        p.note_input(100);
        p.note_input(104); // o mesmo quadro ainda não saiu: conta do primeiro
        p.presented(120);
        p.note_input(200);
        p.presented(290); // um passo pesado atrasou a tela
        p.presented(300); // quadro sem entrada nova: nada a medir
        let r = p.take_report().unwrap();
        assert_eq!((r.samples, r.max_ms, r.over_50ms), (2, 90, 1));
        assert!((r.avg_ms - 55.0).abs() < 0.01);
        assert!(p.take_report().is_none(), "janela zerada");
    }
}
