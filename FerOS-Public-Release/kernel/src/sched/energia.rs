//! C25: **economia de energia** — as regras puras (testadas no host). O uso fica em `runtime::energy`.
//!
//! O dreno de bateria da C24 não vinha de um defeito só. Vinha de muitas acordadas pequenas: o processador 0 acordava
//! a cada 10 ms para conferir um teclado PS/2 que o Surface Go nem tem; seis serviços acordavam a cada 15–25 ms cada um
//! num instante diferente; nada mudava com a tela apagada; e o HWP pedia preferência por desempenho (EPP 0x40), então
//! qualquer carguinha subia a frequência. Cada acordada tira o pacote dos estados fundos (PC6/PC8/PC10), onde o
//! Kaby Lake-Y gasta décimos de watt em vez de watts.
//!
//! As regras:
//! - **dica de energia** (`H_*`): a interface diz se a tela está apagada, se está na bateria e o modo escolhido;
//! - **EPP pela dica**: desempenho 0x40, equilibrado 0x80, economia 0xC0, tela apagada 0xFF (o mesmo que o Linux chama
//!   de `performance`/`balance_performance`/`balance_power`/`power`);
//! - **acordadas alinhadas** (`coalesce`): o sono de um processo comum (não o da interface, não o de tempo real) termina
//!   num múltiplo de uma grade de potência de 2. Todos caem nos mesmos instantes, e o processador acorda uma vez por
//!   grade em vez de uma vez por serviço. O atraso nunca passa de metade do sono pedido;
//! - **conferência do processador 0** (`bsp_period_ms`): só a 10 ms se existe controlador PS/2 de verdade.

pub use fer_abi::energia::{active, deep_sleep, encode, profile, H_DEEP_SLEEP, H_ON_BATTERY, H_PROFILE_SHIFT, H_SCREEN_OFF, H_VALID, PROFILE_BALANCED, PROFILE_PERFORMANCE, PROFILE_SAVER};

/// Sono mínimo (ms) que entra na grade: abaixo disso o processo está trabalhando (pacing curto, espera de E/S).
pub const MIN_COALESCE_MS: u64 = 8;
/// Grade máxima (ms) com a tela acesa e apagada.
pub const GRID_ON_MS: u64 = 8;
pub const GRID_OFF_MS: u64 = 32;
/// C26: grade máxima no sono profundo (os serviços dormem ~1 s; tudo acorda junto, 4 vezes por segundo no máximo).
pub const GRID_DEEP_MS: u64 = 256;

/// C26: no sono profundo o HWP fica preso na frequência mínima (máximo = mínimo): nada de fundo sobe o relógio.
pub const fn cap_to_min(h: u32) -> bool { deep_sleep(h) }

/// C27.6: com a tela em uso, o mínimo do HWP sobe para a frequência garantida (menos no modo economia). Um quadro é uma
/// rajada de ~10 ms: pela carga média o processador ficava em 700 MHz, no meio da frequência dele, e cada quadro de uma
/// rolagem levava mais de uma varredura da tela.
pub const fn floor(h: u32) -> bool { active(h) && profile(h) != PROFILE_SAVER }

/// Preferência de energia do HWP (0 = desempenho máximo, 255 = economia máxima) para a dica.
pub const fn epp(h: u32) -> u8 {
    if h & H_SCREEN_OFF != 0 { return 0xFF; }
    if floor(h) { return 0x40; }
    match profile(h) { PROFILE_PERFORMANCE => 0x40, PROFILE_SAVER => 0xC0, _ => 0x80 }
}

/// Maior potência de 2 que não passa de `x` (0 para 0).
const fn pow2_floor(x: u64) -> u64 { if x == 0 { 0 } else { 1 << (63 - x.leading_zeros()) } }

/// Quando acorda um processo que pediu `req` ms de sono em `now`. `exempt`: interface ou tempo real (nunca alinha).
pub fn coalesce(now: u64, req: u64, h: u32, exempt: bool) -> u64 {
    let at = now.saturating_add(req);
    if exempt || req < MIN_COALESCE_MS { return at; }
    let cap = if deep_sleep(h) { GRID_DEEP_MS } else if h & H_SCREEN_OFF != 0 { GRID_OFF_MS } else { GRID_ON_MS };
    let grid = pow2_floor(req / 2).min(cap);
    if grid < 4 { return at; }
    at.div_ceil(grid).saturating_mul(grid)
}

