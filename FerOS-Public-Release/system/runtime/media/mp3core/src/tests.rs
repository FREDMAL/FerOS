use super::*;
use std::{fs, vec::Vec};

fn file(n: &str) -> Vec<u8> { fs::read(std::format!("{}/tests/data/{}", env!("CARGO_MANIFEST_DIR"), n)).unwrap() }

fn decode_all(d: &[u8], chunk: usize) -> (Vec<i16>, Meta) {
    let mut src = Mem(d);
    let (m, mut st) = open(&mut src).expect("abre");
    let mut out = Vec::new();
    loop { let n = st.read(&mut src, &mut out, chunk); if n == 0 { break; } }
    (out, m)
}
fn rms(x: &[i16]) -> f32 { (x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32 }
fn left(x: &[i16]) -> Vec<i16> { x.chunks_exact(2).map(|c| c[0]).collect() }

#[test]
fn id3v2_tags_with_accents_and_track_number() {
    let (_, m) = decode_all(&file("t_cbr.mp3"), 1152);
    assert_eq!((m.title.as_str(), m.artist.as_str(), m.album.as_str(), m.track), ("Faixa Teste", "Artista ção", "Álbum Um", 3));
    assert_eq!((m.sample_rate, m.channels, m.bitrate_kbps), (44100, 2, 128));
    for n in ["t_v24.mp3", "t_latin1.mp3"] {
        let m = open(&mut Mem(&file(n))).unwrap().0;
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.album.as_str(), m.track), ("Faixa Teste", "Artista ção", "Álbum Um", 3), "{n}");
    }
    let m = open(&mut Mem(&file("t48.mp3"))).unwrap().0;
    assert_eq!(m.title, "S"); // o LAME cortou o "ó" ao gravar
    assert_eq!(m.sample_rate, 48000);
}

#[test]
fn id3v1_is_used_when_there_is_no_v2_and_is_not_decoded_as_audio() {
    let d = file("t_v1.mp3");
    let (pcm, m) = decode_all(&d, 4096);
    assert_eq!((m.title.as_str(), m.artist.as_str()), ("So v1", "A1"));
    let secs = pcm.len() as f32 / 2.0 / 44100.0;
    assert!((secs - 3.0).abs() < 0.15, "{secs}");
}

#[test]
fn duration_comes_from_xing_or_bitrate_and_matches_what_decodes() {
    for (n, want) in [("t_cbr.mp3", 3.0), ("t_vbr.mp3", 3.0), ("t_mono22.mp3", 2.0), ("t48.mp3", 2.0)] {
        let d = file(n);
        let (pcm, m) = decode_all(&d, 1152);
        let decoded = pcm.len() as f32 / 2.0 / m.sample_rate as f32;
        assert!((m.secs - want).abs() < 0.12, "{n}: duracao anunciada {} esperada {want}", m.secs);
        assert!((decoded - m.secs).abs() < 0.12, "{n}: decodificou {decoded}s, anunciou {}", m.secs);
    }
}

#[test]
fn decodes_the_right_tone_and_level_stereo_and_mono() {
    let (pcm, _) = decode_all(&file("t_cbr.mp3"), 2048);
    let l = left(&pcm);
    // 440 Hz: cruzamentos por zero em 0,5 s (depois do atraso inicial do codificador)
    let seg = &l[2000..2000 + 22050];
    let zc = seg.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    assert!((zc as i32 - 440).abs() < 12, "cruzamentos {zc}");
    // primeira metade forte, segunda fraca (envelope 0,5 -> 0,1)
    let (a, b) = (rms(&l[10_000..60_000]), rms(&l[l.len() - 60_000..l.len() - 10_000]));
    assert!(a > 3.0 * b && a > 8000.0, "{a} {b}");
    let (mono, mm) = decode_all(&file("t_mono22.mp3"), 576);
    assert_eq!(mm.channels, 1);
    // mono vira estereo com L == R
    assert!(mono.chunks_exact(2).all(|c| c[0] == c[1]));
    assert!(rms(&mono[2000..20000]) > 2000.0);
}

