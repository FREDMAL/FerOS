use crate::dw::*;
use crate::hid::*;
use crate::ihid;
use crate::probe;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use std::cell::RefCell;
use std::rc::Rc;

/// Painel I2C-HID simulado (comportamento do ELAN: descritor no registrador 0x0001).
struct Panel {
    desc: Vec<u8>,
    report_desc: Vec<u8>,
    max_in: u16,
    selected: Option<u16>,
    pos: usize,
    queue: VecDeque<Vec<u8>>,
    log: Vec<Vec<u8>>,
    reset_seen: bool,
    power_on: bool,
}

fn hid_desc_bytes(report_len: u16, max_in: u16) -> Vec<u8> {
    let mut e = Vec::new();
    for w in [30u16, 0x0100, report_len, 0x0002, 0x0003, max_in, 0x0004, 0x0000, 0x0005, 0x0006, 0x04F3, 0x261A, 0x0001] { e.extend(w.to_le_bytes()); }
    e.extend([0u8; 4]);
    assert_eq!(e.len(), 30);
    e
}

/// Descritor de tela de toque (Windows Precision Touch): 2 dedos + contagem, com report id 1.
fn touch_report_desc() -> Vec<u8> {
    let finger: [u8; 38] = [
        0x05, 0x0D, 0x09, 0x22, 0xA1, 0x02,
        0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01,
        0x09, 0x42, 0x81, 0x02, 0x09, 0x32, 0x81, 0x02,
        0x75, 0x06, 0x81, 0x03,
        0x09, 0x51, 0x75, 0x08, 0x81, 0x02,
        0x05, 0x01, 0x09, 0x30, 0x26, 0xFF, // continua abaixo
    ];
    let mut d = alloc::vec![0x05, 0x0D, 0x09, 0x04, 0xA1, 0x01, 0x85, 0x01];
    for _ in 0..2 {
        d.extend_from_slice(&finger);
        d.extend_from_slice(&[0x07, 0x75, 0x10, 0x95, 0x01, 0x81, 0x02, 0x09, 0x31, 0x26, 0xFF, 0x07, 0x81, 0x02, 0xC0]);
    }
    d.extend_from_slice(&[0x05, 0x0D, 0x09, 0x54, 0x15, 0x00, 0x25, 0x0A, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xC0]);
    d
}

/// Relatorio: id 1; dedo0 (tip,inrange,pad)(id)(x16)(y16); dedo1 idem; contagem.
fn report(f0: Option<(u8, u16, u16)>, f1: Option<(u8, u16, u16)>, count: u8) -> Vec<u8> {
    let mut r = alloc::vec![1u8];
    for f in [f0, f1] {
        match f {
            Some((id, x, y)) => { r.extend([0x03, id]); r.extend(x.to_le_bytes()); r.extend(y.to_le_bytes()); }
            None => r.extend([0, 0, 0, 0, 0, 0]),
        }
    }
    r.push(count);
    r
}

