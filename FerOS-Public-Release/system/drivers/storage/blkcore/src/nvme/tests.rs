use super::sim::SimNvme;
use super::*;

fn pattern(s: u64) -> [u8; 512] { let mut b = [0u8; 512]; for (i, x) in b.iter_mut().enumerate() { *x = (s as usize * 7 + i) as u8; } b }

#[test]
fn init_identifies_the_ssd_and_reads_back_what_it_wrote() {
    let mut hw = SimNvme::new(4096, 9);
    let mut n = Nvme::init(&mut hw).unwrap();
    assert_eq!(n.sectors(), 4096);
    assert!(core::str::from_utf8(&n.model).unwrap().starts_with("KBG30ZPZ128G"));
    assert_eq!((n.nsid, n.lba_shift, n.vwc), (1, 9, true));
    assert_eq!(hw.intms, 0xFFFF_FFFF, "sem interrupcao");
    for s in [0u64, 1, 2047, 4095] { n.write512(&mut hw, s, &pattern(s), false).unwrap(); }
    let mut b = [0u8; 512];
    for s in [0u64, 1, 2047, 4095] { n.read512(&mut hw, s, &mut b).unwrap(); assert_eq!(b, pattern(s)); }
    assert_eq!(&hw.disk[2047 * 512..2048 * 512], &pattern(2047)[..]);
    assert_eq!(hw.flushes, 0);
    n.write512(&mut hw, 5, &pattern(5), true).unwrap();
    assert_eq!(hw.flushes, 1, "gravacao com flush esvazia o cache");
    assert_eq!(n.read512(&mut hw, 4096, &mut b), Err(BlkError::Range));
}

#[test]
fn many_commands_wrap_the_queues_and_flip_the_phase() {
    let mut hw = SimNvme::new(1024, 9);
    let mut n = Nvme::init(&mut hw).unwrap();
    // 64 entradas por fila: 300 comandos dao varias voltas (fase troca a cada volta)
    for i in 0..150u64 { n.write512(&mut hw, i % 1024, &pattern(i), false).unwrap(); }
    let mut b = [0u8; 512];
    for i in 0..150u64 { n.read512(&mut hw, i % 1024, &mut b).unwrap(); assert_eq!(b, pattern(i)); }
}

#[test]
fn namespaces_formatted_with_4k_blocks_do_read_modify_write() {
    let mut hw = SimNvme::new(512, 12);
    let mut n = Nvme::init(&mut hw).unwrap();
    assert_eq!((n.lba_shift, n.sectors()), (12, 4096));
    n.write512(&mut hw, 9, &pattern(9), false).unwrap();   // bloco 1, pedaco 1
    n.write512(&mut hw, 10, &pattern(10), false).unwrap(); // mesmo bloco, pedaco 2: o 9 continua la
    let mut b = [0u8; 512];
    n.read512(&mut hw, 9, &mut b).unwrap(); assert_eq!(b, pattern(9));
    n.read512(&mut hw, 10, &mut b).unwrap(); assert_eq!(b, pattern(10));
    n.read512(&mut hw, 8, &mut b).unwrap(); assert_eq!(b, [0u8; 512]);
    assert_eq!(&hw.disk[4096 + 512..4096 + 1024], &pattern(9)[..]);
}

#[test]
fn controller_left_enabled_by_the_firmware_is_reset_first() {
    let mut hw = SimNvme::new(64, 9);
    hw.firmware_left_enabled = true;
    Nvme::init(&mut hw).unwrap();
    assert_eq!(hw.log.first(), Some(&"o driver desligou o que o firmware deixou ligado"));
}

#[test]
fn a_controller_that_never_gets_ready_times_out_instead_of_hanging() {
    let mut hw = SimNvme::new(64, 9);
    hw.never_ready = true;
    assert!(matches!(Nvme::init(&mut hw), Err(BlkError::Timeout("CSTS.RDY=1"))));
}

#[test]
fn no_write_cache_means_flush_is_free_and_doorbell_stride_is_honoured() {
    let mut hw = SimNvme::new(64, 9);
    hw.vwc = false;
    hw.dstrd = 2; // campainhas a cada 16 bytes
    let mut n = Nvme::init(&mut hw).unwrap();
    n.write512(&mut hw, 1, &pattern(1), true).unwrap();
    assert_eq!(hw.flushes, 0);
    let mut b = [0u8; 512];
    n.read512(&mut hw, 1, &mut b).unwrap();
    assert_eq!(b, pattern(1));
}

/// C22.8: um lote de 128 setores (64 KiB) é UM comando (lista de PRPs), com blocos de 512 B e de 4 KiB, alinhado ou não.
#[test]
fn c228_lote_de_64k_e_um_comando_so() {
    for lbads in [9u32, 12] {
        let mut hw = SimNvme::new(if lbads == 9 { 8192 } else { 1024 }, lbads);
        hw.mdts = 0;
        let mut n = Nvme::init(&mut hw).unwrap();
        for start in [0u64, 8, 3, 1001] {
            let data: std::vec::Vec<u8> = (0..128 * 512).map(|i| (i as u64 * 31 + start) as u8).collect();
            let c0 = n.cmds;
            n.write_run(&mut hw, start, &data, true).unwrap();
            let aligned = lbads == 9 || start % 8 == 0;
            assert_eq!(n.cmds - c0, if aligned { 1 } else { 2 }, "lbads {lbads} inicio {start}: um comando (+1 leitura se desalinhado)");
            assert_eq!(hw.flushes as u64 >= 1, true);
            let mut back = std::vec![0u8; data.len()];
            let c1 = n.cmds;
            n.read_run(&mut hw, start, &mut back).unwrap();
            assert_eq!(n.cmds - c1, 1, "leitura de 64 KiB num comando");
            assert!(back == data, "lbads {lbads} inicio {start}: dados iguais");
            assert_eq!(&hw.disk[start as usize * 512..start as usize * 512 + data.len()], &data[..]);
        }
        // vizinhos de um lote desalinhado continuam intactos
        let mut b = [0u8; 512];
        n.write512(&mut hw, 2000, &pattern(2000), false).unwrap();
        n.write_run(&mut hw, 2001, &[0xEE; 512 * 5], false).unwrap();
        n.read512(&mut hw, 2000, &mut b).unwrap();
        assert_eq!(b, pattern(2000));
        assert!(hw.max_seen >= 64 * 1024);
    }
}

/// C22.8: o MDTS do controlador corta o lote em comandos menores (aqui 2^1 * 4 KiB = 8 KiB).
#[test]
fn c228_mdts_pequeno_divide_o_lote() {
    let mut hw = SimNvme::new(4096, 9);
    hw.mdts = 1;
    let mut n = Nvme::init(&mut hw).unwrap();
    assert_eq!(n.max_xfer, 8192);
    let data: std::vec::Vec<u8> = (0..64 * 512).map(|i| i as u8).collect();
    let c0 = n.cmds;
    n.write_run(&mut hw, 100, &data, false).unwrap();
    assert_eq!(n.cmds - c0, 4, "32 KiB em comandos de 8 KiB");
    let mut back = std::vec![0u8; data.len()];
    n.read_run(&mut hw, 100, &mut back).unwrap();
    assert!(back == data);
    assert!(hw.max_seen <= 8192);
}
