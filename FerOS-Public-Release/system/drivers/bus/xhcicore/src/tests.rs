use crate::driver::*;
use crate::msc::*;
use crate::sim::*;
use crate::hw::Hw;
use std::vec::Vec;

fn setup() -> (SimXhci, Xhci) {
    let mut sim = SimXhci::new(256);
    let x = Xhci::init(&mut sim).expect("init");
    (sim, x)
}
fn setup64() -> (SimXhci, Xhci) {
    let mut sim = SimXhci::new(256);
    sim.csz = 64;
    let x = Xhci::init(&mut sim).expect("init");
    (sim, x)
}
fn storage_slots(ev: &[UsbEvent]) -> Vec<u8> { ev.iter().filter_map(|e| if let UsbEvent::Storage(s) = e { Some(*s) } else { None }).collect() }
fn pattern(n: usize, seed: u8) -> Vec<u8> { (0..n).map(|i| (i as u8).wrapping_mul(7).wrapping_add((i >> 8) as u8).wrapping_add(seed)).collect() }

#[test]
fn init_resets_hands_over_from_the_bios_powers_ports_and_runs_a_noop() {
    let mut sim = SimXhci::new(256);
    let x = Xhci::init(&mut sim).unwrap();
    assert!(x.log.iter().any(|l| l.contains("BIOS")), "{:?}", x.log);
    assert!(x.log.iter().any(|l| l.contains("NoOp")));
    assert_eq!(x.max_ports, 4);
    for p in 1..=4 { assert!(sim.portsc(p) & (1 << 9) != 0, "porta {} sem energia", p); }
    assert!(sim.cmds.contains(&23));
    assert!(x.log.iter().any(|l| l.contains("USB 3.x nas portas 3..4")), "{:?}", x.log);
}

#[test]
fn a_usb2_pendrive_on_a_root_port_is_reset_addressed_and_becomes_storage() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::msc(3, 4096, 512));
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [1], "{:?} {:?}", ev, x.log);
    let d = x.dev(1).unwrap();
    assert_eq!((d.vid, d.pid, d.speed), (0x0781, 0x5581, 3));
    let st = d.storage.unwrap();
    assert_eq!((st.in_dci, st.out_dci), (3, 4)); // EP1 IN = DCI 3, EP2 OUT = DCI 4
    assert!(sim.portsc(1) & 2 != 0, "o driver nunca escreve PED=1 (isso desabilitaria a porta)");
    assert!(sim.cmds.starts_with(&[23, 9, 11, 12]), "ordem dos comandos: {:?}", sim.cmds);
}

#[test]
fn a_full_speed_device_gets_its_real_ep0_packet_size_through_evaluate_context() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(1, 1024, 512);
    n.mps0 = 64;
    sim.attach(2, n);
    x.poll(&mut sim);
    assert!(sim.cmds.contains(&13), "Evaluate Context nao foi usado: {:?}", sim.cmds);
    assert_eq!(sim.slot_info(1).1, 64);
    assert!(x.dev(1).unwrap().storage.is_some());
}

#[test]
fn a_superspeed_pendrive_on_a_usb3_port_needs_no_reset_and_uses_2_to_the_n_packet_size() {
    let (mut sim, mut x) = setup();
    sim.attach(3, Node::msc(4, 4096, 512));
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [1], "{:?}", x.log);
    assert_eq!(x.dev(1).unwrap().speed, 4);
    assert_eq!(sim.slot_info(1).1, 512);
}

#[test]
fn context_size_64_works_too() {
    let (mut sim, mut x) = setup64();
    sim.attach(1, Node::msc(3, 2048, 512));
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [1], "{:?}", x.log);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 8, &mut out).unwrap();
    assert_eq!(out.len(), 4096);
}

