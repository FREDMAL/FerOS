use crate::codec::Kind;
use crate::driver::{Driver, AHEAD, REWIND_MARGIN};
use crate::hw::*;
use crate::mix::{volume_gain, soft_clip, Mix, MAX_VOICES};
use crate::sim::Sim;
use crate::wav;
use alloc::{vec, vec::Vec};

fn sine_wav(rate: u32, secs: f32, amp: f32) -> Vec<u8> {
    let n = (rate as f32 * secs) as usize;
    let mut d: Vec<u8> = Vec::new();
    for i in 0..n { let v = (amp * 32767.0 * (2.0 * core::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin()) as i16; d.extend_from_slice(&v.to_le_bytes()); }
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"RIFF"); f.extend_from_slice(&(36 + d.len() as u32).to_le_bytes()); f.extend_from_slice(b"WAVEfmt ");
    f.extend_from_slice(&16u32.to_le_bytes()); f.extend_from_slice(&1u16.to_le_bytes()); f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes()); f.extend_from_slice(&(rate * 2).to_le_bytes()); f.extend_from_slice(&2u16.to_le_bytes()); f.extend_from_slice(&16u16.to_le_bytes());
    f.extend_from_slice(b"data"); f.extend_from_slice(&(d.len() as u32).to_le_bytes()); f.extend_from_slice(&d);
    f
}

fn leak(v: Vec<u8>) -> &'static [u8] { alloc::boxed::Box::leak(v.into_boxed_slice()) }

fn up() -> (Sim, Driver) {
    let mut s = Sim::new();
    let d = match Driver::init(&mut s) { Ok(d) => d, Err(e) => panic!("init falhou: {} {:?}", e.msg, e.log) };
    (s, d)
}

#[test]
fn init_finds_codec_paths_and_programs_the_outputs() {
    let (s, d) = up();
    assert_eq!(d.codec.vendor, 0x10EC_0298);
    let kinds: Vec<_> = d.codec.outputs.iter().map(|o| (o.pin, o.kind, o.dac)).collect();
    assert_eq!(kinds, vec![(5, Kind::Speaker, 2), (6, Kind::Headphone, 3)], "pino sem conexao e pino so de entrada ficam de fora");
    assert_eq!(d.codec.outputs[0].path, vec![(5, 0), (4, 0), (2, 0)]);
    assert_eq!(d.sd, 1, "a saida vem depois de 1 fluxo de entrada");
    // DACs: fluxo 1 canal 0 e formato 48k/16/estereo
    for dac in [2u16, 3] { assert_eq!(s.last_set(dac, 0x706), Some(0x10)); assert_eq!(s.last_set(dac, 2), Some(0x0011)); }
    // pinos: alto-falante OUT, fone OUT+HP, EAPD ligado nos dois
    assert_eq!(s.last_set(5, 0x707), Some(0x40));
    assert_eq!(s.last_set(6, 0x707), Some(0xC0));
    assert_eq!(s.last_set(5, 0x70C), Some(2));
    // amplificadores: DAC e pino desmudados (verbo 3 com bit 7 = 0), ganho 0 dB (0x27)
    let amp = s.sets_of(2, 3);
    assert!(amp.iter().any(|&p| p & 0x8000 != 0 && p & 0x80 == 0 && p & 0x7F == 0x27), "saida do DAC aberta a 0 dB: {:x?}", amp);
    // mixer 4: so a conexao 0 (DAC 2) aberta; a 1 muda
    let mix = s.sets_of(4, 3);
    assert!(mix.iter().any(|&p| p & 0x4000 != 0 && (p >> 8) & 0xF == 0 && p & 0x80 == 0), "{:x?}", mix);
    assert!(mix.iter().any(|&p| p & 0x4000 != 0 && (p >> 8) & 0xF == 1 && p & 0x80 != 0), "{:x?}", mix);
    // pino do fone tem 2 conexoes: seleciona a 0 (DAC 3 direto)
    assert_eq!(s.last_set(6, 0x701), Some(0));
    assert!(d.codec.lines.iter().any(|l| l.contains("alto") || l.contains("Speaker")));
    assert!(!d.running);
}

#[test]
fn headphone_jack_mutes_the_speaker_and_back() {
    let (mut s, mut d) = up();
    assert!(!d.poll_jack(&mut s), "sem mudanca");
    s.hp_plugged = true;
    assert!(d.poll_jack(&mut s));
    assert_eq!(s.last_set(5, 0x707), Some(0), "alto-falante calado com o fone");
    assert_eq!(s.last_set(6, 0x707), Some(0xC0));
    s.hp_plugged = false;
    assert!(d.poll_jack(&mut s));
    assert_eq!(s.last_set(5, 0x707), Some(0x40));
}

