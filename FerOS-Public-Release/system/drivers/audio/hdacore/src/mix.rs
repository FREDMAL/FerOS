//! Mixer do sistema (porte do `Mixer` do shell original): a música e até 8 sons de interface tocando juntos, um volume só
//! (curva potência 1,25 × 2,0, com limitador nos picos) e suavização do ganho para o volume não estalar.
use crate::player::{Player, SharedRing, OUT_RATE};
use crate::realce::{Limiter, Realce};
use crate::wav::Wav;
use alloc::vec::Vec;

/// Ganho da barra de volume em 100 % (igual ao do shell original): alto-falantes de tablet são fracos.
pub const VOLUME_BOOST: f32 = 2.0;
/// C27.5: até onde a barra vai quando o usuário libera o reforço (2,0 = 200 %) e quanto ele acrescenta no fim (×2,5 = +8 dB).
pub const BAR_MAX: f32 = 2.0;
pub const REFORCO: f32 = 2.5;
pub const MAX_VOICES: usize = 8;

/// Barra de volume (0..1, ou até [`BAR_MAX`] com o reforço) → multiplicador de amplitude.
/// C27.5: potência 1,25 (era 1,6). A curva antiga guardava quase todo o som para o fim da barra: em 60 % saía 0,88×,
/// agora 1,06×; em 30 %, 0,29× e agora 0,44×. 100 % continua o mesmo.
pub fn volume_gain(bar: f32) -> f32 {
    let bar = if bar.is_finite() { bar.clamp(0.0, BAR_MAX) } else { 0.0 };
    if bar <= 1.0 { libm::powf(bar, 1.25) * VOLUME_BOOST } else { VOLUME_BOOST * libm::powf(REFORCO, bar - 1.0) }
}

/// Limitador suave (o da soma dos sons de interface): até 0,8 passa intacto; acima comprime até ±1 (nada de distorção dura ao somar música e efeitos).
pub fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.8 { x } else { (if x < 0.0 { -1.0 } else { 1.0 }) * (0.8 + 0.2 * libm::tanhf((a - 0.8) / 0.2)) }
}

#[derive(Clone)]
pub struct Voice {
    wav: Wav<'static>,
    pos: u64,
    /// C30: volume próprio (sons de app), em loop (música de jogo) e de quem é (0 = sistema; n = som n-1 do banco).
    gain: f32,
    looping: bool,
    tag: u8,
}

impl Voice {
    fn next(&mut self) -> Option<f32> {
        let mut i = (self.pos >> 16) as usize;
        if i >= self.wav.frames() {
            if !self.looping || self.wav.frames() == 0 { return None; }
            self.pos &= 0xFFFF;
            i = 0;
        }
        let f = (self.pos & 0xFFFF) as i64;
        let (a, b) = (self.wav.frame(i).0 as i64, self.wav.frame(i + 1).0 as i64);
        self.pos += ((self.wav.rate as u64) << 16) / OUT_RATE as u64;
        Some(((a * 65536 + (b - a) * f) as f32) / (65536.0 * 32768.0) * self.gain)
    }
}

#[derive(Clone)]
pub struct Mix {
    pub music: Player,
    voices: Vec<Voice>,
    pending: Vec<Voice>,
    master: f32,
    master_init: bool,
    /// Muda a cada troca de faixa/busca da música: o driver não desfaz isso ao "voltar atrás" para encaixar um som novo.
    pub music_epoch: u32,
    /// C22.9: parar/pausar já: o driver volta ao ponto salvo mais próximo do que está saindo e reescreve dali (sem a
    /// música), em vez de deixar tocar os ~120 ms já escritos no anel do DMA.
    cut: bool,
    /// C27.5: som envolvente ligado, os filtros dele (só da música) e o limitador da saída.
    enhanced: bool,
    realce: Realce,
    limiter: Limiter,
}

impl Default for Mix { fn default() -> Self { Self::new() } }

impl Mix {
    pub fn new() -> Mix { Mix { music: Player::new(), voices: Vec::new(), pending: Vec::new(), master: 0.0, master_init: false, music_epoch: 0, cut: false, enhanced: false, realce: Realce::new(), limiter: Limiter::default() } }

    /// C27.5: liga/desliga o som envolvente. Vale já: o que estava escrito à frente é refeito.
    pub fn set_enhanced(&mut self, on: bool) { if on != self.enhanced { self.enhanced = on; self.realce = Realce::new(); self.cut = true; } }
    pub fn enhanced(&self) -> bool { self.enhanced }

