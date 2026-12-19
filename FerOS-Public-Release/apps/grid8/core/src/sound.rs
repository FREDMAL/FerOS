//! Todos os sons do GRID8 são sintetizados em código (porte do `sfx.gd`): tacada, bolas, tabela, caçapa, catraca,
//! sons de menu e a trilha chiptune em loop. Aqui viram arquivos WAV de 16 bits num "banco" que o app entrega ao
//! sistema uma vez; depois cada som é só um pedido (número + volume), tocado pelo mixer do FerOS sem atraso.
use crate::math::*;
use alloc::vec::Vec;

pub const RATE: u32 = 22050;
pub const MUSIC_RATE: u32 = 16000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Sfx { Ball, Rail, Pocket, Cue, UiMove, UiSelect, UiBack, Foul, Win, Lose, Turn, Burst, Sparkle, Roll, Ratchet, Music }

pub const COUNT: usize = 16;
pub const NAMES: [&str; COUNT] = ["ball", "rail", "pocket", "cue", "ui_move", "ui_select", "ui_back", "foul", "win", "lose", "turn", "burst", "sparkle", "roll", "ratchet", "music"];

fn buf(secs: f32, rate: u32) -> Vec<f32> { alloc::vec![0.0; (secs * rate as f32) as usize] }

struct Noise(Rng);
impl Noise { fn n(&mut self) -> f32 { self.0.randf() * 2.0 - 1.0 } }

fn ball(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(0.07, RATE);
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        *s = sin(TAU * 3300.0 * t) * exp(-t / 0.007) * 0.55 + sin(TAU * 5200.0 * t) * exp(-t / 0.004) * 0.3 + r.n() * exp(-t / 0.002) * 0.4;
    }
    b
}
fn rail(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(0.12, RATE);
    let mut lp = 0.0;
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        lp = lp * 0.85 + r.n() * 0.15;
        *s = sin(TAU * 150.0 * t) * exp(-t / 0.035) * 0.7 + lp * exp(-t / 0.015) * 1.2;
    }
    b
}
fn pocket(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(0.32, RATE);
    let mut lp = 0.0;
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        lp = lp * 0.9 + r.n() * 0.1;
        let mut v = sin(TAU * (95.0 - t * 60.0) * t) * exp(-t / 0.08) * 0.8 + lp * exp(-t / 0.05) * 1.5;
        for k in [0.04f32, 0.09, 0.15, 0.21] { let tk = t - k; if tk > 0.0 { v += sin(TAU * 1900.0 * tk) * exp(-tk / 0.006) * 0.22 * exp(-k * 6.0); } }
        *s = v;
    }
    b
}
fn ratchet(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(0.07, RATE);
    let mut lp = 0.0;
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        lp = lp * 0.55 + r.n() * 0.45;
        let mut v = lp * exp(-t / 0.0011) * 1.1 + sin(TAU * 1650.0 * t) * exp(-t / 0.007) * 0.38 + sin(TAU * 2750.0 * t + 0.4) * exp(-t / 0.0035) * 0.16
            + sin(TAU * 480.0 * t) * exp(-t / 0.014) * 0.42 + sin(TAU * 210.0 * t) * exp(-t / 0.018) * 0.22;
        let t2 = t - 0.008;
        if t2 > 0.0 { v += lp * exp(-t2 / 0.0007) * 0.45 + sin(TAU * 1250.0 * t2) * exp(-t2 / 0.004) * 0.16; }
        *s = v * 0.8;
    }
    b
}
fn cue(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(0.08, RATE);
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        *s = sin(TAU * 950.0 * t) * exp(-t / 0.012) * 0.5 + r.n() * exp(-t / 0.004) * 0.6;
    }
    b
}
fn tone(freqs: &[f32], step: f32, vol: f32, square: bool) -> Vec<f32> {
    let mut b = buf(step * freqs.len() as f32 + 0.08, RATE);
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        let k = ((t / step) as usize).min(freqs.len() - 1);
        let lt = t - k as f32 * step;
        let ph = fract(freqs[k] * t);
        let w = if square { if ph < 0.5 { 1.0 } else { -1.0 } } else { sin(TAU * ph) };
        let env = if k == freqs.len() - 1 { exp(-lt / (step * 1.6)) } else { exp(-lt / (step * 0.9)) };
        *s = w * env * vol;
    }
    b
}
fn burst(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(0.5, RATE);
    let mut lp = 0.0;
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        let a = 0.08 + t * 0.6;
        lp = lp * (1.0 - a) + r.n() * a;
        *s = lp * exp(-t / 0.14) * 0.9 + sin(TAU * (70.0 - t * 40.0) * t) * exp(-t / 0.1) * 0.6;
    }
    b
}
fn sparkle() -> Vec<f32> {
    let mut b = buf(0.7, RATE);
    let notes = [1568.0f32, 2093.0, 2637.0, 3136.0];
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        let mut v = 0.0;
        for (k, f) in notes.iter().enumerate() { let tk = t - k as f32 * 0.06; if tk > 0.0 { v += sin(TAU * f * tk) * exp(-tk / 0.18) * 0.16; } }
        *s = v;
    }
    b
}
fn roll(r: &mut Noise) -> Vec<f32> {
    let mut b = buf(1.0, RATE);
    let mut lp = 0.0;
    for (i, s) in b.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        lp = lp * 0.97 + r.n() * 0.03;
        let env = (t / 0.1).min(1.0) * ((1.0 - t) / 0.3).clamp(0.0, 1.0);
        *s = lp * env * 2.5 * (0.7 + 0.3 * sin(TAU * 14.0 * t));
    }
    b
}