fn music_mix(secs: f32, amp: f32) -> Mix {
    let w = leak(sine_wav(16_000, secs, amp));
    let mut m = Mix::new();
    m.set_music(Some(wav::parse(w).unwrap()), 0.0);
    m
}

fn run(s: &mut Sim, d: &mut Driver, m: &mut Mix, bar: f32, playing: bool, now: &mut u64, frames: usize) {
    for _ in 0..frames { s.advance(4800); *now += 25; d.feed(s, m, bar, playing, *now); }
}

fn samples(s: &Sim) -> Vec<i16> { s.played.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() }

#[test]
fn plays_a_wav_through_the_ring_with_the_right_content_and_no_underruns() {
    let (mut s, mut d) = up();
    let mut m = music_mix(2.0, 0.5);
    let mut now = 1000u64;
    d.feed(&mut s, &mut m, 0.5, true, now);
    assert!(d.running && d.starts == 1);
    run(&mut s, &mut d, &mut m, 0.5, true, &mut now, 40);
    assert_eq!(d.underruns, 0);
    assert!(s.played.len() >= 190_000);
    let smp = samples(&s);
    assert!(smp.chunks_exact(2).take(40_000).all(|f| f[0] == f[1]), "estereo: L == R");
    let g = volume_gain(0.5);
    let want = 0.5 * g * 32767.0;
    let peak = smp.iter().skip(2000).take(60_000).map(|&v| (v as i32).abs()).max().unwrap() as f32;
    assert!((want * 0.95..want * 1.05).contains(&peak), "pico {} esperado ~{}", peak, want);
    let left: Vec<i16> = smp.chunks_exact(2).map(|f| f[0]).skip(4800).take(40_000).collect();
    let zc = left.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    assert!((715..750).contains(&zc), "cruzamentos {}", zc);
}

#[test]
fn stops_the_stream_after_silence_and_restarts_on_demand() {
    let (mut s, mut d) = up();
    let mut m = music_mix(0.2, 0.5);
    let mut now = 0u64;
    d.feed(&mut s, &mut m, 0.8, true, now);
    for _ in 0..200 { s.advance(4800); now += 25; d.feed(&mut s, &mut m, 0.8, true, now); if !d.running { break; } }
    assert!(!d.running, "parou depois do fim da faixa + 2 s de silencio");
    assert!(now >= 2000);
    let w = leak(sine_wav(16_000, 0.2, 0.5));
    m.set_music(Some(wav::parse(w).unwrap()), 0.0);
    d.feed(&mut s, &mut m, 0.8, true, now + 100);
    assert!(d.running && d.starts == 2);
}

#[test]
fn pause_goes_silent_within_the_buffered_window() {
    let (mut s, mut d) = up();
    let mut m = music_mix(5.0, 0.5);
    let mut now = 0u64;
    d.feed(&mut s, &mut m, 1.0, true, now);
    run(&mut s, &mut d, &mut m, 1.0, true, &mut now, 20);
    let mark = s.played.len();
    run(&mut s, &mut d, &mut m, 1.0, false, &mut now, 20);
    let tail: Vec<i16> = s.played[mark + AHEAD as usize + 2000..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    assert!(!tail.is_empty() && tail.iter().all(|&v| v == 0), "silencio depois da janela ja escrita");
}

#[test]
fn an_underrun_is_detected_and_recovered() {
    let (mut s, mut d) = up();
    let mut m = music_mix(3.0, 0.5);
    d.feed(&mut s, &mut m, 1.0, true, 0);
    s.advance(AHEAD as usize + 8000); // o hardware passa do que foi escrito
    d.feed(&mut s, &mut m, 1.0, true, 100);
    assert_eq!(d.underruns, 1);
    s.advance(4800);
    d.feed(&mut s, &mut m, 1.0, true, 125);
    assert_eq!(d.underruns, 1, "recuperou");
}

#[test]
fn the_ring_wraps_around_the_128k_buffer_correctly() {
    let (mut s, mut d) = up();
    let mut m = music_mix(6.0, 0.4);
    let mut now = 0u64;
    d.feed(&mut s, &mut m, 0.6, true, now);
    run(&mut s, &mut d, &mut m, 0.6, true, &mut now, 200);
    assert!(s.played.len() > 3 * AUDIO_LEN, "deu varias voltas no buffer");
    assert_eq!(d.underruns, 0);
    let smp = samples(&s);
    let step = 2.0 * core::f32::consts::PI * 440.0 / 48000.0 * 0.4 * volume_gain(0.6) * 32767.0;
    let jump = smp.chunks_exact(2).skip(3000).zip(smp.chunks_exact(2).skip(3001)).map(|(a, b)| (a[0] as i32 - b[0] as i32).abs()).max().unwrap();
    assert!((jump as f32) < step * 1.25, "salto {} (esperado <= {:.0}) indica dado errado na volta do buffer", jump, step);
}

fn click_wav(frames: usize, level: f32) -> &'static [u8] {
    // 48 kHz mono, nivel constante: facil de achar no meio da musica
    let mut d: Vec<u8> = Vec::new();
    for _ in 0..frames { d.extend_from_slice(&((level * 32767.0) as i16).to_le_bytes()); }
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"RIFF"); f.extend_from_slice(&(36 + d.len() as u32).to_le_bytes()); f.extend_from_slice(b"WAVEfmt ");
    f.extend_from_slice(&16u32.to_le_bytes()); f.extend_from_slice(&1u16.to_le_bytes()); f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&48000u32.to_le_bytes()); f.extend_from_slice(&96000u32.to_le_bytes()); f.extend_from_slice(&2u16.to_le_bytes()); f.extend_from_slice(&16u16.to_le_bytes());
    f.extend_from_slice(b"data"); f.extend_from_slice(&(d.len() as u32).to_le_bytes()); f.extend_from_slice(&d);
    leak(f)
}