#[test]
fn msc_reads_and_writes_across_64_kib_chunks_with_the_right_data() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 4096, 512);
    let img = pattern(4096 * 512, 5);
    n.msc_mut().unwrap().image = img.clone();
    sim.attach(1, n);
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    assert_eq!((m.block_size, m.blocks), (512, 4096));
    assert_eq!(m.vendor, "SimCorp");
    assert_eq!(m.product, "Flash Disk 3000");
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 10, 300, &mut out).unwrap(); // 150 KiB: 3 pedacos
    assert_eq!(out, img[10 * 512..310 * 512]);
    let new = pattern(260 * 512, 99);
    m.write(&mut x, &mut sim, 1000, &new).unwrap();
    assert_eq!(&sim.node(1).msc_mut().unwrap().image[1000 * 512..1260 * 512], &new[..]);
    assert_eq!(&sim.node(1).msc_mut().unwrap().image[..1000 * 512], &img[..1000 * 512], "so os setores pedidos mudaram");
    assert_eq!(&sim.node(1).msc_mut().unwrap().image[1260 * 512..], &img[1260 * 512..]);
    let mut out = Vec::new();
    assert!(matches!(m.read(&mut x, &mut sim, 4090, 10, &mut out), Err(MscError::Bad(_))));
}

#[test]
fn msc_handles_4k_blocks_a_slow_start_and_write_protection() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 512, 4096);
    n.msc_mut().unwrap().not_ready_for = 3;
    n.msc_mut().unwrap().write_protected = true;
    sim.attach(1, n);
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    assert_eq!(m.block_size, 4096);
    assert!(m.log.iter().any(|l| l.contains("TEST UNIT READY")), "{:?}", m.log);
    assert_eq!(m.write(&mut x, &mut sim, 0, &[1u8; 4096]), Err(MscError::ReadOnlyMedia));
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 20, &mut out).unwrap();
    assert_eq!(out.len(), 20 * 4096, "leitura em pedacos de 16 blocos de 4 KiB");
}

#[test]
fn a_drive_that_never_becomes_ready_is_reported_as_no_media() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 64, 512);
    n.msc_mut().unwrap().not_ready_for = 100;
    sim.attach(1, n);
    x.poll(&mut sim);
    assert_eq!(Msc::open(&mut x, &mut sim, 1).err(), Some(MscError::NoMedia));
}

#[test]
fn a_dead_drive_times_out_instead_of_hanging() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::msc(3, 64, 512));
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    sim.node(1).msc_mut().unwrap().dead = true;
    let t0 = sim.t;
    let mut out = Vec::new();
    assert!(matches!(m.read(&mut x, &mut sim, 0, 1, &mut out), Err(MscError::Usb(Error::Timeout(_)))));
    assert!(sim.t - t0 < 20_000, "o tempo limite precisa ser finito e curto");
}

#[test]
fn a_drive_that_hangs_on_big_reads_recovers_with_smaller_ones_and_the_data_is_right() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 512, 512);
    let img = pattern(512 * 512, 11);
    n.msc_mut().unwrap().image = img.clone();
    sim.attach(1, n);
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    sim.node(1).msc_mut().unwrap().hang_over = 8192;
    let t0 = sim.t;
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 3, 200, &mut out).unwrap();
    assert_eq!(out, img[3 * 512..203 * 512]);
    assert!(m.max_blocks_per_io() <= 16, "passou a ler em pedaços de até 8 KiB");
    let mut out = Vec::new();
    let t1 = sim.t;
    m.read(&mut x, &mut sim, 100, 100, &mut out).unwrap();
    assert_eq!(out, img[100 * 512..200 * 512]);
    assert!(sim.t - t1 < 1000, "depois de aprender o limite não espera mais tempo limite nenhum");
    assert!(sim.t - t0 < 30_000);
}

#[test]
fn a_usb2_hub_with_a_pendrive_uses_the_route_string_and_a_hub_slot_context() {
    let (mut sim, mut x) = setup();
    let mut hub = Node::hub(3, 4);
    hub.plug(2, Node::msc(3, 1024, 512));
    sim.attach(1, hub);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [2], "{:?} {:?}", ev, x.log);
    assert!(x.dev(1).unwrap().is_hub && x.dev(1).unwrap().hub_ports == 4);
    let (route, _, _) = sim.slot_info(2);
    assert_eq!(route, 2, "rota = porta 2 do hub no tier 1");
    assert_eq!(x.dev(2).unwrap().parent, Some((1, 2)));
    assert!(sim.node(1).configured);
    let mut m = Msc::open(&mut x, &mut sim, 2).unwrap();
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 4, &mut out).unwrap();
}

