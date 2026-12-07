use crate::hidc::{self, State};
use crate::ish::*;
use crate::orient::*;
use crate::sensor::*;
use crate::sim::{self, Fake};

/// Roda o driver contra o firmware simulado de `from` a `to` ms, de 5 em 5 ms.
fn run(ish: &mut Ish, f: &mut Fake, from: u64, to: u64) {
    let mut t = from;
    while t <= to { f.advance(t); ish.poll(f, t); t += 5; }
}
fn dump(ish: &Ish) -> alloc::string::String { ish.log.join("\n") }

#[test]
fn doorbells_and_headers_match_the_linux_encoding() {
    // IPC_BUILD_HEADER(8, ISHTP, 1) e IPC_BUILD_MNG_MSG(RESET_NOTIFY_ACK, 4)
    assert_eq!(drbl(8, PROTO_ISHTP), 0x8000_0408);
    assert_eq!(drbl_mng(MNG_RESET_NOTIFY_ACK, 4), 0x8004_0C04);
    // cabeçalho ISHTP: fw 5, host 1, 124 bytes, última parte
    assert_eq!(ishtp_hdr(5, 1, 124, true), 0x807C_0105);
    assert_eq!(guid_str(&HID_GUID), "33AECD58-B679-4E54-9BD9-A04D34F0C226");
}

#[test]
fn the_whole_stack_starts_the_firmware_finds_the_accelerometer_turns_it_on_and_reads_gravity() {
    let (mut ish, mut f) = (Ish::new(), Fake::new());
    run(&mut ish, &mut f, 0, 3000);
    assert!(f.violations.is_empty(), "{:?}\n{}", f.violations, dump(&ish));
    assert_eq!(f.got_ack_id, Some(sim::RESET_ID), "respondeu o reset com o número do firmware");
    assert_eq!(f.host_comm & HOSTCOMM_READY, HOSTCOMM_READY);
    assert_eq!(ish.phase, Phase::Running, "{}", dump(&ish));
    assert_eq!(ish.clients().len(), 2);
    assert_eq!(ish.hid.devices.len(), 2, "luz e acelerômetro");
    assert_eq!(ish.hid.accel_dev, Some(sim::DEV_ACCEL), "pulou o sensor de luz");
    assert!(sim::accel_desc().len() + hidc::HDR > FRAG_MAX, "o descritor veio em partes");
    assert_eq!(ish.hid.descs, [(sim::DEV_LIGHT, sim::light_desc().len()), (sim::DEV_ACCEL, sim::accel_desc().len())]);
    // propriedade: ligado (D0 = 1), todos os eventos (1), 100 ms; a sensibilidade que estava lá continua
    assert_eq!(f.sets, 1);
    assert_eq!(f.feature, [1, 1, 1, 100, 0, 0, 0, 100, 0], "{}", dump(&ish));
    assert_eq!(ish.hid.state, State::Running);
    assert!(ish.hid.samples >= 10, "{} relatórios", ish.hid.samples);
    let s = ish.hid.sample.unwrap();
    assert!((s.x).abs() < 1e-3 && (s.y + 1.0).abs() < 1e-3 && s.z.abs() < 1e-3, "{s:?}");
    assert!(!ish.hid.polling, "o firmware publica sozinho: sem pedir relatório");
    // créditos: cada mensagem do firmware consumida devolve um crédito
    assert!(ish.stats.credits_out as u32 >= ish.hid.samples);
    // girou o tablet: a gravidade nova chega
    f.gravity = (1.0, 0.0, -0.1);
    run(&mut ish, &mut f, 3005, 3400);
    let s = ish.hid.sample.unwrap();
    assert!((s.x - 1.0).abs() < 1e-3 && s.y.abs() < 1e-3 && (s.z + 0.1).abs() < 1e-3, "{s:?}");
    assert!(f.violations.is_empty(), "{:?}", f.violations);
}

#[test]
fn if_the_firmware_does_not_announce_a_reset_the_host_asks_for_one() {
    let (mut ish, mut f) = (Ish::new(), Fake::new());
    f.fw_initiates_reset = false;
    run(&mut ish, &mut f, 0, 9000);
    assert_eq!(ish.phase, Phase::WaitReset, "espera 10 s pelo aviso do firmware");
    run(&mut ish, &mut f, 9005, 14000);
    assert_eq!(ish.phase, Phase::Running, "{}", dump(&ish));
    assert!(ish.hid.samples > 0);
    assert!(f.violations.is_empty(), "{:?}", f.violations);
}