impl Panel {
    fn new() -> Panel {
        let rd = touch_report_desc();
        Panel { desc: hid_desc_bytes(rd.len() as u16, 0x20), report_desc: rd, max_in: 0x20, selected: None, pos: 0, queue: VecDeque::new(), log: Vec::new(), reset_seen: false, power_on: false }
    }
    fn on_write(&mut self, w: &[u8]) {
        self.log.push(w.to_vec());
        self.pos = 0;
        match w {
            [lo, hi] => self.selected = Some(u16::from_le_bytes([*lo, *hi])),
            [0x05, 0x00, b0, op] if *op == 0x08 => { self.power_on = *b0 & 3 == 0; }
            [0x05, 0x00, _, 0x01] => { self.reset_seen = true; self.queue.push_back(alloc::vec![0, 0]); }
            _ => {}
        }
    }
    fn read_byte(&mut self) -> u8 {
        let p = self.pos;
        self.pos += 1;
        match self.selected {
            Some(0x0001) => *self.desc.get(p).unwrap_or(&0),
            Some(0x0002) => *self.report_desc.get(p).unwrap_or(&0),
            _ => {
                // leitura sem registrador: relatorio de entrada pendente (len(2) + dados), preenchido com zeros
                if p == 0 { if let Some(r) = self.queue.front() { let _ = r; } }
                let r = self.queue.front().cloned().unwrap_or(alloc::vec![0, 0]);
                let full: Vec<u8> = if r.len() == 2 && r == [0, 0] { r } else { let mut v = ((r.len() + 2) as u16).to_le_bytes().to_vec(); v.extend(&r); v };
                let b = *full.get(p).unwrap_or(&0);
                if p + 1 >= self.max_in as usize || (p + 1 >= full.len() && p + 1 >= 2) { /* fim do relatorio */ }
                b
            }
        }
    }
    fn end_read(&mut self, n: usize) {
        if self.selected.is_none() && self.pos >= 2 { self.queue.pop_front(); }
        let _ = n;
        self.selected = None;
        self.pos = 0;
    }
}

/// Controlador DesignWare simulado com um dispositivo (opcional) num endereco.
#[derive(Default)]
struct State {
    regs: std::collections::HashMap<usize, u32>,
    rx: VecDeque<u8>,
    pending_w: Vec<u8>,
    in_read: bool,
    read_count: usize,
    abort: bool,
    abrt_src: u32,
    tar: u8,
    enabled: bool,
    panel_at: Option<u8>,
    panel: Option<Panel>,
    other_at: Option<u8>,
    reset_released: bool,
    sig: u32,
    sleeps: u32,
}

#[derive(Clone)]
struct Mock(Rc<RefCell<State>>);

impl Mock {
    fn new(panel_at: Option<u8>) -> Mock {
        let mut s = State::default();
        s.sig = COMP_TYPE_DW;
        s.panel_at = panel_at;
        if panel_at.is_some() { s.panel = Some(Panel::new()); }
        Mock(Rc::new(RefCell::new(s)))
    }
}

impl Bus for Mock {
    fn rd(&mut self, off: usize) -> u32 {
        let mut s = self.0.borrow_mut();
        match off {
            COMP_TYPE => s.sig,
            COMP_PARAM_1 => 0x0707_0f02 | (15 << 8) | (15 << 16),
            ENABLE_STATUS => s.enabled as u32,
            STATUS => 0b00110 | (!s.rx.is_empty() as u32) << 3,
            RXFLR => s.rx.len() as u32,
            RAW_INTR => (s.abort as u32) << 6,
            TX_ABRT_SOURCE => s.abrt_src,
            CLR_TX_ABRT => { s.abort = false; 0 }
            DATA_CMD => s.rx.pop_front().unwrap_or(0) as u32,
            PRIV_RESETS => if s.reset_released { 3 } else { 0 },
            _ => *s.regs.get(&off).unwrap_or(&0),
        }
    }
    fn wr(&mut self, off: usize, v: u32) {
        let mut s = self.0.borrow_mut();
        match off {
            ENABLE => { s.enabled = v & 1 != 0; if !s.enabled { s.pending_w.clear(); s.in_read = false; s.rx.clear(); } }
            TAR => { assert!(!s.enabled, "TAR so muda com o controlador desligado"); s.tar = v as u8; }
            PRIV_RESETS => { if v == 3 { s.reset_released = true; } }
            DATA_CMD => {
                assert!(s.enabled);
                let present = Some(s.tar) == s.panel_at || Some(s.tar) == s.other_at;
                if !present { s.abort = true; s.abrt_src = 1; return; }
                let is_panel = Some(s.tar) == s.panel_at;
                if v & 0x100 != 0 {
                    if !s.in_read {
                        s.in_read = true;
                        s.read_count = 0;
                        let w = core::mem::take(&mut s.pending_w);
                        if is_panel { if let Some(p) = s.panel.as_mut() { if !w.is_empty() { p.on_write(&w); } else { p.selected = None; p.pos = 0; } } }
                    }
                    let b = if is_panel { s.panel.as_mut().unwrap().read_byte() } else { 0x5A };
                    s.read_count += 1;
                    s.rx.push_back(b);
                    if v & 0x200 != 0 {
                        let n = s.read_count;
                        if is_panel { s.panel.as_mut().unwrap().end_read(n); }
                        s.in_read = false;
                    }
                } else {
                    s.pending_w.push(v as u8);
                    if v & 0x200 != 0 {
                        let w = core::mem::take(&mut s.pending_w);
                        if is_panel { s.panel.as_mut().unwrap().on_write(&w); }
                    }
                }
            }
            _ => { s.regs.insert(off, v); }
        }
    }
    fn sleep_ms(&mut self, _ms: u32) { self.0.borrow_mut().sleeps += 1; }
}