#[test]
fn a_ui_sound_jumps_the_queue_instead_of_waiting_behind_80ms_of_music() {
    let (mut s, mut d) = up();
    let mut m = music_mix(5.0, 0.1);
    let mut now = 0u64;
    d.feed(&mut s, &mut m, 0.6, true, now);
    run(&mut s, &mut d, &mut m, 0.6, true, &mut now, 10);
    let hw_at_trigger = s.played.len();
    m.play(wav::parse(click_wav(480, 0.6)).unwrap());
    d.feed(&mut s, &mut m, 0.6, true, now); // o laco da GUI chama o driver logo depois do evento
    run(&mut s, &mut d, &mut m, 0.6, true, &mut now, 6);
    let smp = samples(&s);
    let thr = (0.3 * volume_gain(0.6) * 32767.0) as i16; // a musica so chega a 0,1 do fundo de escala
    let first = smp.iter().position(|&v| v > thr).expect("o som tocou");
    let latency_bytes = first * 2 - hw_at_trigger; // indice de amostra i16 -> bytes, menos onde o hardware estava
    assert!(latency_bytes as u64 >= REWIND_MARGIN - 8, "nao pode entrar antes da margem: {}", latency_bytes);
    assert!((latency_bytes as u64) < AHEAD / 2, "latencia {} bytes: tem que ser bem menor que os {} da fila", latency_bytes, AHEAD);
    // dura ~10 ms (480 quadros) e a musica continua depois, sem buraco
    let run_len = smp.chunks_exact(2).skip(first / 2).take_while(|f| f[0] > thr).count();
    assert!((470..=490).contains(&run_len), "duracao {} quadros", run_len);
    let after = &smp[first + 1200..first + 4000];
    assert!(after.iter().any(|&v| v.abs() > 500), "a musica segue tocando depois do som");
    assert_eq!(d.underruns, 0);
}

#[test]
fn ui_sounds_alone_start_the_stream_and_it_stops_after_silence() {
    let (mut s, mut d) = up();
    let mut m = Mix::new();
    let mut now = 0u64;
    d.feed(&mut s, &mut m, 0.6, false, now);
    assert!(!d.running, "sem nada para tocar nao liga");
    m.play(wav::parse(click_wav(2400, 0.3)).unwrap());
    d.feed(&mut s, &mut m, 0.6, false, now);
    assert!(d.running);
    for _ in 0..120 { s.advance(4800); now += 25; d.feed(&mut s, &mut m, 0.6, false, now); if !d.running { break; } }
    assert!(!d.running && now >= 2000 && now < 3500, "parou em {} ms", now);
    let smp = samples(&s);
    assert!(smp.iter().any(|&v| v > 1000), "o som saiu");
}

