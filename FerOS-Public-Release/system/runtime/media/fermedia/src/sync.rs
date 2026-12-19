//! C3.179 — **sincronia com o áudio** (o áudio é o relógio mestre, como no BeOS): o que o decodificador faz com a
//! próxima amostra conforme o quanto o vídeo está atrás do som.
//!
//! Até a C3.178 o decodificador decodificava **tudo** e só descartava depois o quadro atrasado: se a decodificação (ou a
//! leitura do arquivo) ficasse um pouco mais lenta que o tempo real, o vídeo nunca alcançava o som, e no fim o áudio
//! acabava com a imagem parada antes do fim. Agora a decisão vem **antes** de decodificar:
//!
//! * atrás mais que [`SKIP_BEHIND_S`]: quadros que nenhum outro usa como referência (H.264 `nal_ref_idc = 0`, os B comuns)
//!   são pulados sem decodificar — economiza GPU, cópia e leitura;
//! * atrás mais que [`JUMP_BEHIND_S`]: pula para o próximo quadro-chave depois do relógio (se estiver a menos de
//!   [`MAX_JUMP_AHEAD_S`]); o vídeo volta a andar junto com o som em vez de correr atrás dele;
//! * no resto, decodifica normalmente.

/// Atraso a partir do qual quadros sem referência são pulados antes de decodificar.
pub const SKIP_BEHIND_S: f64 = 0.06;
/// Atraso a partir do qual o decodificador salta para o próximo quadro-chave.
pub const JUMP_BEHIND_S: f64 = 0.5;
/// Salto máximo à frente do relógio (GOP longo demais: melhor pular os quadros sem referência e alcançar aos poucos).
pub const MAX_JUMP_AHEAD_S: f64 = 4.0;
/// Depois de um salto, outro só depois disto (s): dá tempo de o relógio e a fila assentarem.
pub const JUMP_COOLDOWN_S: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Decode, SkipNonRef, JumpTo(usize) }

/// Decide o que fazer com a amostra `next` (tempo `next_s`), dado o relógio do áudio `clock_s` (`None` = parado, sem
/// pressa), se ela é sem referência, o próximo quadro-chave depois do relógio (`(índice, tempo)`) e os segundos desde o
/// último salto.
pub fn decide(next_s: f64, clock_s: Option<f64>, nonref: bool, next_key: Option<(usize, f64)>, since_jump_s: f64) -> Action {
    let Some(clock) = clock_s else { return Action::Decode };
    let behind = clock - next_s;
    if behind > JUMP_BEHIND_S && since_jump_s >= JUMP_COOLDOWN_S {
        if let Some((k, ks)) = next_key { if ks >= clock - 0.05 && ks - clock <= MAX_JUMP_AHEAD_S { return Action::JumpTo(k); } }
    }
    if behind > SKIP_BEHIND_S && nonref { return Action::SkipNonRef; }
    Action::Decode
}

/// Primeiro quadro-chave a partir de `from` cujo tempo é >= `target_s`. `key(i)`/`secs(i)` descrevem a amostra `i`.
pub fn next_key_after(n: usize, from: usize, target_s: f64, key: impl Fn(usize) -> bool, secs: impl Fn(usize) -> f64) -> Option<(usize, f64)> {
    (from..n).find(|&i| key(i) && secs(i) >= target_s).map(|i| (i, secs(i)))
}

/// Uma unidade de acesso H.264 (NALs já separados) é **sem referência**: todas as fatias têm `nal_ref_idc == 0`.
pub fn h264_nonref(nals: &[&[u8]]) -> bool {
    let mut slices = 0;
    for n in nals {
        let Some(&h) = n.first() else { continue };
        let ty = h & 0x1F;
        if ty == 5 { return false; } // IDR e sempre referencia
        if ty == 1 { slices += 1; if (h >> 5) & 3 != 0 { return false; } }
    }
    slices > 0
}