#[test]
fn full_speed_device_behind_a_high_speed_hub_gets_the_transaction_translator() {
    let (mut sim, mut x) = setup();
    let mut hub = Node::hub(3, 4);
    hub.plug(3, Node::msc(1, 256, 512));
    sim.attach(2, hub);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [2], "{:?}", x.log);
    assert_eq!(sim.slot_info(2).2, (1, 3), "TT = (slot do hub, porta)");
}

#[test]
fn two_hubs_in_cascade_build_a_two_nibble_route() {
    let (mut sim, mut x) = setup();
    let mut hub2 = Node::hub(3, 4);
    hub2.plug(3, Node::msc(3, 512, 512));
    let mut hub1 = Node::hub(3, 4);
    hub1.plug(2, hub2);
    sim.attach(1, hub1);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [3], "{:?}", x.log);
    assert_eq!(sim.slot_info(3).0, 0x32);
    assert_eq!(x.dev(3).unwrap().root_port, 1);
}

#[test]
fn a_superspeed_hub_gets_its_depth_and_a_superspeed_child() {
    let (mut sim, mut x) = setup();
    let mut hub = Node::hub(4, 4);
    hub.plug(4, Node::msc(4, 1024, 512));
    sim.attach(3, hub);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [2], "{:?}", x.log);
    assert_eq!(x.dev(2).unwrap().speed, 4);
    assert_eq!(sim.slot_info(2).0, 4);
    if let Class::Hub { depth_set, depth, .. } = &sim.node(3).class { assert!(*depth_set && *depth == 0); } else { panic!() }
}

#[test]
fn unplugging_removes_the_device_and_frees_everything() {
    let (mut sim, mut x) = setup();
    let base = x.used_pages();
    for round in 0..6 {
        sim.attach(1, Node::msc(3, 64, 512));
        let ev = x.poll(&mut sim);
        assert_eq!(storage_slots(&ev), [1], "rodada {}: {:?}", round, x.log);
        assert!(x.used_pages() > base);
        sim.detach(1);
        let ev = x.poll(&mut sim);
        assert!(ev.contains(&UsbEvent::Removed(1)), "{:?}", ev);
        assert_eq!(sim.slot_count(), 0, "Disable Slot");
        assert_eq!(x.used_pages(), base, "vazou paginas de DMA na rodada {}", round);
    }
}

#[test]
fn unplugging_a_hub_removes_its_children_first_and_a_child_alone_leaves_the_hub() {
    let (mut sim, mut x) = setup();
    let mut hub = Node::hub(3, 4);
    hub.plug(1, Node::msc(3, 64, 512));
    hub.plug(2, Node::msc(3, 64, 512));
    sim.attach(1, hub);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev).len(), 2, "{:?}", x.log);
    let (s1, s2) = (storage_slots(&ev)[0], storage_slots(&ev)[1]);
    // tira so o pendrive da porta 1 do hub
    if let Class::Hub { .. } = &sim.node(1).class { sim.node(1).unplug(1); }
    sim.t += 1000;
    let ev = x.poll(&mut sim);
    assert_eq!(ev, [UsbEvent::Removed(s1)], "{:?}", x.log);
    assert!(x.dev(1).is_some() && x.dev(s2).is_some());
    // tira o hub inteiro
    sim.detach(1);
    let ev = x.poll(&mut sim);
    assert_eq!(ev, [UsbEvent::Removed(s2), UsbEvent::Removed(1)], "filhos antes do hub");
    assert_eq!(sim.slot_count(), 0);
}

#[test]
fn hot_plugging_into_a_hub_port_after_the_start_is_noticed_by_polling() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::hub(3, 4));
    x.poll(&mut sim);
    assert_eq!(x.devs.len(), 1);
    sim.node(1).plug(3, Node::msc(3, 64, 512));
    sim.t += 1000;
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [2], "{:?}", x.log);
}

#[test]
fn a_broken_device_is_cleaned_up_not_retried_forever_and_the_port_recovers() {
    let (mut sim, mut x) = setup();
    let base = x.used_pages();
    let mut bad = Node::msc(3, 64, 512);
    bad.broken = true;
    sim.attach(1, bad);
    let ev = x.poll(&mut sim);
    assert!(ev.is_empty(), "{:?}", ev);
    assert_eq!(sim.slot_count(), 0, "slot liberado");
    assert_eq!(x.used_pages(), base, "paginas devolvidas");
    let n = sim.cmds.len();
    x.poll(&mut sim);
    assert_eq!(sim.cmds.len(), n, "nao tenta de novo enquanto o mesmo dispositivo continua la");
    sim.detach(1);
    x.poll(&mut sim);
    sim.attach(1, Node::msc(3, 64, 512));
    assert_eq!(storage_slots(&x.poll(&mut sim)), [1]);
}

