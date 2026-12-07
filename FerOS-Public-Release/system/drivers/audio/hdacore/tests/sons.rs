//! Confere os WAVs de sons do sistema embutidos pelo GUI (`fer-gui/assets/sons/classico`, os do Fer original): todos existem para
//! cada `Sound`, abrem no leitor do driver, têm 48 kHz/16 bits, duração razoável e não estouram nem ficam mudos.
use hdacore::wav;
use fer_core::sound::Sound;
use std::{fs, path::PathBuf};

fn dir(sub: &str) -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../apps/shell/assets/sons").join(sub) }

#[test]
fn every_sound_has_a_valid_wav_in_both_folders() {
    for sub in ["classico"] {
        for s in Sound::ALL {
            let path = dir(sub).join(format!("{}.wav", s.file()));
            let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
            let w = wav::parse(&bytes).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
            assert_eq!((w.rate, w.bits), (48_000, 16), "{}", path.display());
            assert!(w.seconds() > 0.008 && w.seconds() < 8.0, "{}: {} s", path.display(), w.seconds());
            let (mut peak, mut energy) = (0i32, 0f64);
            for i in 0..w.frames() { let (l, _) = w.frame(i); peak = peak.max(l.abs()); energy += (l as f64).powi(2); }
            assert!(peak > 1500, "{}: mudo (pico {})", path.display(), peak);
            assert!(peak < 32760, "{}: estourado (pico {})", path.display(), peak);
            assert!((energy / w.frames() as f64).sqrt() > 150.0, "{}: quase mudo", path.display());
        }
    }
}

#[test]
fn the_gui_embeds_every_file_name_in_both_packs() {
    // C22: os sons são embutidos pelo audio-svc (o som saiu da interface); a lista dos índices está no svc_protocol
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let svc = fs::read_to_string(root.join("system/services/audio-svc/src/main.rs")).unwrap();
    let proto = fs::read_to_string(root.join("system/runtime/fer-rt/src/svc_protocol.rs")).unwrap();
    for s in Sound::ALL {
        let needle = format!("\"{}\"", s.file());
        assert!(svc.matches(&needle).count() >= 1, "{} falta no pacote de sons do audio-svc", s.file());
        assert!(proto.matches(&needle).count() >= 1, "{} falta na lista SOUNDS do svc_protocol", s.file());
    }
    // nenhum arquivo sobrando em disco sem uso
    for sub in ["classico"] {
        let used: Vec<&str> = Sound::ALL.iter().map(|s| s.file()).collect();
        for e in fs::read_dir(dir(sub)).unwrap() {
            let n = e.unwrap().file_name().into_string().unwrap();
            let stem = n.trim_end_matches(".wav");
            assert!(used.contains(&stem), "{}/{} não é usado por nenhum Sound", sub, n);
        }
    }
}

#[test]
fn snes_music_tracks_are_embedded_and_valid() {
    let src = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../apps/shell/src/music_data.rs")).unwrap();
    assert!(src.contains("[(&str, &str, &str, &[u8]); 15]"));
    for i in 10..15 {
        assert!(src.contains(&format!("musicas/{i}.wav")), "faixa {i} fora de music_data.rs");
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../../../apps/shell/assets/musicas/{i}.wav"));
        let bytes = fs::read(&path).unwrap();
        let w = wav::parse(&bytes).unwrap();
        assert_eq!((w.rate, w.channels, w.bits), (16_000, 1, 16));
        assert!(w.seconds() > 25.0 && w.seconds() < 70.0, "{i}: {} s", w.seconds());
        let peak = (0..w.frames()).map(|k| w.frame(k).0.abs()).max().unwrap();
        assert!(peak > 8000 && peak < 32700, "{i}: pico {peak}");
    }
}