#[test]
fn a_firmware_that_only_answers_requests_is_polled() {
    let (mut ish, mut f) = (Ish::new(), Fake::new());
    f.publish = false;
    run(&mut ish, &mut f, 0, 5000);
    assert!(ish.hid.polling, "{}", dump(&ish));
    assert!(f.polls >= 8 && ish.hid.samples >= 8, "pedidos {} relatórios {}", f.polls, ish.hid.samples);
    assert!(f.violations.is_empty(), "{:?}", f.violations);
}

#[test]
fn a_firmware_reset_in_the_middle_reconnects_and_turns_the_sensor_on_again() {
    let (mut ish, mut f) = (Ish::new(), Fake::new());
    run(&mut ish, &mut f, 0, 2000);
    assert_eq!(ish.phase, Phase::Running);
    f.feature = alloc::vec![1, 5, 0, 0, 0, 0, 0, 100, 0]; // o reset desliga o sensor
    f.fw_reset();
    run(&mut ish, &mut f, 2005, 5000);
    assert_eq!(ish.stats.resets, 2);
    assert_eq!(ish.phase, Phase::Running, "{}", dump(&ish));
    assert_eq!(f.sets, 2, "ligou o sensor de novo");
    assert!(ish.hid.samples > 0);
    assert!(f.violations.is_empty(), "{:?}", f.violations);
}

#[test]
fn a_dead_firmware_gives_up_with_a_reason() {
    struct Dead;
    impl Regs for Dead { fn rd(&mut self, _: u32) -> u32 { 0 } fn wr(&mut self, _: u32, _: u32) {} }
    let mut ish = Ish::new();
    let mut t = 0;
    while t < 20_000 { ish.poll(&mut Dead, t); t += 50; }
    assert!(matches!(ish.phase, Phase::Failed(ref w) if w.contains("reset")), "{:?}", ish.phase);
}

#[test]
fn the_accelerometer_descriptor_is_understood() {
    let d = Desc::parse(&sim::accel_desc());
    let a = Accel::find(&d).expect("acelerômetro");
    assert_eq!((a.report_id, a.feature_id, a.feature_len, a.input_len), (1, 1, 9, 9));
    assert_eq!((a.x.bit_off, a.y.bit_off, a.z.bit_off, a.x.size, a.x.exp), (16, 32, 48, 16, -2));
    assert_eq!(a.power.map(|p| (p.0.bit_off, p.1)), Some((0, 1)), "D0 é a 2a opção, mínimo 0");
    assert_eq!(a.reporting.map(|p| (p.0.bit_off, p.1)), Some((8, 1)));
    assert_eq!(a.interval.map(|v| (v.bit_off, v.size)), Some((16, 32)));
    // centésimos de g com sinal
    let r = [1u8, 1, 1, 0x9C, 0xFF, 0x64, 0x00, 0x00, 0x00];
    let (x, y, z) = a.read(&r).unwrap();
    assert!((x + 1.0).abs() < 1e-4 && (y - 1.0).abs() < 1e-4 && z == 0.0);
    assert!(a.read(&[2u8, 0, 0, 0, 0, 0, 0, 0, 0]).is_none(), "relatório de outro sensor");
    assert!(Accel::find(&Desc::parse(&sim::light_desc())).is_none());
    // propriedade montada do zero
    assert_eq!(a.configure(&[], 100), [1, 1, 1, 100, 0, 0, 0, 0, 0]);
    assert_eq!(unit_exp(0x0E), -2);
    assert_eq!(unit_exp(0x03), 3);
}

#[test]
fn old_style_selectors_and_value_properties_also_turn_the_sensor_on() {
    // seletores da numeração antiga (0x0800..) com mínimo 1, e intervalo com expoente -3 (microssegundos)
    let d = alloc::vec![
        0x05, 0x20, 0x09, 0x73, 0xA1, 0x00,
        0x0A, 0x19, 0x03, 0x15, 0x01, 0x25, 0x06, 0x75, 0x08, 0x95, 0x01, 0xA1, 0x02, 0x0A, 0x10, 0x08, 0x0A, 0x11, 0x08, 0x0A, 0x12, 0x08, 0xB1, 0x00, 0xC0,
        0x0A, 0x16, 0x03, 0x15, 0x01, 0x25, 0x06, 0x75, 0x08, 0x95, 0x01, 0xA1, 0x02, 0x0A, 0x00, 0x08, 0x0A, 0x01, 0x08, 0xB1, 0x00, 0xC0,
        0x0A, 0x0E, 0x03, 0x15, 0x00, 0x27, 0xFF, 0xFF, 0xFF, 0x7F, 0x75, 0x20, 0x95, 0x01, 0x55, 0x0D, 0xB1, 0x02,
        0x0A, 0x53, 0x04, 0x0A, 0x54, 0x04, 0x0A, 0x55, 0x04, 0x15, 0x80, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x55, 0x0F, 0x81, 0x02,
        0xC0,
    ];
    let a = Accel::find(&Desc::parse(&d)).unwrap();
    assert!(!a.uses_ids);
    assert_eq!(a.power.map(|p| p.1), Some(2), "D0 antigo = 2a opção + mínimo 1");
    assert_eq!(a.reporting.map(|p| p.1), Some(2));
    let r = a.configure(&[], 100);
    assert_eq!(r, [2, 2, 0xA0, 0x86, 0x01, 0x00], "100 ms = 100000 µs");
    let (x, y, z) = a.read(&[0xF6, 0x0A, 0x00]).unwrap();
    assert!((x + 1.0).abs() < 1e-4 && (y - 1.0).abs() < 1e-4 && z == 0.0, "décimos de g de 8 bits");
}