/// De quanto em quanto tempo o processador 0 confere o teclado PS/2 e o fim do grupo, dormindo.
pub const fn bsp_period_ms(group_active: bool, ps2_present: bool, h: u32) -> u64 {
    if deep_sleep(h) { return if ps2_present { 100 } else { 1000 }; }
    if !group_active { return 100; }
    if !ps2_present { return 100; }
    if h & H_SCREEN_OFF != 0 { 50 } else { 10 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn c25_epp_segue_o_modo_e_a_tela() {
        assert_eq!(epp(encode(false, false, PROFILE_PERFORMANCE)), 0x40, "desempenho: o pedido antigo");
        assert_eq!(epp(encode(false, true, PROFILE_BALANCED)), 0x80);
        assert_eq!(epp(encode(false, true, PROFILE_SAVER)), 0xC0);
        assert_eq!(epp(encode(true, false, PROFILE_PERFORMANCE)), 0xFF, "tela apagada: economia máxima, qualquer modo");
        assert_eq!(epp(0), 0x80, "sem dica (boot): equilibrado");
        assert_eq!(profile(encode(true, true, PROFILE_SAVER)), PROFILE_SAVER);
        assert_eq!(encode(true, true, 3) & !H_VALID, 0);
    }

    #[test]
    fn c276_tela_em_uso_segura_a_frequencia_menos_na_economia_e_com_a_tela_apagada() {
        use fer_abi::energia::H_ACTIVE;
        let b = encode(false, true, PROFILE_BALANCED);
        assert!(!floor(b) && floor(b | H_ACTIVE));
        assert_eq!((epp(b), epp(b | H_ACTIVE)), (0x80, 0x40));
        assert!(!floor(encode(false, true, PROFILE_SAVER) | H_ACTIVE));
        assert_eq!(epp(encode(false, true, PROFILE_SAVER) | H_ACTIVE), 0xC0);
        assert!(!floor(encode(true, true, PROFILE_BALANCED) | H_ACTIVE));
        assert_eq!(epp(encode(true, true, PROFILE_BALANCED) | H_ACTIVE), 0xFF);
        assert_eq!(H_ACTIVE & !H_VALID, 0);
    }

    #[test]
    fn c25_acordadas_caem_na_mesma_grade_e_o_atraso_fica_abaixo_de_metade_do_sono() {
        let on = encode(false, true, PROFILE_BALANCED);
        let off = encode(true, true, PROFILE_BALANCED);
        // seis serviços com sonos de 20–25 ms começados em instantes espalhados: com a tela acesa, só múltiplos de 8
        let starts = [1000u64, 1003, 1007, 1011, 1013, 1017];
        let reqs = [20u64, 25, 20, 20, 25, 15];
        for (&n, &r) in starts.iter().zip(&reqs) {
            let w = coalesce(n, r, on, false);
            assert!(w >= n + r, "nunca acorda antes");
            assert!(w - (n + r) <= r / 2, "atraso {} para {} ms", w - (n + r), r);
            assert_eq!(w % pow2_floor(r / 2).min(GRID_ON_MS), 0);
        }
        // com a tela apagada, sonos longos (os serviços pedem 100–250 ms) caem em múltiplos de 32
        let ws: Vec<u64> = [(1000u64, 100u64), (1009, 250), (1021, 120), (1030, 200)].iter().map(|&(n, r)| coalesce(n, r, off, false)).collect();
        assert!(ws.iter().all(|w| w % 32 == 0), "{ws:?}");
        // interface, tempo real e sonos curtos não mudam
        assert_eq!(coalesce(1003, 25, on, true), 1028);
        assert_eq!(coalesce(1003, 5, off, false), 1008);
        assert_eq!(coalesce(1003, 7, off, false), 1010);
        assert_eq!(coalesce(u64::MAX - 3, 100, off, false), u64::MAX, "sem estouro");
    }

    #[test]
    fn c25_acordadas_por_segundo_caem_com_a_grade() {
        // simulação: seis serviços com os períodos da C24 por 10 s; conta os instantes distintos em que o processador acorda
        let per = [25u64, 20, 20, 20, 20, 15];
        let wakes = |h: u32| {
            let mut next: Vec<u64> = (0..per.len() as u64).map(|i| 1 + i * 3).collect();
            let mut at = std::collections::BTreeSet::new();
            loop {
                let (i, &t) = next.iter().enumerate().min_by_key(|x| x.1).unwrap();
                if t > 10_000 { break; }
                at.insert(t);
                next[i] = coalesce(t, per[i], h, false);
            }
            at.len()
        };
        let sem = { let mut s = 0; for p in per { s += 10_000 / p; } s as usize };
        let com = wakes(encode(false, true, PROFILE_BALANCED));
        std::eprintln!("acordadas em 10 s: {sem} sem a grade, {com} com ela (tela acesa)");
        assert!(com * 2 < sem, "com a grade {com} acordadas, sem ela {sem}");
    }

    #[test]
    fn c26_sono_profundo_prende_a_frequencia_e_alarga_a_grade() {
        let deep = encode(true, true, PROFILE_BALANCED) | H_DEEP_SLEEP;
        assert!(deep_sleep(deep) && cap_to_min(deep));
        assert!(!deep_sleep(H_DEEP_SLEEP), "sono profundo sem a tela apagada não vale");
        assert_eq!(epp(deep), 0xFF);
        // serviços dormindo ~1 s caem em múltiplos de 256 ms; o atraso continua abaixo de metade do sono
        for (n, r) in [(1003u64, 1000u64), (1100, 1000), (1250, 500), (1301, 1000)] {
            let w = coalesce(n, r, deep, false);
            assert_eq!(w % 256, 0, "{n}+{r} -> {w}");
            assert!(w >= n + r && w - (n + r) <= r / 2);
        }
        assert_eq!(bsp_period_ms(true, false, deep), 1000);
        assert_eq!(bsp_period_ms(true, true, deep), 100);
        assert_eq!(H_VALID & H_DEEP_SLEEP, H_DEEP_SLEEP);
    }

    #[test]
    fn c25_processador_0_so_confere_a_10_ms_com_teclado_ps2() {
        assert_eq!(bsp_period_ms(true, false, 0), 100, "Surface Go: sem 8042");
        assert_eq!(bsp_period_ms(true, true, 0), 10);
        assert_eq!(bsp_period_ms(true, true, H_SCREEN_OFF), 50);
        assert_eq!(bsp_period_ms(false, true, 0), 100);
    }
}