#[test]
fn a_track_change_is_not_undone_by_a_ui_sound_rewind() {
    let (mut s, mut d) = up();
    let mut m = music_mix(5.0, 0.1);
    let mut now = 0u64;
    d.feed(&mut s, &mut m, 0.6, true, now);
    run(&mut s, &mut d, &mut m, 0.6, true, &mut now, 8);
    // troca de faixa (outra frequencia: 2x mais rapida no tempo = amostras em outro ritmo) e, no mesmo quadro, um som
    let w2 = leak(sine_wav(16_000, 5.0, 0.1));
    m.set_music(Some(wav::parse(w2).unwrap()), 3.0);
    m.play(wav::parse(click_wav(480, 0.6)).unwrap());
    run(&mut s, &mut d, &mut m, 0.6, true, &mut now, 8);
    assert!(m.music.position_secs() > 3.0, "a faixa nova e a posicao 3,0 s valem: {}", m.music.position_secs());
    assert!(m.music.position_secs() < 4.0);
}

#[test]
fn mixer_volume_curve_soft_clip_and_voice_limit() {
    assert_eq!(volume_gain(0.0), 0.0);
    assert!((volume_gain(1.0) - 2.0).abs() < 1e-6);
    assert!((volume_gain(0.6) - 0.6f32.powf(1.25) * 2.0).abs() < 1e-4);
    assert!(volume_gain(0.3) < volume_gain(0.6) && volume_gain(0.6) < volume_gain(0.9));
    // C27.5: o meio da barra ficou mais alto, 100 % continua 2x, e o reforco vai ate 5x (200 %)
    assert!(volume_gain(0.6) > 0.6f32.powf(1.6) * 2.0 * 1.15);
    assert!((volume_gain(2.0) - 5.0).abs() < 1e-3 && volume_gain(9.0) == volume_gain(2.0) && volume_gain(f32::NAN) == 0.0);
    assert!((volume_gain(1.001) - volume_gain(1.0)).abs() < 0.01, "sem degrau ao passar de 100 %");
    assert_eq!(soft_clip(0.5), 0.5);
    assert_eq!(soft_clip(-0.8), -0.8);
    assert!(soft_clip(3.0) <= 1.0 && soft_clip(3.0) > 0.95 && soft_clip(-3.0) >= -1.0 && soft_clip(-3.0) < -0.95);
    assert!(soft_clip(0.9) > 0.8 && soft_clip(0.9) < soft_clip(1.2));
    let mut m = Mix::new();
    let w = wav::parse(click_wav(100, 0.1)).unwrap();
    for _ in 0..20 { m.play(w); }
    assert_eq!(m.voices(), MAX_VOICES, "no maximo 8 sons ao mesmo tempo");
    let mut out = vec![0u8; 400 * 4];
    m.activate_pending();
    m.render(&mut out, 1.0, false);
    assert_eq!(m.voices(), 0, "sons que acabaram saem da lista");
}

#[test]
fn failures_explain_themselves() {
    let mut s = Sim::new(); s.dead = true;
    assert!(Driver::init(&mut s).err().unwrap().msg.contains("ausente"));
    let mut s = Sim::new(); s.codecs = 0;
    let e = Driver::init(&mut s).err().unwrap();
    assert!(e.msg.contains("SST") && e.msg.contains("STATESTS=0"), "{}", e.msg);
    let mut s = Sim::new(); s.codec_mute = true;
    let e = Driver::init(&mut s).err().unwrap();
    assert!(e.msg.contains("nao respondeu"), "{}", e.msg);
    let mut s = Sim::new(); s.set_gcap(0x0101); // sem saidas
    assert!(Driver::init(&mut s).err().unwrap().msg.contains("fluxo de saida"));
}

#[test]
fn dma_above_4g_needs_64_bit_support() {
    let mut s = Sim::new(); s.phys = 0x1_0000_0000;
    assert!(Driver::init(&mut s).is_ok(), "GCAP.64OK = 1");
    let mut s = Sim::new(); s.phys = 0x1_0000_0000; s.set_gcap(0x1100);
    assert!(Driver::init(&mut s).err().unwrap().msg.contains("64 bits"));
    let mut s = Sim::new(); s.phys = 0x0010_0040;
    assert!(Driver::init(&mut s).err().unwrap().msg.contains("alinhada"));
}

#[test]
fn bdl_covers_the_whole_buffer_in_eight_chunks() {
    let (s, _d) = up();
    let mut total = 0;
    for i in 0..BDL_ENTRIES {
        let o = BDL_OFF + i * 16;
        let a = s.dma_rd32(o) as u64;
        assert_eq!(a, s.phys + (AUDIO_OFF + i * (AUDIO_LEN / BDL_ENTRIES)) as u64);
        total += s.dma_rd32(o + 8) as usize;
        assert_eq!(s.dma_rd32(o + 12), 0);
    }
    assert_eq!(total, AUDIO_LEN);
}