fn midi(m: f32) -> f32 { 440.0 * powf(2.0, (m - 69.0) / 12.0) }

fn add_note(b: &mut [f32], start: f32, dur: f32, f: f32, vol: f32, square: bool, decay: f32) {
    let r = MUSIC_RATE as f32;
    let i0 = (start * r) as usize;
    for i in 0..(dur * r) as usize {
        let idx = i0 + i;
        if idx >= b.len() { break; }
        let t = i as f32 / r;
        let ph = fract(f * t);
        let w = if square { if ph < 0.25 { 1.0 } else { -0.33 } } else { 4.0 * (ph - 0.5).abs() - 1.0 };
        let env = exp(-t * decay) * (t * 400.0).min(1.0) * ((dur - t) * 200.0).min(1.0);
        b[idx] += w * env * vol;
    }
}
fn add_kick(b: &mut [f32], start: f32) {
    let r = MUSIC_RATE as f32;
    let i0 = (start * r) as usize;
    let mut ph = 0.0;
    for i in 0..(0.14 * r) as usize {
        let idx = i0 + i;
        if idx >= b.len() { break; }
        let t = i as f32 / r;
        ph += (110.0 * exp(-t * 25.0) + 45.0) / r;
        b[idx] += sin(TAU * ph) * exp(-t * 18.0) * 0.32;
    }
}
fn add_hat(b: &mut [f32], start: f32, n: &mut Noise) {
    let r = MUSIC_RATE as f32;
    let i0 = (start * r) as usize;
    for i in 0..(0.03 * r) as usize {
        let idx = i0 + i;
        if idx >= b.len() { break; }
        let t = i as f32 / r;
        b[idx] += n.n() * exp(-t * 150.0) * 0.05;
    }
}