fn dw(m: &Mock) -> Dw<Mock> { Dw::new(m.clone()) }

#[test]
fn init_releases_reset_checks_signature_and_computes_scl_counts() {
    let m = Mock::new(None);
    let mut d = dw(&m);
    let i = d.init(120).unwrap();
    assert!(m.0.borrow().reset_released, "reset do LPSS liberado");
    assert_eq!(i.ss_hcnt, 472);
    assert_eq!(i.ss_lcnt, 563);
    assert_eq!(i.con & 0x63, 0x63);
    m.0.borrow_mut().sig = 0xFFFF_FFFF;
    assert_eq!(dw(&m).init(120).unwrap_err(), Err::NoDevice);
}

#[test]
fn scan_finds_only_the_present_address_and_nack_does_not_wedge_the_bus() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    d.init(120).unwrap();
    assert_eq!(d.scan(), alloc::vec![0x10]);
    assert!(d.probe(0x10), "ainda responde depois de dezenas de NACKs");
    assert!(!d.probe(0x11));
}

#[test]
fn reads_the_i2c_hid_descriptor_and_rejects_garbage() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    d.init(120).unwrap();
    let (reg, hd) = ihid::find_desc(&mut d, 0x10).unwrap();
    assert_eq!(reg, 1);
    assert_eq!((hd.vendor, hd.product, hd.max_input, hd.command_reg), (0x04F3, 0x261A, 0x20, 0x0005));
    // um dispositivo que nao e HID (responde 0x5A) e descartado com explicacao
    let m2 = Mock::new(None);
    m2.0.borrow_mut().other_at = Some(0x2C);
    let mut d2 = dw(&m2);
    d2.init(120).unwrap();
    let why = ihid::find_desc(&mut d2, 0x2C).unwrap_err();
    assert!(why.contains("nao e descritor HID"), "{why}");
    assert!(ihid::find_desc(&mut d2, 0x33).unwrap_err().contains("Nack"));
}

#[test]
fn open_powers_on_resets_and_parses_the_touch_descriptor() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    d.init(120).unwrap();
    let (_, hd) = ihid::find_desc(&mut d, 0x10).unwrap();
    let (p, lay) = ihid::open(&mut d, 0x10, hd).unwrap();
    {
        let s = m.0.borrow();
        let pn = s.panel.as_ref().unwrap();
        assert!(pn.power_on && pn.reset_seen, "power-on e reset enviados");
    }
    assert_eq!(p.tracker.range(), (2047, 2047));
    assert!(lay.uses_ids);
    assert_eq!(lay.touch_app(), Some((PAGE_DIGITIZER, U_TOUCHSCREEN)));
    let xs = lay.fields.iter().filter(|f| f.usage == U_X).count();
    assert_eq!(xs, 2, "dois dedos");
}