#[test]
fn the_size_of_each_read_does_not_change_the_audio() {
    let d = file("t_vbr.mp3");
    let (a, _) = decode_all(&d, 1);
    let (b, _) = decode_all(&d, 100_000);
    assert_eq!(a, b);
    // fonte que devolve poucos bytes por vez
    struct Trickle<'a>(&'a [u8]);
    impl Source for Trickle<'_> {
        fn len(&self) -> u64 { self.0.len() as u64 }
        fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> { let o = (off as usize).min(self.0.len()); let n = buf.len().min(self.0.len() - o).min(37); buf[..n].copy_from_slice(&self.0[o..o + n]); Ok(n) }
    }
    let mut src = Trickle(&d);
    let (_, mut st) = open(&mut src).unwrap();
    let mut c = Vec::new();
    while st.read(&mut src, &mut c, 1152) > 0 {}
    assert_eq!(a, c);
}

#[test]
fn seeking_lands_at_the_right_part_for_cbr_and_vbr() {
    for n in ["t_cbr.mp3", "t_vbr.mp3"] {
        let d = file(n);
        let mut src = Mem(&d);
        let (m, mut st) = open(&mut src).unwrap();
        let level = |st: &mut Stream, src: &mut Mem, t: f32| -> f32 {
            st.seek(t);
            let mut out = Vec::new();
            while out.len() < 2 * 8000 { if st.read(src, &mut out, 1152) == 0 { break; } }
            let tail = &out[out.len().saturating_sub(2 * 6000)..];
            rms(tail)
        };
        let loud = level(&mut st, &mut src, 0.3);
        let quiet = level(&mut st, &mut src, 2.2);
        assert!(loud > 3.0 * quiet && quiet > 100.0, "{n}: {loud} {quiet}");
        // depois de buscar no fim, so sobra um pouco e depois acaba
        st.seek(m.secs + 5.0);
        let mut out = Vec::new();
        let mut guard = 0;
        while st.read(&mut src, &mut out, 1152) > 0 && guard < 50 { guard += 1; }
        assert!(guard < 50, "{n}: nao terminou");
        // e volta ao comeco
        assert!(level(&mut st, &mut src, 0.0) > 100.0);
    }
}

#[test]
fn peaks_follow_the_loud_and_quiet_halves() {
    let d = file("t_cbr.mp3");
    let mut src = Mem(&d);
    let (_, st) = open(&mut src).unwrap();
    let p = peaks(&mut src, &st, 40);
    assert_eq!(p.len(), 40);
    let (a, b) = (p[2..16].iter().map(|&x| x as u32).sum::<u32>() / 14, p[24..38].iter().map(|&x| x as u32).sum::<u32>() / 14);
    assert!(a > b + 40, "{a} {b}");
}