#[test]
fn non_storage_devices_are_listed_but_left_unconfigured() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::generic(3));
    let ev = x.poll(&mut sim);
    assert_eq!(ev, [UsbEvent::Added(1)]);
    assert!(x.dev(1).unwrap().storage.is_none());
    assert_eq!(sim.node(1).cfg_calls, 0, "so hubs e pendrives recebem SET_CONFIGURATION");
    assert!(x.log.iter().any(|l| l.contains("03/01/01")), "{:?}", x.log);
}

#[test]
fn init_fails_cleanly_when_the_register_window_is_dead() {
    struct Dead;
    impl crate::hw::Hw for Dead {
        fn rd(&mut self, _: usize, _: u8) -> u32 { 0xFFFF_FFFF }
        fn wr(&mut self, _: usize, _: u8, _: u32) {}
        fn sleep_ms(&mut self, _: u32) {}
        fn now_ms(&mut self) -> u64 { 0 }
        fn dma_phys(&self) -> u64 { 0 }
        fn dma_len(&self) -> usize { 0 }
        fn dma_read(&self, _: usize, _: &mut [u8]) {}
        fn dma_write(&mut self, _: usize, _: &[u8]) {}
    }
    assert!(matches!(Xhci::init(&mut Dead), Err(Error::Bad(m)) if m.contains("0xFFFFFFFF")));
}

#[test]
fn a_controller_that_asks_for_34_scratchpad_pages_like_the_surface_go_works() {
    let mut sim = SimXhci::new(256);
    sim.scratch = 34;
    let mut x = Xhci::init(&mut sim).expect("init com 34 paginas de scratchpad");
    assert!(x.log.iter().any(|l| l.contains("34 paginas de scratchpad")));
    sim.attach(1, Node::hub(3, 4));
    sim.node(1).plug(1, Node::msc(3, 64, 512));
    sim.node(1).plug(2, Node::msc(3, 64, 512));
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev).len(), 2, "{:?}", x.log);
}

#[test]
fn a_controller_asking_for_more_scratchpad_than_the_dma_region_holds_fails_with_a_clear_message() {
    let mut sim = SimXhci::new(256);
    sim.scratch = 130;
    assert!(matches!(Xhci::init(&mut sim), Err(Error::Bad(m)) if m.contains("scratchpad")));
}

#[test]
fn after_a_timeout_the_stale_request_is_discarded_and_the_drive_keeps_working() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::msc(3, 256, 512));
    x.poll(&mut sim);
    let img = pattern(256 * 512, 3);
    sim.node(1).msc_mut().unwrap().image.copy_from_slice(&img);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    sim.node(1).msc_mut().unwrap().dead = true;
    let mut out = Vec::new();
    assert!(matches!(m.read(&mut x, &mut sim, 0, 4, &mut out), Err(MscError::Usb(Error::Timeout(_)))));
    // o pendrive "acorda": a leitura seguinte precisa devolver os dados certos, nao sobras do pedido que expirou
    sim.node(1).msc_mut().unwrap().dead = false;
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 8, 4, &mut out).expect("a unidade volta a responder");
    assert_eq!(out, &img[8 * 512..12 * 512]);
    // o endpoint 0 tambem continua utilizavel
    assert!(x.control(&mut sim, 1, 0x80, 6, 0x0100, 0, 18, None).is_ok());
}

#[test]
fn a_control_timeout_does_not_jam_endpoint_zero_for_later_requests() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::msc(3, 64, 512));
    x.poll(&mut sim);
    sim.node(1).broken = true; // nao responde a controle (STALL) mas o endpoint continua de pe
    assert!(x.control(&mut sim, 1, 0x80, 6, 0x0100, 0, 18, None).is_err());
    sim.node(1).broken = false;
    assert_eq!(x.control(&mut sim, 1, 0x80, 6, 0x0100, 0, 18, None).unwrap().len(), 18);
}