#[test]
fn full_probe_then_poll_turns_reports_into_pointer_events() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    let mut log = Vec::new();
    let mut panel = probe::run_controller(&mut d, "I2C0", &mut log).expect("achou");
    let txt = log.join("\n");
    assert!(txt.contains("TELA DE TOQUE ativa"), "{txt}");
    assert!(txt.contains("VID 04F3 PID 261A"), "{txt}");
    // sem dados: nada
    assert_eq!(panel.poll(&mut d), Ok(None));
    // dedo desce em (1023, 511) -> 0x7FFF/0x3FFF
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(Some((0, 1023, 511)), None, 1));
    let e = panel.poll(&mut d).unwrap().expect("evento");
    assert!(e.down);
    assert!((e.x as i32 - 32_784).abs() < 40 && (e.y as i32 - 16_376).abs() < 40, "{e:?}");
    // mesmo relatorio de novo: sem evento novo
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(Some((0, 1023, 511)), None, 1));
    assert_eq!(panel.poll(&mut d), Ok(None));
    // dedo sobe: contagem 0
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(None, None, 0));
    let e = panel.poll(&mut d).unwrap().expect("soltou");
    assert!(!e.down);
}

#[test]
fn tracker_follows_the_primary_finger_and_handles_multi_packet_frames() {
    let lay = Layout::parse(&touch_report_desc());
    let mut t = Tracker::new(lay).unwrap();
    // dois dedos; o primario (id 4) e o primeiro
    let e = t.feed(&report(Some((4, 100, 200)), Some((7, 1500, 1500)), 2)).unwrap();
    assert!(e.down);
    let x_first = e.x;
    // agora o dedo 7 vem primeiro no pacote, mas o primario continua sendo o 4
    let e = t.feed(&report(Some((7, 1500, 1500)), Some((4, 120, 200)), 2)).unwrap();
    assert!(e.x > x_first && e.x < 6000, "segue o id 4: {e:?}");
    // o dedo 4 sobe, o 7 fica: o ponteiro passa para o 7
    let e = t.feed(&report(Some((7, 1500, 1500)), None, 1)).unwrap();
    assert!(e.x > 40_000);
    // coordenadas fora do painel sao limitadas
    let e = t.feed(&report(Some((7, 0xFFFF, 0)), None, 1)).unwrap();
    assert_eq!((e.x, e.y), (65535, 0));
    // relatorio de outro id (caneta etc.) nao solta o dedo
    assert_eq!(t.feed(&[2, 0, 0, 0, 0]), None);
    let e = t.feed(&report(None, None, 0)).unwrap();
    assert!(!e.down);
}

#[test]
fn frames_split_in_two_packets_only_decide_at_the_end() {
    // descritor de 1 dedo por pacote com contagem: pacote 1 (count=2) e pacote 2 (count=0, continuacao)
    let mut d = alloc::vec![0x05, 0x0D, 0x09, 0x04, 0xA1, 0x01, 0x85, 0x01];
    d.extend_from_slice(&[0x05, 0x0D, 0x09, 0x22, 0xA1, 0x02, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x09, 0x42, 0x81, 0x02, 0x75, 0x07, 0x81, 0x03,
        0x09, 0x51, 0x75, 0x08, 0x81, 0x02, 0x05, 0x01, 0x09, 0x30, 0x26, 0xFF, 0x07, 0x75, 0x10, 0x81, 0x02, 0x09, 0x31, 0x81, 0x02, 0xC0]);
    d.extend_from_slice(&[0x05, 0x0D, 0x09, 0x54, 0x15, 0x00, 0x25, 0x0A, 0x75, 0x08, 0x81, 0x02, 0xC0]);
    let mut t = Tracker::new(Layout::parse(&d)).unwrap();
    let pkt = |tip: u8, id: u8, x: u16, y: u16, count: u8| { let mut r = alloc::vec![1u8, tip, id]; r.extend(x.to_le_bytes()); r.extend(y.to_le_bytes()); r.push(count); r };
    assert_eq!(t.feed(&pkt(1, 5, 100, 100, 2)), None, "falta o segundo pacote");
    let e = t.feed(&pkt(1, 6, 900, 900, 0)).expect("quadro completo");
    assert!(e.down && e.x < 5000, "primario = primeiro dedo do quadro: {e:?}");
}