#[test]
fn wav_parser_and_resampler() {
    let w = leak(sine_wav(16_000, 1.0, 0.5));
    let wv = wav::parse(w).unwrap();
    assert_eq!((wv.rate, wv.channels, wv.bits, wv.frames()), (16_000, 1, 16, 16_000));
    assert!((wv.seconds() - 1.0).abs() < 1e-3);
    assert!(wav::parse(b"nope").is_err() && wav::parse(&w[..20]).is_err());
    let mut bad = w.to_vec(); bad[20] = 3; // formato ponto flutuante
    assert!(wav::parse(&bad).unwrap_err().contains("PCM"));
    // 16 kHz -> 48 kHz: 4800 quadros andam 0,1 s
    let mut p = crate::player::Player::new();
    p.set_source(Some(wv), 0.0);
    let mut peak = 0.0f32;
    for _ in 0..4800 { let (l, r) = p.next(true); assert_eq!(l, r); peak = peak.max(l.abs()); }
    assert!((p.position_secs() - 0.1).abs() < 0.002, "{}", p.position_secs());
    assert!(peak > 0.4 && peak <= 0.5001, "pico {}", peak);
    // pausado: silencio e nao anda
    let before = p.position_secs();
    assert_eq!(p.next(false), (0.0, 0.0));
    assert_eq!(p.position_secs(), before);
    // buscar para 0,5 s e fim da faixa
    p.set_source(Some(wv), 0.5);
    assert!((p.position_secs() - 0.5).abs() < 0.001);
    p.set_source(Some(wv), 2.0);
    assert!(p.finished());
    assert_eq!(p.next(true), (0.0, 0.0));
}

#[test]
fn eight_bit_stereo_wav_is_expanded() {
    let mut f: Vec<u8> = Vec::new();
    f.extend_from_slice(b"RIFF"); f.extend_from_slice(&40u32.to_le_bytes()); f.extend_from_slice(b"WAVEfmt ");
    f.extend_from_slice(&16u32.to_le_bytes()); f.extend_from_slice(&1u16.to_le_bytes()); f.extend_from_slice(&2u16.to_le_bytes());
    f.extend_from_slice(&8000u32.to_le_bytes()); f.extend_from_slice(&16000u32.to_le_bytes()); f.extend_from_slice(&2u16.to_le_bytes()); f.extend_from_slice(&8u16.to_le_bytes());
    f.extend_from_slice(b"data"); f.extend_from_slice(&4u32.to_le_bytes()); f.extend_from_slice(&[255, 0, 128, 128]);
    let w = wav::parse(&f).unwrap();
    assert_eq!(w.frames(), 2);
    assert_eq!(w.frame(0), (127 << 8, -128 << 8));
    assert_eq!(w.frame(1), (0, 0));
    assert_eq!(w.frame(2), (0, 0));
}

#[test]
fn unsolicited_responses_in_the_rirb_are_skipped() {
    let mut s = Sim::new(); s.unsolicited = true;
    let d = Driver::init(&mut s).unwrap_or_else(|e| panic!("{} {:?}", e.msg, e.log));
    assert_eq!(d.codec.vendor, 0x10EC_0298, "o evento nao pode ser tomado como resposta");
    assert_eq!(d.codec.outputs.len(), 2);
}

#[test]
fn stream_descriptor_registers_follow_the_spec() {
    let (mut s, _d) = up();
    let base = reg::sd(1);
    assert_eq!(s.rd(base + reg::SD_LVI, 2), 7, "LVI = ultima entrada (N-1)");
    assert_eq!(s.rd(base + reg::SD_CBL, 4) as usize, AUDIO_LEN);
    assert_eq!(s.rd(base + reg::SD_FMT, 2), 0x0011);
    assert_eq!(s.rd(base + reg::SD_TAG, 1), 0x10, "tag do fluxo 1 nos bits 7:4");
    assert_eq!(s.rd(reg::CORBSIZE, 1) & 3, 2, "CORB de 256 entradas");
    assert_eq!(s.rd(reg::RIRBSIZE, 1) & 3, 2);
    assert_eq!(s.rd(reg::CORBCTL, 1) & 2, 2);
    assert_eq!(s.rd(reg::RIRBCTL, 1) & 2, 2);
}