/// Relógio do áudio extrapolado: o último valor recebido (`clock_s`, lido no instante real `at_us`) mais o tempo que
/// passou desde então, até `max_extra_us` (o relógio pode ter parado sem avisar ainda). Parado = o valor recebido.
pub fn extrapolate(clock_s: f64, at_us: u64, now_us: u64, moving: bool, max_extra_us: u64) -> f64 {
    if !moving { return clock_s; }
    clock_s + now_us.saturating_sub(at_us).min(max_extra_us) as f64 / 1e6
}

/// C27.5: segundos → unidades da faixa, arredondando (o inverso exato de `pts / escala`).
pub fn to_ticks(secs: f64, timescale: u64) -> i64 { (secs.max(0.0) * timescale as f64 + 0.5) as i64 }

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn behind_the_audio_skips_before_decoding_and_jumps_to_the_next_keyframe() {
        // amostras a 30 qps, quadro-chave a cada 2 s
        let secs = |i: usize| i as f64 / 30.0;
        let key = |i: usize| i % 60 == 0;
        assert_eq!(decide(1.0, Some(1.02), true, None, 9.0), Action::Decode, "20 ms: nada");
        assert_eq!(decide(1.0, Some(1.1), true, None, 9.0), Action::SkipNonRef, "100 ms atras: pula o B sem decodificar");
        assert_eq!(decide(1.0, Some(1.1), false, None, 9.0), Action::Decode, "quadro de referencia sempre decodifica");
        let k = next_key_after(300, 31, 1.7, key, secs);
        assert_eq!(k, Some((60, 2.0)));
        assert_eq!(decide(1.0, Some(1.7), false, k, 9.0), Action::JumpTo(60), "700 ms atras: salta para o quadro-chave de 2 s");
        assert_eq!(decide(1.0, Some(1.7), true, k, 0.5), Action::SkipNonRef, "salto recente: so pula os sem referencia");
        assert_eq!(decide(1.0, Some(1.7), false, Some((300, 10.0)), 9.0), Action::Decode, "quadro-chave longe demais");
        assert_eq!(decide(1.0, None, true, k, 9.0), Action::Decode, "relogio parado (pausa): sem pressa");
        assert_eq!(decide(2.0, Some(1.0), true, k, 9.0), Action::Decode, "adiantado: decodifica e espera");
    }

    #[test]
    fn h264_nonref_and_clock_extrapolation() {
        let b: Vec<&[u8]> = alloc::vec![&[0x09, 0xF0][..], &[0x01, 0x9A][..], &[0x01, 0x9E][..]]; // AUD + 2 fatias ref_idc 0
        assert!(h264_nonref(&b));
        let p: Vec<&[u8]> = alloc::vec![&[0x41, 0x9A][..]]; // ref_idc 2
        assert!(!h264_nonref(&p));
        let idr: Vec<&[u8]> = alloc::vec![&[0x67, 0][..], &[0x65, 0x88][..]];
        assert!(!h264_nonref(&idr));
        assert!(!h264_nonref(&[]), "sem fatia nao e pulavel");
        assert_eq!(extrapolate(10.0, 1_000_000, 1_050_000, true, 300_000), 10.05);
        assert_eq!(extrapolate(10.0, 1_000_000, 9_000_000, true, 300_000), 10.3, "no maximo 300 ms a frente");
        assert_eq!(extrapolate(10.0, 1_000_000, 1_050_000, false, 300_000), 10.0);
    }

    #[test]
    fn c275_o_tempo_de_um_quadro_volta_exatamente_para_ele() {
        let mut truncava = 0;
        for ts in [600u64, 12_800, 15_360, 24_000, 30_000, 48_000, 90_000, 1_000_000_000] {
            for k in 0..20_000u64 {
                let pts = k * 1001 * ts / 24_000;
                let secs = pts as f64 / ts as f64;
                assert_eq!(to_ticks(secs, ts), pts as i64, "{ts} {k}");
                if (secs * ts as f64) as i64 != pts as i64 { truncava += 1; }
            }
        }
        assert!(truncava > 0, "a conta antiga errava por 1 em alguns quadros (o salto voltava um grupo inteiro)");
    }
}