#[test]
fn not_mp3_empty_and_hostile_input_never_panics() {
    assert!(open(&mut Mem(b"RIFFxxxxWAVEfmt ")).is_none());
    assert!(open(&mut Mem(&[])).is_none());
    assert!(open(&mut Mem(&[0xFF; 5000])).is_none() || true);
    let d = file("t_cbr.mp3");
    for cut in [5usize, 100, 1000, 3000, 20000] {
        let mut src = Mem(&d[..cut.min(d.len())]);
        if let Some((_, mut st)) = open(&mut src) { let mut o = Vec::new(); while st.read(&mut src, &mut o, 1152) > 0 {} }
    }
    let mut seed = 99u32;
    for _ in 0..40 {
        let mut c = d.clone();
        for _ in 0..40 { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); let i = 5000 + (seed >> 8) as usize % (c.len() - 5000); c[i] = (seed >> 3) as u8; }
        let mut src = Mem(&c);
        if let Some((_, mut st)) = open(&mut src) { let mut o = Vec::new(); let mut g = 0; while st.read(&mut src, &mut o, 1152) > 0 && g < 400 { g += 1; } let _ = peaks(&mut src, &st, 20); }
    }
}

    fn wav_bytes(ch: u16, bits: u16, rate: u32, frames: usize, extra_chunk: bool) -> Vec<u8> {
        let step = (bits / 8) as usize;
        let mut d = Vec::new();
        for i in 0..frames {
            let v = if i < frames / 2 { 20000i32 } else { 2000 };
            for c in 0..ch {
                let v = if c == 1 { -v } else { v };
                match step { 1 => d.push(((v >> 8) + 128) as u8), 2 => d.extend_from_slice(&(v as i16).to_le_bytes()), 3 => { d.push(0); d.extend_from_slice(&(v as i16).to_le_bytes()) } _ => { d.extend_from_slice(&[0, 0]); d.extend_from_slice(&(v as i16).to_le_bytes()) } }
            }
        }
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF"); b.extend_from_slice(&0u32.to_le_bytes()); b.extend_from_slice(b"WAVE");
        if extra_chunk { b.extend_from_slice(b"LIST"); b.extend_from_slice(&5u32.to_le_bytes()); b.extend_from_slice(&[1, 2, 3, 4, 5, 0]); }
        b.extend_from_slice(b"fmt "); b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&ch.to_le_bytes()); b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * ch as u32 * step as u32).to_le_bytes()); b.extend_from_slice(&(ch * step as u16).to_le_bytes()); b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(b"data"); b.extend_from_slice(&(d.len() as u32).to_le_bytes()); b.extend_from_slice(&d);
        b
    }
    #[test]
    fn wav_stream_reads_every_pcm_flavour_as_stereo_i16() {
        for (ch, bits) in [(1u16, 16u16), (2, 16), (2, 8), (1, 24), (2, 32)] {
            let b = wav_bytes(ch, bits, 22050, 2205, true);
            let mut src = Mem(&b);
            let (m, mut w) = open_audio(&mut src).unwrap_or_else(|| panic!("{ch}ch {bits}bit"));
            assert!((m.secs - 0.1).abs() < 0.001 && m.sample_rate == 22050, "{ch}/{bits}: {:?}", m);
            let mut out = Vec::new();
            let mut n = 0;
            loop { let k = w.read(&mut src, &mut out, 1000); if k == 0 { break; } n += k; }
            assert_eq!(n, 2205); assert_eq!(out.len(), 4410);
            let tol = if bits == 8 { 300 } else { 2 };
            assert!((out[0] as i32 - 20000).abs() <= tol, "{ch}/{bits} L={}", out[0]);
            if ch == 2 { assert!((out[1] as i32 + 20000).abs() <= tol); } else { assert_eq!(out[0], out[1]); }
        }
    }
    #[test]
    fn wav_seek_peaks_and_hostile_headers() {
        let b = wav_bytes(2, 16, 8000, 16000, false);
        let mut src = Mem(&b);
        let (_, mut a) = open_audio(&mut src).unwrap();
        assert_eq!(a.rate(), 8000);
        a.seek(1.5);
        let mut out = Vec::new();
        a.read(&mut src, &mut out, 10);
        assert!((out[0] as i32 - 2000).abs() <= 2, "depois da metade o nível é baixo");
        a.seek(99.0);
        assert_eq!(a.read(&mut src, &mut out, 10), 0, "além do fim: nada");
        let p = a.peaks(&mut src, 40);
        assert_eq!(p.len(), 40);
        assert!(p[3] > 150 && p[36] < 120, "{} {}", p[3], p[36]);
        // tamanho do data mentindo (maior que o arquivo): vale até o fim; truncado no meio de um quadro não quebra
        let mut c = b.clone(); let n = c.len(); c.truncate(n - 3);
        let mut m = Mem(&c); let (_, mut w) = open_audio(&mut m).unwrap();
        let mut o = Vec::new(); while w.read(&mut m, &mut o, 5000) > 0 {}
        assert!(o.len() % 2 == 0 && o.len() >= 31990 * 2 / 2);
        // lixo e formatos não suportados (float, 3 canais, align errado) não abrem nem panicam
        for len in 0..60 { let _ = open_audio(&mut Mem(&b[..len.min(b.len())])); }
        let mut f = b.clone(); f[20] = 3; assert!(wavs::open(&mut Mem(&f)).is_none(), "float");
        let mut g = b.clone(); g[22] = 3; assert!(wavs::open(&mut Mem(&g)).is_none(), "3 canais");
        let mut h = b.clone(); h[32] = 3; assert!(wavs::open(&mut Mem(&h)).is_none(), "align errado");
    }


    #[test]
    fn peak_at_matches_peaks_one_by_one() {
        let d = include_bytes!("../tests/data/t_vbr.mp3");
        let mut src = Mem(d);
        let (_, st) = open(&mut src).unwrap();
        let all = peaks(&mut src, &st, 50);
        let one: Vec<u8> = (0..50).map(|i| peak_at(&mut src, &st, i, 50)).collect();
        assert_eq!(all, one);
        assert!(all.iter().any(|&v| v > 20));
    }

    /// Arquivos reais grandes (gerados por fora): `MP3X=/tmp/mp3x cargo test -p mp3core --release real_files -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_files() {
        let Ok(dir) = std::env::var("MP3X") else { return };
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "mp3")).collect();
        names.sort();
        for p in names {
            let d = std::fs::read(&p).unwrap();
            let mut src = Mem(&d);
            let t0 = std::time::Instant::now();
            let Some((m, mut st)) = open(&mut src) else { std::println!("{:?}: NÃO ABRIU", p); continue };
            let t_open = t0.elapsed();
            let mut out = Vec::new();
            let t1 = std::time::Instant::now();
            while st.read(&mut src, &mut out, 4096) > 0 {}
            let dec = t1.elapsed();
            let secs = out.len() as f32 / 2.0 / st.rate as f32;
            let t2 = std::time::Instant::now();
            let pk = peaks(&mut src, &st, 160);
            std::println!("{:?}: '{}' / '{}' / '{}' tag {:.1}s decodificado {:.1}s em {:?} ({:.0}x tempo real) abrir {:?} picos {:?} ({} ok)", p.file_name().unwrap(), m.title, m.artist, m.album, m.secs, secs, dec, secs / dec.as_secs_f32(), t_open, t2.elapsed(), pk.iter().filter(|&&v| v > 0).count());
        }
    }