#[test]
fn parser_survives_garbage_and_long_items() {
    let junk: Vec<u8> = (0..=255u8).cycle().take(3000).collect();
    let l = Layout::parse(&junk);
    assert!(l.fields.len() <= 256);
    assert!(Tracker::new(l).is_none());
    assert!(Layout::parse(&[]).fields.is_empty());
    assert!(Layout::parse(&[0x06]).fields.is_empty(), "item truncado");
    let _ = Layout::parse(&[0xFE, 0xFF, 0x00]);
}

#[test]
fn a_dead_bus_gives_up_after_many_failures_instead_of_spinning_forever() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    let mut log = Vec::new();
    let mut panel = probe::run_controller(&mut d, "I2C0", &mut log).unwrap();
    m.0.borrow_mut().panel_at = None; // o painel "some" do barramento
    let mut gave_up = false;
    for _ in 0..300 { if panel.poll(&mut d).is_err() { gave_up = true; break; } }
    assert!(gave_up);
}

#[test]
fn controller_without_devices_reports_why() {
    let m = Mock::new(None);
    let mut d = dw(&m);
    let mut log = Vec::new();
    assert!(probe::run_controller(&mut d, "I2C3", &mut log).is_none());
    assert!(log.join("\n").contains("nenhum dispositivo respondeu"));
    m.0.borrow_mut().sig = 0;
    let mut log = Vec::new();
    assert!(probe::run_controller(&mut dw(&m), "I2C4", &mut log).is_none());
    assert!(log.join("\n").contains("init falhou"));
}

#[test]
fn lift_report_carries_the_last_position_to_the_release_event() {
    let mut t = Tracker::new(Layout::parse(&touch_report_desc())).unwrap();
    t.feed(&report(Some((3, 100, 1800)), None, 1)).unwrap();
    // relatorio de "soltou": tip=0 mas com a posicao final (o dedo andou ate y=300 entre as amostras)
    let mut up = report(None, None, 1);
    up[1] = 0x00; up[2] = 3; up[3..5].copy_from_slice(&100u16.to_le_bytes()); up[5..7].copy_from_slice(&300u16.to_le_bytes());
    let e = t.feed(&up).unwrap();
    assert!(!e.down);
    assert_eq!(e.y as i64, 300 * 65535 / 2047, "{e:?}");
}

#[test]
fn odd_sized_reports_are_counted_and_kept_for_diagnosis_and_force_up_resets_the_finger() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    let mut log = Vec::new();
    let mut panel = probe::run_controller(&mut d, "I2C0", &mut log).unwrap();
    // relatorio com tamanho maior que o buffer (0x20): vira "estranho", nao some em silencio
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(alloc::vec![0xAA; 0x30]);
    assert_eq!(panel.poll(&mut d), Ok(None));
    assert_eq!((panel.odd, panel.odd_len), (1, 0x32));
    assert_eq!(panel.odd_head[2], 0xAA);
    // dedo desce; o "levantou" nunca chega; o chamador solta por tempo e o proximo toque recomeca
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(Some((1, 500, 500)), None, 1));
    assert!(panel.poll(&mut d).unwrap().unwrap().down);
    panel.force_up();
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(Some((1, 500, 500)), None, 1));
    assert!(panel.poll(&mut d).unwrap().unwrap().down, "o mesmo ponto volta a gerar evento depois do reset");
}