#[test]
fn bits_are_read_and_written_anywhere() {
    let mut b = [0u8; 4];
    assert!(set_bits(&mut b, 3, 10, 0x2AB));
    assert_eq!(get_bits(&b, 3, 10), Some(0x2AB));
    assert_eq!(get_bits(&b, 30, 4), None, "fora do relatório");
    assert!(!set_bits(&mut b, 0, 33, 0));
}

fn settle(o: &mut Orient, g: (f32, f32, f32), t0: u64) -> Option<u8> {
    let mut got = None;
    for k in 0..10 { if let Some(r) = o.feed(g.0, g.1, g.2, t0 + k * 100) { got = Some(r); } }
    got
}

#[test]
fn gravity_picks_the_rotation_that_keeps_the_content_upright() {
    let mut o = Orient::new(AxisMap::default());
    assert_eq!(settle(&mut o, (0.0, -1.0, 0.0), 0), Some(0), "em pé, paisagem nativa");
    // borda direita para baixo (tablet girado no sentido horário): conteúdo girado -90° = rotação 3
    assert_eq!(settle(&mut o, (1.0, 0.0, 0.0), 1000), Some(3));
    assert_eq!(settle(&mut o, (-1.0, 0.0, 0.0), 2000), Some(1), "borda esquerda para baixo");
    assert_eq!(settle(&mut o, (0.0, 1.0, 0.0), 3000), Some(2), "de cabeça para baixo");
    assert_eq!(settle(&mut o, (0.0, -1.0, 0.0), 4000), Some(0));
    // a convenção bate com present::rotate_point: rotação 3 põe o "para baixo" do conteúdo em +x físico
    assert_eq!((rotation_for(90.0), rotation_for(-90.0), rotation_for(180.0), rotation_for(-180.0), rotation_for(10.0)), (3, 1, 2, 2, 0));
}

#[test]
fn flat_diagonal_and_brief_tilts_do_not_rotate() {
    let mut o = Orient::new(AxisMap::default());
    settle(&mut o, (0.0, -1.0, 0.0), 0);
    // deitado na mesa (um pouco inclinado para o lado): nada muda
    assert_eq!(settle(&mut o, (0.3, 0.0, -0.95), 1000), None);
    assert!(o.flat);
    // 50° (perto da divisa entre 0 e 90): nada muda
    let a = 50f32.to_radians();
    assert_eq!(settle(&mut o, (libm::sinf(a), -libm::cosf(a), 0.0), 2000), None);
    // 70°: já é a zona da rotação 3, mas só depois de 400 ms
    let a = 70f32.to_radians();
    let (x, y) = (libm::sinf(a), -libm::cosf(a));
    assert_eq!(o.feed(x, y, 0.0, 3000), None);
    assert_eq!(o.feed(x, y, 0.0, 3300), None);
    assert_eq!(o.feed(0.0, -1.0, 0.0, 3350), None, "voltou antes do tempo");
    assert_eq!(o.feed(x, y, 0.0, 3400), None);
    assert_eq!(o.feed(x, y, 0.0, 3800), Some(3));
    assert_eq!(o.current, Some(3));
}

#[test]
fn axis_maps_fix_a_differently_mounted_sensor() {
    assert_eq!(AxisMap::parse("x,y"), Some(AxisMap::default()));
    let m = AxisMap::parse("-y, x").unwrap();
    assert_eq!(m.apply(0.25, 0.75), (-0.75, 0.25));
    assert_eq!(m.text(), "-y,x");
    assert!(AxisMap::parse("x,x").is_none() && AxisMap::parse("z,y").is_none() && AxisMap::parse("x").is_none());
    // sensor com x e y trocados: em pé ele lê (-1, 0)
    let mut o = Orient::new(AxisMap::parse("y,x").unwrap());
    assert_eq!(settle(&mut o, (-1.0, 0.0, 0.0), 0), Some(0));
}