fn ramp_ring(rate: u32, secs: f32, start: f32) -> crate::player::SharedRing {
    let mut r = crate::player::Ring::new(rate, start);
    let n = (secs * rate as f32) as usize;
    let mut v = Vec::new();
    for i in 0..n { let x = ((i % 20000) as i32 - 10000) as i16; v.push(x); v.push(x / 2); }
    r.push(&v);
    alloc::rc::Rc::new(core::cell::RefCell::new(r))
}

#[test]
fn stream_source_resamples_tracks_position_waits_for_data_and_finishes() {
    use crate::player::Player;
    let ring = ramp_ring(24_000, 1.0, 0.0);
    let mut p = Player::new();
    p.set_stream(ring.clone(), 0.0);
    assert!(p.has_source() && p.is_stream() && !p.finished());
    // 24 kHz -> 48 kHz: 4800 quadros andam 0,05 s da fonte... (2400 quadros de origem)
    let mut last = (0.0, 0.0);
    for _ in 0..4800 { last = p.next(true); }
    assert!((p.position_secs() - 0.1).abs() < 0.002, "{}", p.position_secs());
    assert!(last.0 != 0.0 && (last.1 / last.0 - 0.5).abs() < 0.05, "canais: {:?}", last);
    // acaba o que havia, sem fim declarado: silencio, nao anda e conta o estouro
    for _ in 0..60_000 { p.next(true); }
    let at = p.position_secs();
    assert_eq!(p.next(true), (0.0, 0.0));
    assert_eq!(p.position_secs(), at);
    assert!(ring.borrow().underruns > 0 && !p.finished());
    // chega mais dado: volta a tocar de onde parou
    let more = [1000i16, 1000, 1000, 1000, 1000, 1000, 1000, 1000];
    ring.borrow_mut().push(&more);
    let mut got = false;
    for _ in 0..2000 { let (l, _) = p.next(true); if l != 0.0 { got = true; } }
    assert!(got);
    // fim declarado: termina
    ring.borrow_mut().eof = true;
    for _ in 0..2000 { p.next(true); }
    assert!(p.finished());
    assert_eq!(p.next(true), (0.0, 0.0));
}

#[test]
fn stream_started_in_the_middle_reports_the_absolute_position_and_pause_does_not_advance() {
    use crate::player::Player;
    let ring = ramp_ring(48_000, 0.5, 12.0);
    let mut p = Player::new();
    p.set_stream(ring.clone(), 12.0);
    assert!((p.position_secs() - 12.0).abs() < 1e-3);
    for _ in 0..4800 { p.next(true); }
    assert!((p.position_secs() - 12.1).abs() < 0.002, "{}", p.position_secs());
    let at = p.position_secs();
    for _ in 0..100 { assert_eq!(p.next(false), (0.0, 0.0)); }
    assert_eq!(p.position_secs(), at);
    assert!(p.buffered_secs() > 0.35 && p.buffered_secs() < 0.45, "{}", p.buffered_secs());
}

#[test]
fn a_rewound_copy_of_the_player_replays_the_same_samples_even_after_trimming() {
    use crate::player::Player;
    let ring = ramp_ring(48_000, 2.0, 0.0);
    let mut p = Player::new();
    p.set_stream(ring.clone(), 0.0);
    for _ in 0..48_000 { p.next(true); }
    let snap = p.clone(); // o driver guarda isto antes de escrever
    let a: Vec<(f32, f32)> = (0..3000).map(|_| p.next(true)).collect();
    p.trim_history(); // a GUI joga fora o passado distante
    let mut q = snap; // ...e o driver volta ao ponto salvo (poucos ms atras)
    let b: Vec<(f32, f32)> = (0..3000).map(|_| q.next(true)).collect();
    assert_eq!(a, b);
    // o anel nao cresce sem limite
    for _ in 0..4 { for _ in 0..24_000 { p.next(true); } p.trim_history(); }
    assert!(ring.borrow().end() - ring.borrow().base() < 48_000, "anel guardou demais: {}", ring.borrow().end() - ring.borrow().base());
}

#[test]
fn mix_plays_a_stream_through_the_same_volume_path() {
    let mut m = Mix::new();
    m.set_music_stream(ramp_ring(48_000, 1.0, 0.0), 0.0);
    let ep = m.music_epoch;
    let mut out = vec![0u8; 4 * 4800];
    m.render(&mut out, 1.0, true);
    assert!(out.chunks_exact(4).any(|f| i16::from_le_bytes([f[0], f[1]]).abs() > 1000));
    m.set_music_stream(ramp_ring(48_000, 1.0, 0.0), 0.0);
    assert_ne!(m.music_epoch, ep, "troca de faixa muda a epoca (o driver nao desfaz isso ao voltar atras)");
}