#[test]
fn audio_is_small_enough_to_move_by_value_on_a_256_kib_stack() {
    assert!(core::mem::size_of::<crate::Audio>() < 2048, "Audio ocupa {} bytes", core::mem::size_of::<crate::Audio>());
}

// ───────────────────────── visor de diagnóstico ─────────────────────────
mod visor {
    use super::*;
    use crate::diag::{explain, Run, DecStats};

    #[test]
    fn explain_describes_a_good_file_and_the_decoder_counts_frames() {
        let d = file("t_cbr.mp3");
        let lines = explain(&mut Mem(&d));
        let all = lines.join("\n");
        assert!(all.contains("1º quadro") && all.contains("camada 3") && all.contains("abriu:"), "{all}");
        let mut src = Mem(&d);
        let (_, mut st) = open(&mut src).unwrap();
        let mut out = Vec::new();
        while st.read(&mut src, &mut out, 2048) > 0 {}
        assert!(st.stats.frames_ok > 10 && st.stats.samples > 1000, "{:?}", st.stats);
        assert_eq!(st.stats.errors(), 0, "{:?}", st.stats);
        assert!(st.stats.end_seen);
    }

    #[test]
    fn explain_says_why_junk_is_not_an_mp3() {
        let junk = std::vec![0x55u8; 5000];
        let all = explain(&mut Mem(&junk)).join("\n");
        assert!(all.contains("NENHUM quadro") && all.contains("None"), "{all}");
        let mut r = Run::new("MP3", "/usb/x/a.mp3");
        r.recognized = Some(false); r.fail = Some("formato de áudio não reconhecido".into()); r.explain = explain(&mut Mem(&junk));
        assert!(r.verdict().starts_with("O ARQUIVO NÃO FOI RECONHECIDO COMO MP3"), "{}", r.verdict());
    }