#[test]
fn a_port_that_failed_to_enumerate_is_retried_a_few_times_and_then_left_alone() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 64, 512);
    n.broken = true;
    sim.attach(1, n);
    let ev = x.poll(&mut sim);
    assert!(storage_slots(&ev).is_empty());
    assert!(x.log.iter().any(|l| l.contains("vai tentar de novo")), "{:?}", x.log);
    // o dispositivo se recupera (hub/pendrive terminando de acordar): a proxima tentativa, 1,5 s depois, funciona
    sim.node(1).broken = false;
    let mut found = false;
    for _ in 0..20 { Hw::sleep_ms(&mut sim, 400); if !storage_slots(&x.poll(&mut sim)).is_empty() { found = true; break; } }
    assert!(found, "tentativa automatica nao achou o pendrive: {:?}", x.log);
}

#[test]
fn a_permanently_broken_port_stops_after_three_attempts() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 64, 512);
    n.broken = true;
    sim.attach(1, n);
    for _ in 0..40 { Hw::sleep_ms(&mut sim, 500); x.poll(&mut sim); }
    let tries = x.log.iter().filter(|l| l.contains("enumeracao falhou")).count();
    assert_eq!(tries, 3, "{:?}", x.log);
}

#[test]
fn eject_syncs_the_cache_releases_the_media_and_stops_the_unit() {
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::msc(3, 256, 512));
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    m.eject(&mut x, &mut sim).unwrap();
    let d = sim.node(1).msc_mut().unwrap();
    let log = d.log.clone();
    let pos = |op: u8| log.iter().rposition(|&o| o == op).unwrap_or_else(|| panic!("faltou o comando {op:#04x}: {log:?}"));
    assert!(pos(0x35) < pos(0x1E) && pos(0x1E) < pos(0x1B), "ordem: sincronizar, liberar, parar ({log:?})");
    assert!(d.ejected, "START STOP UNIT com LoEj chegou ao pendrive");
}

#[test]
fn eject_accepts_drives_without_cache_or_tray_but_reports_a_dead_one() {
    // pendrive que responde "não suportado" aos três comandos: ejetar dá certo mesmo assim
    let (mut sim, mut x) = setup();
    sim.attach(1, Node::msc(3, 256, 512));
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    sim.node(1).msc_mut().unwrap().no_eject_cmds = true;
    m.eject(&mut x, &mut sim).unwrap();
    assert!(m.log.iter().any(|l| l.contains("não suportado")), "{:?}", m.log);
    // pendrive que parou de responder: o erro aparece (os dados podem não ter sido gravados)
    sim.node(1).msc_mut().unwrap().dead = true;
    assert!(m.eject(&mut x, &mut sim).is_err());
}

#[test]
fn the_read_size_grows_back_after_a_hiccup_once_reads_keep_working() {
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 4096, 512);
    n.msc_mut().unwrap().image = pattern(4096 * 512, 5);
    sim.attach(1, n);
    x.poll(&mut sim);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    assert_eq!(m.max_blocks_per_io(), 64, "começa em 32 KiB");
    sim.node(1).msc_mut().unwrap().hang_over = 8192;
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 64, &mut out).unwrap();
    assert!(m.max_blocks_per_io() <= 16);
    // o pendrive volta ao normal: depois de muitas leituras boas, volta a ler em pedaços maiores
    sim.node(1).msc_mut().unwrap().hang_over = 0;
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 64, 4000, &mut out).unwrap();
    assert_eq!(m.max_blocks_per_io(), 64, "voltou a 32 KiB");
}