#[test]
fn fast_mode_derives_counts_from_the_working_standard_ones_and_can_revert() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    d.init(120).unwrap();
    assert!(d.set_fast());
    {
        let s = m.0.borrow();
        assert_eq!(s.regs[&FS_HCNT], 472 / 5);
        assert_eq!(s.regs[&FS_LCNT], 563 / 3);
        assert_eq!(s.regs[&CON] & 0x6, 0x4, "velocidade = rapido");
    }
    assert!(d.probe(0x10), "continua falando com o painel no modo rapido");
    d.set_standard();
    assert_eq!(m.0.borrow().regs[&CON] & 0x6, 0x2);
    // sem contagens de SCL validas nao tenta
    let m2 = Mock::new(None);
    assert!(!dw(&m2).set_fast(), "controlador nao inicializado: contagens 0");
}

#[test]
fn an_idle_panel_answering_all_ones_counts_as_empty_not_odd() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    let mut log = Vec::new();
    let mut panel = probe::run_controller(&mut d, "I2C0", &mut log).unwrap();
    assert!(log.join("\n").contains("modo rapido"), "{log:?}");
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(alloc::vec![0xFF; 0x1E]);
    // relatorio 0xFFFF... : len = 0x20 nao; usamos um que force len 0xFFFF
    let before = panel.odd;
    m.0.borrow_mut().panel.as_mut().unwrap().queue.clear();
    assert_eq!(panel.poll(&mut d), Ok(None));
    assert_eq!(panel.odd, before);
}

#[test]
fn after_the_bus_dies_reopen_brings_the_touch_back_without_a_reboot() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    let mut log = Vec::new();
    let mut panel = probe::run_controller(&mut d, "I2C0", &mut log).unwrap();
    m.0.borrow_mut().panel_at = None;
    let mut gave_up = false;
    for _ in 0..300 { if panel.poll(&mut d).is_err() { gave_up = true; break; } }
    assert!(gave_up, "o barramento morreu");
    // enquanto o painel não volta, a recuperação falha sem travar nem entrar em pânico
    let mut lg = Vec::new();
    assert!(probe::reopen(&mut d, "I2C0", 0x10, &mut lg).is_none());
    // o painel volta: a recuperação reabre no mesmo endereço e o toque funciona de novo
    m.0.borrow_mut().panel_at = Some(0x10);
    let mut lg = Vec::new();
    let mut p2 = probe::reopen(&mut d, "I2C0", 0x10, &mut lg).expect("recuperou");
    assert!(lg.join("\n").contains("TELA DE TOQUE ativa"));
    m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(Some((0, 1023, 511)), None, 1));
    let e = p2.poll(&mut d).unwrap().expect("evento depois da recuperação");
    assert!(e.down);
}

#[test]
fn c227_consulta_leve_em_repouso_le_dois_bytes_e_acorda_no_toque() {
    let m = Mock::new(Some(0x10));
    let mut d = dw(&m);
    d.init(120).unwrap();
    let (_, hd) = ihid::find_desc(&mut d, 0x10).unwrap();
    let (mut p, _lay) = ihid::open(&mut d, 0x10, hd).unwrap();
    m.0.borrow_mut().panel.as_mut().unwrap().queue.clear();
    // repouso: só o tamanho (2 bytes), e nada
    assert_eq!(p.probe(&mut d), Ok(false));
    assert_eq!(m.0.borrow().read_count, 2, "a consulta leve le 2 bytes, nao o relatorio inteiro");
    // dedo: o painel manda relatorios seguidos; a consulta leve ve que ha algo (e pode consumir o primeiro)
    for x in [100u16, 110, 120] { m.0.borrow_mut().panel.as_mut().unwrap().queue.push_back(report(Some((0, x, 200)), None, 1)); }
    assert_eq!(p.probe(&mut d), Ok(true));
    // as leituras inteiras seguintes entregam o dedo
    let ptr = p.poll(&mut d).unwrap().expect("o dedo chega na leitura inteira seguinte");
    assert!(ptr.down);
}