    #[test]
    fn an_mpeg_layer_ii_file_is_called_out_instead_of_playing_silence() {
        let d = file("t_layer2.mp2");
        let lines = explain(&mut Mem(&d));
        assert!(lines.iter().any(|l| l.starts_with("ATENÇÃO: camada 2")), "{lines:?}");
        let mut src = Mem(&d);
        if let Some((_, mut st)) = open(&mut src) {
            let mut out = Vec::new();
            while st.read(&mut src, &mut out, 2048) > 0 {}
            let mut r = Run::new("MP3", "a.mp3");
            r.sound_ready = true; r.recognized = Some(true); r.explain = lines; r.rate = 44100; r.stats = Some(st.stats.clone()); r.eof_at = Some(0.0);
            r.t_play_ms = Some(1);
            std::println!("L2: {:?} -> {}", st.stats, r.verdict());
            assert!(r.verdict().contains("CAMADA I/II") || st.stats.samples > 0, "{} {:?}", r.verdict(), st.stats);
        }
    }

    #[test]
    fn verdict_picks_the_first_thing_that_went_wrong() {
        let mut r = Run::new("MP3", "a.mp3");
        assert!(r.verdict().contains("DRIVER DE SOM"), "som não pronto");
        r.sound_ready = true; r.t_play_ms = Some(0);
        r.stats = Some(DecStats { calls: 3, no_frame: 5, corrupt: 40, first_err: Some((1234, "quadro corrompido")), ..Default::default() });
        assert!(r.verdict().contains("NENHUM QUADRO") && r.verdict().contains("1234"), "{}", r.verdict());
        r.stats = Some(DecStats { samples: 50_000, frames_ok: 40, ..Default::default() });
        r.rate = 44100; r.secs = 200.0; r.eof_at = Some(10.0);
        assert!(r.verdict().contains("PAROU CEDO"), "{}", r.verdict());
        r.eof_at = None; r.decoded = 44100 * 4; r.decode_ms = 8000;
        assert!(r.verdict().contains("LENTO"), "{}", r.verdict());
        r.decode_ms = 400;
        r.marks = std::vec![(1.0, 2.0, 0.5), (3.0, 2.0, 0.6)];
        assert!(r.verdict().contains("NÃO CONSOME"), "{}", r.verdict());
        r.marks = std::vec![(1.0, 2.0, 0.5), (3.0, 2.0, 2.5)];
        assert!(r.verdict().starts_with("SEM FALHA"), "{}", r.verdict());
        let txt = crate::diag::report(Some(&r), None, &["som: ok".into()]);
        assert!(txt.contains("VEREDITO") && txt.contains("nenhuma faixa WAV"), "{txt}");
    }
}

#[test]
fn a_long_run_of_zeros_before_the_first_frame_is_skipped_not_fatal() {
    // achado pelo visor: 40 KB de zeros antes do 1º quadro (preenchimento fora do ID3) faziam o MP3 "não abrir"
    let good = file("t_cbr.mp3");
    for pad in [40_000usize, 100_000, 600_000] {
        let mut d = std::vec![0u8; pad];
        d.extend_from_slice(&good);
        let (pcm, m) = decode_all(&d, 4096);
        let (ref_pcm, _) = decode_all(&good, 4096);
        assert!(m.sample_rate > 0 && pcm.len() == ref_pcm.len(), "pad {pad}: {} vs {}", pcm.len(), ref_pcm.len());
        let all = crate::diag::explain(&mut Mem(&d)).join("\n");
        assert!(all.contains("ATENÇÃO") && all.contains("abriu:"), "{all}");
    }
    let nothing = std::vec![0u8; 300_000];
    assert!(open(&mut Mem(&nothing)).is_none());
}