#[test]
fn a_slow_drive_is_waited_for_when_the_caller_can_wait_instead_of_cancelled_and_reset() {
    // visto no aparelho: o pendrive fica mudo por vários segundos no meio da cópia. Com tempo limite de 2,5 s o driver cancelava e resetava (recomeçando
    // o trabalho do pendrive); numa tarefa em segundo plano (`patient`) ele espera e a leitura termina na primeira tentativa.
    let img = pattern(512 * 512, 3);
    let mk = || {
        let (mut sim, mut x) = setup();
        let mut n = Node::msc(3, 512, 512);
        n.msc_mut().unwrap().image = img.clone();
        sim.attach(1, n);
        x.poll(&mut sim);
        let m = Msc::open(&mut x, &mut sim, 1).unwrap();
        (sim, x, m)
    };
    let (mut sim, mut x, mut m) = mk();
    sim.patient = true;
    sim.node(1).msc_mut().unwrap().slow_ms = 6000;
    let t0 = sim.t;
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 64, &mut out).unwrap();
    assert_eq!(out, img[..64 * 512]);
    assert!(sim.t - t0 >= 6000, "esperou o pendrive ({} ms)", sim.t - t0);
    assert!(!m.log.iter().any(|l| l.contains("estourou o tempo")), "sem cancelar nem reduzir o tamanho: {:?}", m.log);
    assert_eq!(m.max_blocks_per_io(), 64);
    // sem paciência (laço da tela): o mesmo pendrive estoura o tempo e o driver reduz a leitura
    let (mut sim, mut x, mut m) = mk();
    sim.node(1).msc_mut().unwrap().slow_ms = 6000;
    let mut out = Vec::new();
    let _ = m.read(&mut x, &mut sim, 0, 64, &mut out);
    assert!(m.log.iter().any(|l| l.contains("estourou o tempo")), "{:?}", m.log);
}

#[test]
fn a_dead_drive_comes_back_after_a_full_device_reset_on_a_root_port() {
    // visto no aparelho: o pendrive fica mudo por mais de 15 s no meio da cópia; só um reset da porta com nova enumeração o traz de volta
    let img = pattern(512 * 512, 5);
    let (mut sim, mut x) = setup();
    let mut n = Node::msc(3, 512, 512);
    n.msc_mut().unwrap().image = img.clone();
    sim.attach(1, n);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [1]);
    let mut m = Msc::open(&mut x, &mut sim, 1).unwrap();
    sim.node(1).msc_mut().unwrap().dead = true;
    let mut out = Vec::new();
    assert!(m.read(&mut x, &mut sim, 0, 8, &mut out).is_err());
    x.reset_device(&mut sim, 1).unwrap();
    assert!(x.dev(1).is_none(), "o slot antigo foi derrubado");
    let ev = x.poll(&mut sim);
    assert!(ev.contains(&UsbEvent::Removed(1)), "{:?}", ev);
    let s = storage_slots(&ev);
    assert_eq!(s.len(), 1, "enumerou de novo: {:?} {:?}", ev, x.log);
    let mut m = Msc::open(&mut x, &mut sim, s[0]).unwrap();
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 64, &mut out).unwrap();
    assert_eq!(out, img[..64 * 512]);
    assert!(x.log.iter().any(|l| l.contains("parou de responder")));
}

#[test]
fn a_dead_drive_behind_a_hub_comes_back_after_a_full_device_reset() {
    let img = pattern(512 * 512, 9);
    let (mut sim, mut x) = setup();
    let mut hub = Node::hub(3, 4);
    let mut n = Node::msc(3, 512, 512);
    n.msc_mut().unwrap().image = img.clone();
    hub.plug(2, n);
    sim.attach(1, hub);
    let ev = x.poll(&mut sim);
    assert_eq!(storage_slots(&ev), [2], "{:?}", x.log);
    let mut m = Msc::open(&mut x, &mut sim, 2).unwrap();
    if let Class::Hub { .. } = &sim.node(1).class { sim.node(1).children[1].as_mut().unwrap().msc_mut().unwrap().dead = true; }
    let mut out = Vec::new();
    assert!(m.read(&mut x, &mut sim, 0, 8, &mut out).is_err());
    x.reset_device(&mut sim, 2).unwrap();
    assert!(x.dev(1).is_some_and(|d| d.is_hub), "o hub continua");
    sim.t += 1000;
    let mut s = Vec::new();
    for _ in 0..8 { let ev = x.poll(&mut sim); s.extend(storage_slots(&ev)); sim.t += 300; if !s.is_empty() { break; } }
    assert_eq!(s.len(), 1, "{:?}", x.log);
    let mut m = Msc::open(&mut x, &mut sim, s[0]).unwrap();
    let mut out = Vec::new();
    m.read(&mut x, &mut sim, 0, 64, &mut out).unwrap();
    assert_eq!(out, img[..64 * 512]);
}