#[test]
fn a_long_stall_plays_silence_not_a_repeat_of_the_old_sound() {
    // a GUI travou (USB, ACPI...): o hardware passa do que foi escrito e relê o anel. O que já foi tocado tem de estar zerado.
    let (mut s, mut d) = up();
    let mut m = Mix::new();
    let mut now = 0u64;
    m.play(wav::parse(click_wav(24_000, 0.6)).unwrap()); // 0,5 s de som: dura mais que o AHEAD
    d.feed(&mut s, &mut m, 1.0, true, now);
    run(&mut s, &mut d, &mut m, 1.0, true, &mut now, 6); // ~0,3 s de som já saiu
    let before = s.played.len();
    d.quiesce(&mut s); // a GUI sabe que vai travar (ou o gancho de USB percebeu): zera o anel
    s.advance(AUDIO_LEN * 5 / 2); // travada de ~1,7 s sem nenhum feed
    let stalled: Vec<u8> = s.played[before..].to_vec();
    let loud = |b: &[u8]| b.chunks_exact(2).filter(|c| i16::from_le_bytes([c[0], c[1]]) != 0).count();
    assert_eq!(loud(&stalled), 0, "travada longa: só silêncio, nada de repetir o clique");
    assert_eq!(d.underruns, 0, "quiesce não conta como estouro");
    // e o driver se recupera sem estalo extra: volta a tocar normalmente
    now += 1700;
    d.feed(&mut s, &mut m, 1.0, true, now);
    m.play(wav::parse(click_wav(2400, 0.6)).unwrap());
    run(&mut s, &mut d, &mut m, 1.0, true, &mut now, 4);
    assert!(loud(&s.played[before + stalled.len()..]) > 500, "som novo depois da travada toca");
}

#[test]
fn a_short_stall_plays_silence_after_the_written_audio_even_without_quiesce() {
    // travada entre o AHEAD (120 ms) e uma volta do anel: depois do que estava escrito sai silêncio (o anel atrás do ponteiro foi zerado), não lixo
    let (mut s, mut d) = up();
    let mut m = Mix::new();
    let mut now = 0u64;
    m.play(wav::parse(click_wav(24_000, 0.6)).unwrap());
    d.feed(&mut s, &mut m, 1.0, true, now);
    run(&mut s, &mut d, &mut m, 1.0, true, &mut now, 8);
    let before = s.played.len();
    s.advance(AUDIO_LEN * 3 / 4);
    let st: Vec<u8> = s.played[before..].to_vec();
    let loud = |b: &[u8]| b.chunks_exact(2).filter(|c| i16::from_le_bytes([c[0], c[1]]) != 0).count();
    assert_eq!(loud(&st[AHEAD as usize + 4_000..AUDIO_LEN * 3 / 4 - 2048]), 0, "depois do escrito (AHEAD): silêncio");
}

#[test]
fn c3125_audio_clock_is_the_mixer_position_minus_what_is_still_queued_in_the_ring() {
    use crate::driver::OUT_BYTES_PER_SEC;
    let (mut s, mut d) = up();
    let mut m = music_mix(3.0, 0.5);
    let mut now = 1000u64;
    d.feed(&mut s, &mut m, 0.5, true, now);
    for k in [5usize, 17, 31] {
        run(&mut s, &mut d, &mut m, 0.5, true, &mut now, k);
        let heard = s.played.len() as f32 / OUT_BYTES_PER_SEC as f32;
        let clock = m.music.position_secs() - d.queued_secs();
        assert!(d.queued_secs() > 0.05, "o anel fica ~80 ms à frente: {}", d.queued_secs());
        assert!((clock - heard).abs() < 0.01, "relógio de áudio {clock:.3} s, saiu de fato {heard:.3} s");
        assert!(m.music.position_secs() - heard > 0.05, "a posição do mixer está à frente do que se ouve");
    }
    d.stop(&mut s);
    assert_eq!(d.queued_secs(), 0.0, "parado: nada na fila");
}

