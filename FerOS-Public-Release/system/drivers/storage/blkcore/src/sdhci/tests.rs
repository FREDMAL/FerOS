use super::sim::{EmmcCard, SdCard, SimSdhci};
use super::*;
use std::boxed::Box;

fn pattern(s: u64) -> [u8; 512] { let mut b = [0u8; 512]; for (i, x) in b.iter_mut().enumerate() { *x = (s as usize * 13 + i * 3) as u8; } b }
/// Controlador como o do QEMU (sdhci-pci 3.0, base 52 MHz, 3,3 V).
const QEMU_CAPS: u32 = 0x0578_34B4;
/// Como os de eMMC da Intel (3.0, base 200 MHz, so 1,8 V, 8 bits).
const INTEL_EMMC_CAPS: u32 = (1 << 26) | (1 << 18) | (200 << 8);

fn roundtrip(s: &mut Sdhci, hw: &mut SimSdhci, sectors: &[u64]) {
    for &n in sectors { s.write512(hw, n, &pattern(n)).unwrap(); }
    let mut b = [0u8; 512];
    for &n in sectors { s.read512(hw, n, &mut b).unwrap(); assert_eq!(b, pattern(n), "setor {n}"); }
}

#[test]
fn sd_card_on_a_qemu_like_controller() {
    let mut hw = SimSdhci::new(2, QEMU_CAPS, Some(Box::new(SdCard::new(131072))));
    let mut s = Sdhci::init(&mut hw).unwrap();
    assert_eq!((s.kind, s.sectors, s.bus_width, s.millivolts), (CardKind::Sdhc, 131072, 4, 3300));
    assert!(core::str::from_utf8(&s.model).unwrap().starts_with("SD SIM64"), "{:?}", core::str::from_utf8(&s.model));
    assert_eq!(s.clock_khz, 13_000, "25 MHz pedidos com base de 52: 52/(2*2) (26 passaria do limite)");
    roundtrip(&mut s, &mut hw, &[0, 1, 777, 131071]);
    let mut b = [0u8; 512];
    assert_eq!(s.read512(&mut hw, 131072, &mut b), Err(BlkError::Range));
}

#[test]
fn emmc_on_an_intel_like_controller_gets_4_bits_and_high_speed() {
    let mut hw = SimSdhci::new(2, INTEL_EMMC_CAPS, Some(Box::new(EmmcCard::new(250_000, true))));
    let mut s = Sdhci::init(&mut hw).unwrap();
    assert_eq!((s.kind, s.sectors, s.bus_width, s.millivolts), (CardKind::Emmc, 250_000, 4, 1800));
    assert_eq!(s.clock_khz, 50_000, "52 MHz pedidos: 200/(2*2) = 50 MHz");
    assert!(core::str::from_utf8(&s.model).unwrap().starts_with("eMMC SIMMC1"), "{:?}", core::str::from_utf8(&s.model));
    // tentou SD primeiro (CMD8, CMD55/ACMD41) e passou para o eMMC (CMD0, CMD1)
    let idx: std::vec::Vec<u8> = hw.commands.iter().map(|c| c.0).collect();
    assert!(idx.windows(2).any(|w| w == [0, 1]), "{idx:?}");
    roundtrip(&mut s, &mut hw, &[0, 2048, 249_999]);
}

#[test]
fn emmc_without_52mhz_stays_slow_and_old_hosts_use_power_of_two_dividers() {
    let caps = (1 << 24) | (48 << 8); // 2.0, 48 MHz, 3,3 V
    let mut hw = SimSdhci::new(1, caps, Some(Box::new(EmmcCard::new(65_536, false))));
    let mut s = Sdhci::init(&mut hw).unwrap();
    assert_eq!(s.clock_khz, 12_000, "20 MHz pedidos em 2.0: 48/4");
    assert_eq!(s.bus_width, 4);
    roundtrip(&mut s, &mut hw, &[3, 65_535]);
}

#[test]
fn identification_runs_at_400khz_or_less() {
    // o simulador nao responde a comando de identificacao acima de 400 kHz: se o driver errasse, nao inicializava
    let mut hw = SimSdhci::new(2, QEMU_CAPS, Some(Box::new(SdCard::new(4096))));
    Sdhci::init(&mut hw).unwrap();
    let mut hw = SimSdhci::new(2, INTEL_EMMC_CAPS, Some(Box::new(EmmcCard::new(4096, true))));
    Sdhci::init(&mut hw).unwrap();
}

#[test]
fn no_card_means_a_clean_timeout() {
    let mut hw = SimSdhci::new(2, QEMU_CAPS, None);
    assert!(matches!(Sdhci::init(&mut hw), Err(BlkError::Timeout(_))));
}

/// C22.8: um lote de 128 blocos é UM comando (CMD18/CMD25 + CMD12 automático), no eMMC e no SD.
#[test]
fn c228_varios_blocos_por_comando() {
    let cards: [Box<dyn super::sim::Card>; 2] = [Box::new(EmmcCard::new(65536, true)), Box::new(SdCard::new(131072))];
    for (k, card) in cards.into_iter().enumerate() {
        let caps = if k == 0 { INTEL_EMMC_CAPS } else { QEMU_CAPS };
        let mut hw = SimSdhci::new(2, caps, Some(card));
        let mut s = Sdhci::init(&mut hw).unwrap();
        let data: std::vec::Vec<u8> = (0..300 * 512).map(|i| (i * 7 + k) as u8).collect();
        let before = hw.commands.len();
        s.write_run(&mut hw, 1000, &data).unwrap();
        let mut back = std::vec![0u8; data.len()];
        s.read_run(&mut hw, 1000, &mut back).unwrap();
        assert!(back == data, "cartao {k}: dados iguais");
        let cmds: std::vec::Vec<u8> = hw.commands[before..].iter().map(|c| c.0).collect();
        // 300 blocos = 128 + 128 + 44 (gravar e ler), cada um com seu CMD12 automático
        assert_eq!(cmds.iter().filter(|&&c| c == 25).count(), 3, "cartao {k}: {cmds:?}");
        assert_eq!(cmds.iter().filter(|&&c| c == 18).count(), 3);
        assert_eq!(cmds.iter().filter(|&&c| c == 12).count(), 6);
        assert!(!cmds.contains(&17) && !cmds.contains(&24), "nada de um bloco por comando");
        // vizinhos intactos e bloco único ainda por CMD17/24
        let mut b = [0u8; 512];
        s.write512(&mut hw, 999, &pattern(999)).unwrap();
        s.read512(&mut hw, 999, &mut b).unwrap();
        assert_eq!(b, pattern(999));
        s.read512(&mut hw, 1000, &mut b).unwrap();
        assert_eq!(&b[..], &data[..512]);
    }
}

/// C22.8: controlador/cartão que recusa vários blocos: o driver volta para um bloco por comando, sem perder dados.
#[test]
fn c228_recusa_de_varios_blocos_volta_para_um_por_vez() {
    let mut hw = SimSdhci::new(2, INTEL_EMMC_CAPS, Some(Box::new(EmmcCard::new(65536, true))));
    let mut s = Sdhci::init(&mut hw).unwrap();
    hw.refuse_multi = true;
    let data: std::vec::Vec<u8> = (0..20 * 512).map(|i| (i * 3) as u8).collect();
    s.write_run(&mut hw, 50, &data).unwrap();
    assert!(!s.multi_ok, "desistiu do multi-bloco");
    let mut back = std::vec![0u8; data.len()];
    s.read_run(&mut hw, 50, &mut back).unwrap();
    assert!(back == data);
}