    pub fn set_music(&mut self, wav: Option<Wav<'static>>, start_secs: f32) {
        self.music.set_source(wav, start_secs);
        self.music_epoch = self.music_epoch.wrapping_add(1);
    }

    /// Música em fluxo (MP3/WAV de pendrive decodificado aos poucos).
    pub fn set_music_stream(&mut self, ring: SharedRing, start_secs: f32) {
        self.music.set_stream(ring, start_secs);
        self.music_epoch = self.music_epoch.wrapping_add(1);
    }

    /// Pede um som de interface. Ele entra na próxima janela de áudio (o driver "volta atrás" nos ~80 ms já enfileirados).
    pub fn play(&mut self, wav: Wav<'static>) { self.play_ex(wav, 1.0, false, 0); }
    /// C30: som com volume, em loop ou não, marcado com `tag` (sons de app: para depois pelo número).
    pub fn play_ex(&mut self, wav: Wav<'static>, gain: f32, looping: bool, tag: u8) {
        if self.pending.len() + self.voices.len() >= MAX_VOICES {
            // sai o som curto mais antigo (uma música em loop nunca é cortada para dar lugar a um clique)
            if let Some(i) = self.voices.iter().position(|v| !v.looping) { self.voices.remove(i); }
            else if let Some(i) = self.pending.iter().position(|v| !v.looping) { self.pending.remove(i); }
            else if !self.voices.is_empty() { self.voices.remove(0); } else { self.pending.remove(0); }
        }
        let gain = if gain.is_finite() { gain.clamp(0.0, 2.0) } else { 0.0 };
        self.pending.push(Voice { wav, pos: 0, gain, looping, tag });
    }
    /// C30: para os sons de app marcados com `tag` (0 = todos os de app) e, com `only_loops`, só os em loop.
    pub fn stop_tag(&mut self, tag: u8, only_loops: bool) {
        let hit = |v: &Voice| v.tag != 0 && (tag == 0 || v.tag == tag) && (!only_loops || v.looping);
        let before = self.voices.len() + self.pending.len();
        self.voices.retain(|v| !hit(v));
        self.pending.retain(|v| !hit(v));
        if self.voices.len() + self.pending.len() != before { self.cut = true; }
    }
    pub fn rewind_pending(&self) -> bool { !self.pending.is_empty() || self.cut }
    /// C22.9: a música parou ou pausou: o que já foi escrito para a frente é refeito na próxima volta do driver.
    pub fn cut_now(&mut self) { self.cut = true; }
    pub(crate) fn take_cut(&mut self) -> bool { core::mem::replace(&mut self.cut, false) }
    pub(crate) fn take_pending(&mut self) -> Vec<Voice> { core::mem::take(&mut self.pending) }
    pub(crate) fn set_pending(&mut self, v: Vec<Voice>) { self.pending = v; }
    pub fn activate_pending(&mut self) { let p = core::mem::take(&mut self.pending); self.voices.extend(p); }
    pub fn voices(&self) -> usize { self.voices.len() + self.pending.len() }

    /// Há algo para tocar agora (som de interface ou música rodando)?
    pub fn active(&self, music_playing: bool) -> bool {
        !self.voices.is_empty() || !self.pending.is_empty() || (music_playing && self.music.has_source() && !self.music.finished())
    }

    /// Gera `out.len() / 4` quadros estéreo i16. `bar` = volume do sistema (0..1).
    pub fn render(&mut self, out: &mut [u8], bar: f32, music_playing: bool) {
        let target = volume_gain(bar);
        if !self.master_init { self.master = target; self.master_init = true; }
        for fr in out.chunks_exact_mut(4) {
            let (mut l, mut r) = self.music.next(music_playing);
            if self.enhanced { (l, r) = self.realce.run(l, r); }
            let mut s = 0.0;
            for v in self.voices.iter_mut() { if let Some(x) = v.next() { s += x; } }
            self.master += (target - self.master) * 0.002;
            // C27.5: o reforço acima de 100 % é da música e do filme; um clique da interface nunca passa do volume normal
            let s = if s != 0.0 { soft_clip(s * self.master.min(VOLUME_BOOST)) } else { 0.0 };
            let (l, r) = self.limiter.run(l * self.master + s, r * self.master + s);
            fr[0..2].copy_from_slice(&((l * 32767.0) as i16).to_le_bytes());
            fr[2..4].copy_from_slice(&((r * 32767.0) as i16).to_le_bytes());
        }
        self.voices.retain(|v| v.looping || ((v.pos >> 16) as usize) < v.wav.frames());
    }
}