#[test]
fn c22_ring_copy_frames_from_absolute_positions() {
    let mut r = crate::player::Ring::new(1000, 2.0); // base = 2000
    r.push(&[1, 2, 3, 4, 5, 6]);
    let mut out = [0i16; 8];
    assert_eq!(r.copy_frames(2000, &mut out), 3);
    assert_eq!(&out[..6], &[1, 2, 3, 4, 5, 6]);
    assert_eq!(r.copy_frames(2002, &mut out), 1);
    assert_eq!(&out[..2], &[5, 6]);
    assert_eq!(r.copy_frames(1999, &mut out), 0, "antes do começo: nada");
    assert_eq!(r.copy_frames(2003, &mut out), 0, "depois do fim: nada");
    let mut small = [0i16; 3];
    assert_eq!(r.copy_frames(2000, &mut small), 1, "só quadros inteiros");
    r.trim_before(2001);
    assert_eq!(r.copy_frames(2001, &mut out), 2);
}

/// C22.9: pausar/parar corta na hora: o que já estava escrito à frente no anel (os 120 ms do `AHEAD`) é refeito sem a
/// música (antes ele tocava até o fim: o som "sobrava" depois de fechar o vídeo).
#[test]
fn c229_pause_and_stop_cut_within_the_rewind_margin_not_after_the_whole_ahead() {
    for stop in [false, true] {
        let (mut s, mut d) = up();
        let mut m = music_mix(5.0, 0.5);
        let mut now = 0u64;
        d.feed(&mut s, &mut m, 1.0, true, now);
        run(&mut s, &mut d, &mut m, 1.0, true, &mut now, 20);
        let mark = s.played.len();
        if stop { m.set_music(None, 0.0); }
        m.cut_now();
        run(&mut s, &mut d, &mut m, 1.0, stop, &mut now, 20);
        // o simulador anda 25 ms (4800 bytes) por volta: o corte é visto uma volta depois, volta ao ponto salvo seguinte
        // à margem e, no pior caso, a mais uma volta. Antes do corte tocava o `AHEAD` inteiro (23040 bytes).
        let from = mark + 4800 + REWIND_MARGIN as usize + 4800;
        assert!(from < mark + AHEAD as usize);
        let tail: Vec<i16> = s.played[from..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert!(!tail.is_empty() && tail.iter().all(|&v| v == 0), "corte imediato ({})", if stop { "parar" } else { "pausar" });
        assert_eq!(d.underruns, 0);
    }
}

/// C27.5: o ALC298 do Surface Go sai do reset com o EAPD automatico ligado (coef 0x10, bit 9): desliga e nao mexe no resto.
#[test]
fn c275_o_eapd_automatico_do_realtek_e_desligado() {
    let (s, d) = up();
    assert_eq!(s.coef[0x10], 0x0020);
    assert!(s.coef.iter().enumerate().all(|(i, &v)| i == 0x10 || v == 0), "nenhum outro registrador do codec muda");
    assert!(d.codec.lines.iter().any(|l| l.contains("EAPD automatico desligado")));
    assert!(d.codec.lines.iter().any(|l| l.contains("amplificadores do pino") && l.contains("nid 2 39/39 (0 dB 39, max 87)")), "{:?}", d.codec.lines);
}

/// C27.5: acima de 100 % a musica sobe de verdade e nao satura; um som da interface nao fica mais alto que em 100 %.
#[test]
fn c275_reforco_e_som_envolvente() {
    fn rms(b: &[u8]) -> f32 { let v: Vec<f32> = b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(); (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt() }
    let run = |amp: f32, bar: f32, enh: bool| {
        let mut m = Mix::new();
        m.set_enhanced(enh);
        m.set_music(Some(wav::parse(sine_wav(48000, 4.0, amp).leak()).unwrap()), 0.0);
        let mut out = vec![0u8; 48000 * 4 * 3];
        m.render(&mut out, bar, true);
        let tail = &out[48000 * 4 * 2..];
        assert!(tail.chunks_exact(2).all(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs() < 32700), "sem saturar");
        rms(tail)
    };
    let (a, b) = (run(0.05, 1.0, false), run(0.05, 2.0, false));
    assert!((b / a - 2.5).abs() < 0.05, "200 % = +8 dB em som baixo: {}", b / a);
    assert!(run(0.05, 1.0, true) / a > 1.8, "o som envolvente levanta o filme gravado baixo");
    let _ = run(0.9, 2.0, true);
    let ui = |bar: f32| { let mut m = Mix::new(); m.play(wav::parse(click_wav(2000, 0.2)).unwrap()); m.activate_pending(); let mut o = vec![0u8; 8000]; m.render(&mut o, bar, false); rms(&o) };
    assert!((ui(2.0) / ui(1.0) - 1.0).abs() < 0.01, "clique da interface nao passa do volume normal");
}
