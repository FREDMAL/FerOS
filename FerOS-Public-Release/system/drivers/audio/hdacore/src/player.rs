//! Fonte de música: lê um WAV **ou um fluxo de PCM** (MP3 decodificado aos poucos), converte para 48 kHz estéreo (interpolação linear)
//! quadro a quadro, com rampa de entrada (5 ms) ao começar/retomar para não estalar. O volume NÃO é daqui: quem aplica é o `Mix`
//! (um só controle para música e sons).
//!
//! **Fluxo:** os quadros decodificados ficam num [`Ring`] compartilhado (`Rc<RefCell>`). O driver guarda cópias do `Mix` para "voltar atrás" e
//! encaixar um som de interface; como a cópia só leva a POSIÇÃO (não os dados), o `Ring` guarda também um pouco do passado.
use crate::wav::Wav;
use alloc::{rc::Rc, vec::Vec};
use core::cell::RefCell;

pub const OUT_RATE: u32 = 48_000;
/// Passado mantido no anel para o driver poder voltar atrás (0,6 s).
pub const HISTORY_SECS: f32 = 0.6;

/// Quadros estéreo (L,R intercalados em i16) a partir do quadro absoluto `base`.
pub struct Ring {
    pub rate: u32,
    base: u64,
    data: Vec<i16>,
    /// nao vem mais nada (fim do arquivo)
    pub eof: bool,
    /// quantas vezes o player precisou de um quadro que ainda nao tinha chegado
    pub underruns: u32,
}
impl Ring {
    pub fn new(rate: u32, start_secs: f32) -> Ring { Ring { rate, base: (start_secs.max(0.0) as f64 * rate as f64) as u64, data: Vec::new(), eof: false, underruns: 0 } }
    pub fn push(&mut self, pcm: &[i16]) { self.data.extend_from_slice(&pcm[..pcm.len() & !1]); }
    pub fn end(&self) -> u64 { self.base + (self.data.len() / 2) as u64 }
    pub fn base(&self) -> u64 { self.base }
    fn get(&self, abs: u64) -> Option<(i32, i32)> {
        let i = abs.checked_sub(self.base)? as usize;
        let l = *self.data.get(i * 2)?;
        Some((l as i32, self.data[i * 2 + 1] as i32))
    }
    /// C22: copia quadros a partir de `abs` (estéreo intercalado) para `out`; devolve quantos quadros copiou (o som
    /// em processo próprio recebe o fluxo por uma área compartilhada).
    pub fn copy_frames(&self, abs: u64, out: &mut [i16]) -> usize {
        let Some(i) = abs.checked_sub(self.base) else { return 0 };
        let i = i as usize * 2;
        if i >= self.data.len() { return 0; }
        let n = (self.data.len() - i).min(out.len() & !1);
        out[..n].copy_from_slice(&self.data[i..i + n]);
        n / 2
    }
    /// Joga fora o que vem antes de `abs_frame`.
    pub fn trim_before(&mut self, abs_frame: u64) {
        if abs_frame > self.base {
            let n = ((abs_frame - self.base) as usize).min(self.data.len() / 2);
            self.data.drain(..n * 2);
            self.base += n as u64;
        }
    }
}
pub type SharedRing = Rc<RefCell<Ring>>;

#[derive(Clone)]
enum Src {
    None,
    Wav(Wav<'static>),
    Stream(SharedRing),
}

#[derive(Clone)]
pub struct Player {
    src: Src,
    /// Posição na fonte em quadros × 65536.
    pos: u64,
    fade: f32,
}

impl Player {
    pub fn new() -> Player { Player { src: Src::None, pos: 0, fade: 0.0 } }

    pub fn set_source(&mut self, wav: Option<Wav<'static>>, start_secs: f32) {
        self.pos = match &wav { Some(w) => ((start_secs.max(0.0) as f64) * w.rate as f64 * 65536.0) as u64, None => 0 };
        self.src = match wav { Some(w) => Src::Wav(w), None => Src::None };
        self.fade = 0.0;
    }
    /// Toca de um anel (PCM decodificado aos poucos). O anel já deve ter sido criado com o mesmo `start_secs`.
    pub fn set_stream(&mut self, ring: SharedRing, start_secs: f32) {
        let rate = ring.borrow().rate;
        self.pos = ((start_secs.max(0.0) as f64) * rate as f64 * 65536.0) as u64;
        self.src = Src::Stream(ring);
        self.fade = 0.0;
    }
    pub fn has_source(&self) -> bool { !matches!(self.src, Src::None) }
    pub fn is_stream(&self) -> bool { matches!(self.src, Src::Stream(_)) }
    pub fn position_secs(&self) -> f32 {
        match &self.src {
            Src::None => 0.0,
            Src::Wav(w) => (self.pos >> 16) as f32 / w.rate as f32,
            Src::Stream(r) => (self.pos >> 16) as f32 / r.borrow().rate as f32,
        }
    }
    pub fn finished(&self) -> bool {
        match &self.src {
            Src::None => true,
            Src::Wav(w) => (self.pos >> 16) as usize >= w.frames(),
            Src::Stream(r) => { let r = r.borrow(); r.eof && (self.pos >> 16) >= r.end() }
        }
    }
    /// Quantos segundos de áudio já decodificado ainda faltam tocar (fluxo); 0 se não for fluxo.
    pub fn buffered_secs(&self) -> f32 {
        match &self.src { Src::Stream(r) => { let r = r.borrow(); r.end().saturating_sub(self.pos >> 16) as f32 / r.rate as f32 } _ => 0.0 }
    }
    /// Descarta do anel o que ficou para trás além do histórico necessário para o driver voltar atrás.
    pub fn trim_history(&self) {
        if let Src::Stream(r) = &self.src {
            let mut r = r.borrow_mut();
            let keep = (self.pos >> 16).saturating_sub((HISTORY_SECS * r.rate as f32) as u64);
            r.trim_before(keep);
        }
    }

    /// Próximo quadro (esquerda, direita) em -1..1. Sem tocar (pausa, fim, sem fonte) devolve silêncio e não anda.
    pub fn next(&mut self, playing: bool) -> (f32, f32) {
        if !playing { self.fade = 0.0; return (0.0, 0.0); }
        let (a, b, rate) = match &self.src {
            Src::None => { self.fade = 0.0; return (0.0, 0.0); }
            Src::Wav(w) => {
                let i = (self.pos >> 16) as usize;
                if i >= w.frames() { return (0.0, 0.0); }
                (w.frame(i), w.frame(i + 1), w.rate)
            }
            Src::Stream(r) => {
                let i = self.pos >> 16;
                let mut r = r.borrow_mut();
                let Some(a) = r.get(i) else {
                    if !(r.eof && i >= r.end()) { r.underruns = r.underruns.saturating_add(1); }
                    self.fade = 0.0;
                    return (0.0, 0.0);
                };
                let b = match r.get(i + 1) {
                    Some(b) => b,
                    None if r.eof => (a.0, a.1),
                    None => { r.underruns = r.underruns.saturating_add(1); self.fade = 0.0; return (0.0, 0.0); }
                };
                (a, b, r.rate)
            }
        };
        let f = (self.pos & 0xFFFF) as i64;
        let l = a.0 as i64 * 65536 + (b.0 - a.0) as i64 * f;
        let r = a.1 as i64 * 65536 + (b.1 - a.1) as i64 * f;
        self.fade += (1.0 - self.fade) * 0.004;
        self.pos += ((rate as u64) << 16) / OUT_RATE as u64;
        let k = self.fade / (65536.0 * 32768.0);
        (l as f32 * k, r as f32 * k)
    }
}
