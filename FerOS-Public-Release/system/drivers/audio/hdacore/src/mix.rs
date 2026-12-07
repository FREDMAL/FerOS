//! Mixer do sistema (porte do `Mixer` do shell original): a música e até 8 sons de interface tocando juntos, um volume só
//! (curva potência 1,6 × 2,0, com limitador suave nos picos) e suavização do ganho para o volume não estalar.
use crate::player::{Player, SharedRing, OUT_RATE};
use crate::wav::Wav;
use alloc::vec::Vec;

/// Ganho máximo da barra de volume (igual ao do shell original): alto-falantes de tablet são fracos.
pub const VOLUME_BOOST: f32 = 2.0;
pub const MAX_VOICES: usize = 8;

/// Barra de volume (0..1) → multiplicador de amplitude (curva perceptual: potência 1,6).
pub fn volume_gain(bar: f32) -> f32 { libm::powf(bar.clamp(0.0, 1.0), 1.6) * VOLUME_BOOST }

/// Limitador suave: até 0,8 passa intacto; acima comprime até ±1 (nada de distorção dura ao somar música e efeitos).
pub fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.8 { x } else { (if x < 0.0 { -1.0 } else { 1.0 }) * (0.8 + 0.2 * libm::tanhf((a - 0.8) / 0.2)) }
}

#[derive(Clone)]
pub struct Voice {
    wav: Wav<'static>,
    pos: u64,
}

impl Voice {
    fn next(&mut self) -> Option<f32> {
        let i = (self.pos >> 16) as usize;
        if i >= self.wav.frames() { return None; }
        let f = (self.pos & 0xFFFF) as i64;
        let (a, b) = (self.wav.frame(i).0 as i64, self.wav.frame(i + 1).0 as i64);
        self.pos += ((self.wav.rate as u64) << 16) / OUT_RATE as u64;
        Some(((a * 65536 + (b - a) * f) as f32) / (65536.0 * 32768.0))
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
}

impl Mix {
    pub fn new() -> Mix { Mix { music: Player::new(), voices: Vec::new(), pending: Vec::new(), master: 0.0, master_init: false, music_epoch: 0 } }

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
    pub fn play(&mut self, wav: Wav<'static>) {
        if self.pending.len() + self.voices.len() >= MAX_VOICES {
            if !self.voices.is_empty() { self.voices.remove(0); } else { self.pending.remove(0); }
        }
        self.pending.push(Voice { wav, pos: 0 });
    }
    pub fn rewind_pending(&self) -> bool { !self.pending.is_empty() }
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
            let mut s = 0.0;
            for v in self.voices.iter_mut() { if let Some(x) = v.next() { s += x; } }
            l += s;
            r += s;
            self.master += (target - self.master) * 0.002;
            let (l, r) = (soft_clip(l * self.master), soft_clip(r * self.master));
            fr[0..2].copy_from_slice(&((l * 32767.0) as i16).to_le_bytes());
            fr[2..4].copy_from_slice(&((r * 32767.0) as i16).to_le_bytes());
        }
        self.voices.retain(|v| ((v.pos >> 16) as usize) < v.wav.frames());
    }
}