/// Trilha chiptune em loop (8 compassos: Lá menor – Fá – Dó – Sol), igual à do Godot.
fn music(n: &mut Noise) -> Vec<f32> {
    let beat = 0.6;
    let bar = beat * 4.0;
    let bars = 8;
    let mut b = buf(bar * bars as f32, MUSIC_RATE);
    let chords: [(i32, [i32; 3]); 4] = [(45, [69, 72, 76]), (41, [65, 69, 72]), (48, [67, 72, 76]), (43, [67, 71, 74])];
    let arp_a = [0usize, 1, 2, 1, 0, 1, 2, 1, 0, 1, 2, 1, 0, 2, 1, 2];
    let arp_b = [2usize, 1, 0, 1, 2, 0, 1, 2, 2, 1, 0, 1, 2, 1, 0, 1];
    for bi in 0..bars {
        let (root, tones) = chords[bi % 4];
        let bs = bi as f32 * bar;
        for e in 0..8 { add_note(&mut b, bs + e as f32 * beat * 0.5, beat * 0.48, midi((root + if e % 2 == 1 { 12 } else { 0 }) as f32), 0.2, false, 5.0); }
        let pat = if bi < 4 { &arp_a } else { &arp_b };
        for s in 0..16 {
            let mut m = tones[pat[s]];
            if bi >= 4 && s % 4 == 0 { m += 12; }
            add_note(&mut b, bs + s as f32 * beat * 0.25, beat * 0.24, midi(m as f32), 0.075, true, 14.0);
        }
        for k in 0..4 {
            if k % 2 == 0 { add_kick(&mut b, bs + k as f32 * beat); }
            add_hat(&mut b, bs + k as f32 * beat + beat * 0.5, n);
        }
    }
    let len = b.len();
    for i in 0..200 { let g = i as f32 / 200.0; b[i] *= g; b[len - 1 - i] *= g; }
    for s in b.iter_mut() { *s *= 0.32; }
    b
}

/// WAV mono de 16 bits.
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = samples.len() * 2;
    let mut v = Vec::with_capacity(44 + data);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&((36 + data) as u32).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(data as u32).to_le_bytes());
    for s in samples { v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32000.0) as i16).to_le_bytes()); }
    v
}

/// Os 16 sons, na ordem de [`Sfx`].
pub fn synth_all() -> Vec<(Vec<f32>, u32)> {
    let mut n = Noise(Rng::new(64));
    alloc::vec![
        (ball(&mut n), RATE), (rail(&mut n), RATE), (pocket(&mut n), RATE), (cue(&mut n), RATE),
        (tone(&[880.0], 0.045, 0.35, true), RATE), (tone(&[660.0, 990.0], 0.06, 0.35, true), RATE), (tone(&[990.0, 660.0], 0.06, 0.3, true), RATE),
        (tone(&[196.0, 147.0], 0.12, 0.35, true), RATE), (tone(&[523.25, 659.25, 783.99, 1046.5], 0.11, 0.35, true), RATE),
        (tone(&[392.0, 329.63, 261.63, 196.0], 0.14, 0.35, true), RATE), (tone(&[740.0, 1108.0], 0.05, 0.22, false), RATE),
        (burst(&mut n), RATE), (sparkle(), RATE), (roll(&mut n), RATE), (ratchet(&mut n), RATE), (music(&mut n), MUSIC_RATE),
    ]
}

/// Banco: `G8BK`, número de sons (u32) e, para cada som, deslocamento e tamanho (u32) de um WAV; depois os WAVs.
pub fn bank() -> Vec<u8> {
    let wavs: Vec<Vec<u8>> = synth_all().iter().map(|(s, r)| wav(s, *r)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(b"G8BK");
    out.extend_from_slice(&(wavs.len() as u32).to_le_bytes());
    let mut off = 8 + wavs.len() * 8;
    for w in &wavs { out.extend_from_slice(&(off as u32).to_le_bytes()); out.extend_from_slice(&(w.len() as u32).to_le_bytes()); off += w.len(); }
    for w in &wavs { out.extend_from_slice(w); }
    out
}

/// Lê um banco: os WAVs (fatias do próprio banco).
pub fn parse_bank(b: &[u8]) -> Option<Vec<&[u8]>> {
    if b.len() < 8 || &b[..4] != b"G8BK" { return None; }
    let n = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
    if n > 64 || b.len() < 8 + n * 8 { return None; }
    let mut v = Vec::new();
    for i in 0..n {
        let o = 8 + i * 8;
        let off = u32::from_le_bytes(b[o..o + 4].try_into().ok()?) as usize;
        let len = u32::from_le_bytes(b[o + 4..o + 8].try_into().ok()?) as usize;
        v.push(b.get(off..off.checked_add(len)?)?);
    }
    Some(v)
}

/// Pedido de som feito pelo jogo neste quadro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SoundCmd { Play(Sfx, f32), MusicOn(f32), MusicOff }
