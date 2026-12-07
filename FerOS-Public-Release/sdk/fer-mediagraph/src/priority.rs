//! Prioridades de threads de mídia (`suggest_thread_priority` do BeOS) e uma guarda para threads de tempo real.
//!
//! No escalonador do FerOS (C3.174), prioridades >= 100 têm precedência estrita: uma thread de tempo real que não
//! dorme seguraria um processador inteiro. Por isso [`RtBudget`] limita a fração de CPU que um nó de tempo real usa
//! numa janela; passou do limite, o nó dorme até a próxima janela (e o vídeo descarta quadros em vez de travar o resto).

pub const B_NORMAL_PRIORITY: i32 = 10;
pub const B_DISPLAY_PRIORITY: i32 = 15;
pub const B_URGENT_DISPLAY_PRIORITY: i32 = 20;
pub const B_REAL_TIME_DISPLAY_PRIORITY: i32 = 100;
pub const B_URGENT_PRIORITY: i32 = 110;
pub const B_REAL_TIME_PRIORITY: i32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Saída de áudio (alimenta o hardware): 120.
    AudioPlayback,
    AudioRecording,
    MidiProcessing,
    /// Saída de vídeo (entrega quadros no tempo): 100.
    VideoPlayback,
    VideoRecording,
    /// Decodificação de vídeo (trabalho pesado, limitado pela fila de buffers): 10. C3.176: era 20 e ficava acima da
    /// interface e das faixas do plano de vídeo (10), que são quem põe o quadro na tela; decodificar nunca passa de quem
    /// apresenta.
    VideoDecode,
    /// Decodificação de áudio (leve, mas não pode faltar): 110.
    AudioDecode,
    UserInput,
    StatusRendering,
    Offline,
}

/// Prioridade sugerida para uma thread com esse papel (valores do BeOS para os papéis que ele tinha).
pub const fn suggest_thread_priority(p: Purpose) -> i32 {
    match p {
        Purpose::AudioPlayback => B_REAL_TIME_PRIORITY,
        Purpose::AudioRecording => 115,
        Purpose::MidiProcessing => B_URGENT_PRIORITY,
        Purpose::AudioDecode => B_URGENT_PRIORITY,
        Purpose::VideoPlayback | Purpose::VideoRecording => B_REAL_TIME_DISPLAY_PRIORITY,
        Purpose::UserInput => B_URGENT_DISPLAY_PRIORITY,
        Purpose::VideoDecode => B_NORMAL_PRIORITY,
        Purpose::StatusRendering => B_DISPLAY_PRIORITY,
        Purpose::Offline => 5,
    }
}

/// Orçamento de CPU de uma thread de tempo real: no máximo `max_permille` de cada janela de `window_us`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtBudget { pub window_us: u64, pub max_permille: u64, win_start: u64, busy: u64, pub throttles: u64 }

impl RtBudget {
    pub const fn new(window_us: u64, max_permille: u64) -> RtBudget { RtBudget { window_us, max_permille, win_start: 0, busy: 0, throttles: 0 } }
    /// A thread trabalhou `busy_us` terminando em `now`. Se estourou o orçamento da janela, devolve até quando dormir.
    pub fn note(&mut self, now: u64, busy_us: u64) -> Option<u64> {
        if now >= self.win_start + self.window_us { self.win_start = now; self.busy = 0; }
        self.busy += busy_us;
        if self.busy * 1000 > self.window_us * self.max_permille {
            self.throttles += 1;
            Some(self.win_start + self.window_us)
        } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_120_video_100_and_the_budget_throttles() {
        assert_eq!(suggest_thread_priority(Purpose::AudioPlayback), 120);
        assert_eq!(suggest_thread_priority(Purpose::VideoPlayback), 100);
        assert!(suggest_thread_priority(Purpose::VideoDecode) < 100, "decodificar e pesado: nao e tempo real estrito");
        assert!(suggest_thread_priority(Purpose::VideoDecode) < B_DISPLAY_PRIORITY, "nem passa da interface (15)");
        let mut b = RtBudget::new(100_000, 300);
        assert_eq!(b.note(10_000, 20_000), None);
        assert_eq!(b.note(40_000, 15_000), Some(100_000), "35 % de 100 ms: dorme ate o fim da janela");
        assert_eq!(b.note(100_000, 5_000), None, "janela nova");
        assert_eq!(b.throttles, 1);
    }
}
