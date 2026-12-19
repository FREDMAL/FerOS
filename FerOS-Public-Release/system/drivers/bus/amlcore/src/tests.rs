use super::*;

fn nm(s: &str) -> Vec<u8> {
    let (root, rest) = match s.strip_prefix('\\') { Some(r) => (true, r), None => (false, s) };
    let segs: Vec<&str> = rest.split('.').collect();
    let mut v = Vec::new();
    if root { v.push(0x5C); }
    match segs.len() { 1 => {} 2 => v.push(0x2E), n => { v.push(0x2F); v.push(n as u8); } }
    for sg in segs { let mut b = sg.as_bytes().to_vec(); while b.len() < 4 { b.push(b'_'); } v.extend_from_slice(&b); }
    v
}
fn pk(body: Vec<u8>) -> Vec<u8> {
    let n = body.len();
    let mut v = Vec::new();
    if n + 1 < 0x40 { v.push((n + 1) as u8); }
    else if n + 2 < 0x1000 { let t = n + 2; v.push(0x40 | (t & 0xf) as u8); v.push((t >> 4) as u8); }
    else { let t = n + 3; v.push(0x80 | (t & 0xf) as u8); v.push((t >> 4) as u8); v.push((t >> 12) as u8); }
    v.extend(body); v
}
fn cat(parts: &[Vec<u8>]) -> Vec<u8> { parts.concat() }
fn scope(n: &str, body: Vec<u8>) -> Vec<u8> { cat(&[vec![0x10], pk(cat(&[nm(n), body]))]) }
fn device(n: &str, body: Vec<u8>) -> Vec<u8> { cat(&[vec![0x5B, 0x82], pk(cat(&[nm(n), body]))]) }
fn name(n: &str, val: Vec<u8>) -> Vec<u8> { cat(&[vec![0x08], nm(n), val]) }
fn method(n: &str, args: u8, body: Vec<u8>) -> Vec<u8> { cat(&[vec![0x14], pk(cat(&[nm(n), vec![args], body]))]) }
fn byte(b: u8) -> Vec<u8> { vec![0x0A, b] }
fn dword(v: u32) -> Vec<u8> { let mut x = vec![0x0C]; x.extend(v.to_le_bytes()); x }
fn table(body: Vec<u8>) -> Vec<u8> { let mut t = vec![0u8; 36]; t[0..4].copy_from_slice(b"DSDT"); t[8] = 2; let n = (36 + body.len()) as u32; t[4..8].copy_from_slice(&n.to_le_bytes()); t.extend(body); t }
fn load(body: Vec<u8>) -> Interp<Sandbox> { let mut i = Interp::new(Sandbox::new()); i.load(&table(body)); assert!(i.errors.is_empty(), "{:?}", i.errors); i }
fn int(v: R<Val>) -> u64 { match v { Ok(Val::Int(i)) => i, o => panic!("{:?}", o) } }

#[test]
fn arithmetic_if_else_while_and_return() {
    // Method(SUM,1){ Local0=0; Local1=Arg0; While(Local1>0){Local0+=Local1; Local1-=1}; If(Local0==15){Return(Local0)} Else {Return(99)} }
    let body = cat(&[
        vec![0x70, 0x00, 0x60], vec![0x70, 0x68, 0x61],
        cat(&[vec![0xA2], pk(cat(&[vec![0x94, 0x61, 0x00], vec![0x72, 0x60, 0x61, 0x60], vec![0x74, 0x61, 0x01, 0x61]]))]),
        cat(&[vec![0xA0], pk(cat(&[vec![0x93, 0x60], byte(15), vec![0xA4, 0x60]])), vec![0xA1], pk(vec![0xA4, 0x0A, 99])]),
    ]);
    let mut i = load(scope("\\_SB", cat(&[method("SUM_", 1, body), name("VAL_", byte(7))])));
    let n = i.find("\\_SB.SUM_").unwrap();
    assert_eq!(int(i.call(n, vec![Val::Int(5)])), 15);
    assert_eq!(int(i.call(n, vec![Val::Int(4)])), 99);
    assert_eq!(int(i.eval_path("\\_SB.VAL_")), 7);
}

#[test]
fn fields_over_a_memory_region_use_the_host_and_respect_bit_offsets() {
    // OperationRegion(REG0, SystemMemory, 0x1000, 0x100); Field(REG0, DWordAcc){ A, 4, B, 12, , 16, C, 32 }
    let region = cat(&[vec![0x5B, 0x80], nm("REG0"), vec![0x00], vec![0x0B, 0x00, 0x10], vec![0x0B, 0x00, 0x01]]);
    let fl = cat(&[vec![0x5B, 0x81], pk(cat(&[nm("REG0"), vec![0x03], b"A___".to_vec(), vec![4], b"B___".to_vec(), vec![12], vec![0x00, 16], b"C___".to_vec(), vec![32]]))]);
    let go = method("GO__", 0, cat(&[
        vec![0x70], byte(0xA), nm("A___"),
        vec![0x70, 0x0B, 0xBC, 0x0A], nm("B___"),
        vec![0xA4, 0x7D], nm("A___"), nm("B___"), vec![0x00],
    ]));
    let mut i = load(scope("\\_SB", device("DEV0", cat(&[region, fl, go]))));
    i.host.regs.insert((0, 0x1000), 0xFFFF_F000);
    let r = int(i.eval_path("\\_SB.DEV0.GO__"));
    // A=0xA nos bits 0..3 e B=0xABC nos 4..15, preservando os bits 12..31 (0xFFFF_F000): palavra final 0xFFFF_FABA... bits 12-15 pertencem a B
    let w = i.host.regs[&(0, 0x1000)];
    assert_eq!(w & 0xF, 0xA);
    assert_eq!((w >> 4) & 0xFFF, 0xABC & 0xFFF);
    assert_eq!(w >> 16, 0xFFFF);
    assert_eq!(r, 0xA | 0xABC);
    assert!(i.host.log.iter().any(|l| l.3 && l.1 == 0x1000 && l.2 == 32));
}

#[test]
fn crs_buffer_patched_by_createdwordfield_like_the_gpio_controller() {
    let rbuf = name("RBUF", cat(&[vec![0x11], pk(cat(&[byte(14), vec![0x86, 0x09, 0x00, 0x01, 0, 0, 0, 0, 0x00, 0x10, 0x00, 0x00, 0x79, 0x00]]))]));
    let crs = method("_CRS", 0, cat(&[
        vec![0x8A], nm("RBUF"), byte(4), nm("BAS0"),
        vec![0x70, 0x72], dword(0xFD00_0000), dword(0xAF0000), vec![0x00], nm("BAS0"),
        vec![0xA4], nm("RBUF"),
    ]));
    let hid = name("_HID", cat(&[vec![0x0D], b"INT344B\0".to_vec()]));
    let mut i = load(scope("\\_SB", device("GPI0", cat(&[hid, rbuf, crs]))));
    let d = i.find("\\_SB.GPI0").unwrap();
    assert_eq!(i.hid_of(d, false).as_deref(), Some("INT344B"));
    let r = i.crs(d).unwrap();
    assert_eq!(resources(&r), vec!["Mem32Fixed base 0xfdaf0000 len 0x1000".to_string()]);
}

#[test]
fn eisa_id_package_index_and_deref() {
    assert_eq!(eisa(0x0C0CD041), "PNP0C0C");
    let pkg = name("PKG_", cat(&[vec![0x12], pk(cat(&[vec![3], byte(10), byte(20), vec![0x0D], b"abc\0".to_vec()]))]));
    let m = method("GET_", 1, cat(&[vec![0xA4, 0x83, 0x88], nm("PKG_"), vec![0x68, 0x00]]));
    let mut i = load(scope("\\_SB", cat(&[pkg, m])));
    let n = i.find("\\_SB.GET_").unwrap();
    assert_eq!(int(i.call(n, vec![Val::Int(1)])), 20);
    match i.call(n, vec![Val::Int(2)]) { Ok(Val::Str(s)) => assert_eq!(s, "abc"), o => panic!("{:?}", o) }
}

#[test]
fn osi_and_notify_go_through_the_host() {
    let m = method("T___", 0, cat(&[
        vec![0xA0], pk(cat(&[nm("\\_OSI"), vec![0x0D], b"Windows 2015\0".to_vec(), vec![0x86], nm("\\_SB"), byte(0x80)])),
        vec![0xA4], nm("\\_OSI"), vec![0x0D], b"Linux\0".to_vec(),
    ]));
    let mut i = load(scope("\\_SB", m));
    assert_eq!(int(i.eval_path("\\_SB.T___")), 0);
    assert_eq!(i.host.notifies, vec![("\\_SB_".to_string(), 0x80)]);
}

#[test]
fn infinite_loop_hits_the_budget_and_garbage_does_not_panic() {
    let m = method("LOOP", 0, cat(&[vec![0xA2], pk(vec![0x01])]));
    let mut i = load(scope("\\_SB", m));
    i.budget = 10_000;
    match i.eval_path("\\_SB.LOOP") { Err(E::Msg(m)) => assert!(m.contains("limite")), o => panic!("{:?}", o) }
    let mut seed = 12345u32;
    for _ in 0..300 {
        let junk: Vec<u8> = (0..200).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 24) as u8 }).collect();
        let mut j = Interp::new(Sandbox::new());
        j.budget = 20_000;
        j.load(&table(junk));
        for d in j.devices() { let _ = j.hid_of(d, false); }
    }
}

#[test]
fn resources_describe_gpio_and_irq() {
    // GpioInt: pino 0x2a em \_SB.GPO0 (offsets a partir do inicio do item)
    let mut it = vec![0u8; 23];
    it[0] = 0x8C; it[3] = 1; it[4] = 0; it[7] = 0x12; it[14] = 23; it[17] = 25;
    it.extend_from_slice(&[0x2a, 0x00]);
    it.extend_from_slice(b"\\_SB.GPO0\0");
    let len = (it.len() - 3) as u16; it[1] = len as u8; it[2] = (len >> 8) as u8;
    let mut b = it; b.extend_from_slice(&[0x89, 6, 0, 0x0d, 1, 0x0e, 0, 0, 0, 0x79, 0]);
    let r = resources(&b);
    assert_eq!(r[0], "GpioInt pinos [42] flags 0x0 int 0x12 pull 0 em \\_SB.GPO0", "{r:?}");
    assert!(r.iter().any(|l| l == "ExtIRQ flags 0xd irq 14"), "{r:?}");
}

#[test]
fn diagnose_lists_devices_and_decodes_target_crs() {
    let rbuf = name("RBUF", cat(&[vec![0x11], pk(cat(&[byte(14), vec![0x86, 0x09, 0x00, 0x01, 0, 0, 0, 0, 0x00, 0x10, 0x00, 0x00, 0x79, 0x00]]))]));
    let crs = method("_CRS", 0, cat(&[vec![0x8A], nm("RBUF"), byte(4), nm("BAS0"), vec![0x70], dword(0xFD00_0000), nm("BAS0"), vec![0xA4], nm("RBUF")]));
    let hid = name("_HID", cat(&[vec![0x0D], b"INT344B\0".to_vec()]));
    let sta = method("_STA", 0, vec![0xA4, 0x0A, 0x0F]);
    let d2 = device("BTN0", cat(&[name("_HID", dword(0x0C0CD041)), sta.clone()]));
    let body = scope("\\_SB", cat(&[device("GPI0", cat(&[hid, rbuf, crs, sta])), d2]));
    let tbl = table(body);
    let r = diagnose(&[&tbl], None);
    assert_eq!(r.dev[0], "2 dispositivos: caminho HID sta");
    assert!(r.dev.iter().any(|l| l == "GPI0 INT344B f"), "{:?}", r.dev);
    assert!(r.dev.iter().any(|l| l == "BTN0 PNP0C0C f"), "{:?}", r.dev);
    assert!(r.aml.iter().any(|l| l == "  _CRS Mem32Fixed base 0xfd000000 len 0x1000"), "{:?}", r.aml);
    assert!(r.aml.iter().any(|l| l.starts_with("PNP0C0C BTN0 sta=f")));
}

#[test]
fn if_at_load_defines_both_branches_and_a_bad_term_does_not_stop_the_table() {
    // Scope(\\_SB){ If(Zero){ Device(AAA0){} } Else { Device(BBB0){} } Device(CCC0){} }
    let iff = cat(&[vec![0xA0], pk(cat(&[vec![0x00], device("AAA0", vec![])])), vec![0xA1], pk(device("BBB0", vec![]))]);
    // If cujo predicado nao da para avaliar: o corpo e pulado, mas o que vem depois carrega
    let bad_if = cat(&[vec![0xA0], pk(cat(&[nm("NOPE"), device("DDD0", vec![])]))]);
    let i = {
        let mut i = Interp::new(Sandbox::new());
        i.load(&table(scope("\\_SB", cat(&[iff, bad_if, device("CCC0", vec![])]))));
        i
    };
    assert!(i.find("\\_SB.AAA0").is_some() && i.find("\\_SB.BBB0").is_some() && i.find("\\_SB.CCC0").is_some());
    assert!(i.find("\\_SB.DDD0").is_none());
    assert_eq!(i.errors.len(), 1, "{:?}", i.errors);
}

#[test]
fn memfn_gives_real_values_to_system_memory_fields_and_reports_misses() {
    fn mem(a: u64, _b: u32) -> Option<u64> { if (0x8000..0x9000).contains(&a) { Some(0x2A) } else { None } }
    let mk = |base: u8| cat(&[
        cat(&[vec![0x5B, 0x80], nm("GNVS"), vec![0x00], vec![0x0B, 0x00, base], vec![0x0B, 0x00, 0x01]]),
        cat(&[vec![0x5B, 0x81], pk(cat(&[nm("GNVS"), vec![0x01], b"VAL_".to_vec(), vec![8]]))]),
    ]);
    let m = method("RD__", 0, cat(&[vec![0xA4], nm("VAL_")]));
    let mut a = Interp::new({ let mut s = Sandbox::new(); s.memfn = Some(mem); s });
    a.load(&table(scope("\\_SB", cat(&[mk(0x80), m.clone()]))));
    assert_eq!(int(a.eval_path("\\_SB.RD__")), 0x2A);
    assert_eq!(a.host.mem_hits, 1);
    let mut b = Interp::new({ let mut s = Sandbox::new(); s.memfn = Some(mem); s });
    b.load(&table(scope("\\_SB", cat(&[mk(0xA0), m]))));
    assert_eq!(int(b.eval_path("\\_SB.RD__")), 0);
    assert_eq!(b.host.mem_miss, vec![0xA000]);
}

#[test]
fn to_bcd_and_from_bcd() {
    // Method(TB__){ Return(ToBCD(1234, Zero)) }  Method(FB__){ Return(FromBCD(0x1234, Zero)) }
    let tb = method("TB__", 0, vec![0xA4, 0x5B, 0x29, 0x0B, 0xD2, 0x04, 0x00]);
    let fb = method("FB__", 0, vec![0xA4, 0x5B, 0x28, 0x0B, 0x34, 0x12, 0x00]);
    let mut i = load(scope("\\_SB", cat(&[tb, fb])));
    assert_eq!(int(i.eval_path("\\_SB.TB__")), 0x1234);
    assert_eq!(int(i.eval_path("\\_SB.FB__")), 1234);
}

// ---------------- motor ACPI (engine) com hardware simulado ----------------
mod motor {
    use super::*;
    use crate::engine::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Mock { q: VecDeque<u8>, out: Option<u8>, st: u8, addr: u8, ecregs: Vec<u8>, gpe: [u8; 4], pm1: u16, mem: BTreeMap<u64, u32>, t: u64, io_log: Vec<(u16, bool, u32)>, ec_dead: bool, cnt: u16 }
    impl Hw for Mock {
        fn io(&mut self, port: u16, w: u8, write: Option<u32>) -> Option<u32> {
            self.io_log.push((port, write.is_some(), write.unwrap_or(0)));
            match (port, write) {
                (0x66, None) => Some(if self.ec_dead { 0xFF } else { self.out.is_some() as u32 | ((!self.q.is_empty()) as u32) << 5 }),
                (0x62, None) => Some(self.out.take().unwrap_or(0) as u32),
                (0x66, Some(c)) => { self.st = match c { 0x80 => 1, 0x81 => 2, _ => 0 }; if c == 0x84 { self.out = Some(self.q.pop_front().unwrap_or(0)); } Some(0) }
                (0x62, Some(v)) => { if self.ecregs.is_empty() { self.ecregs = vec![0; 256]; } match self.st { 1 => { self.out = Some(self.ecregs[v as usize]); self.st = 0 } 2 => { self.addr = v as u8; self.st = 3 } 3 => { self.ecregs[self.addr as usize] = v as u8; self.st = 0 } _ => {} } Some(0) }
                (0xB2, Some(v)) => { if v == 0xA0 { self.cnt = 1 } if v == 0xA1 { self.cnt = 0 } Some(0) }
                (0x1804, None) => Some(self.cnt as u32),
                (0x1800, None) => Some(self.pm1 as u32),
                (0x1800, Some(v)) => { self.pm1 &= !(v as u16); Some(0) }
                (p @ 0x1880..=0x1883, None) => Some(self.gpe[(p - 0x1880) as usize] as u32),
                (p @ 0x1880..=0x1883, Some(v)) => { self.gpe[(p - 0x1880) as usize] &= !(v as u8); Some(0) }
                _ => { let _ = w; None }
            }
        }
        fn mem(&mut self, a: u64, _b: u32, w: Option<u64>) -> Option<u64> {
            if !(0xFDAC_0000..0xFDB0_0000).contains(&a) { return if w.is_none() { Some(0) } else { None }; }
            match w { None => Some(*self.mem.get(&a).unwrap_or(&0) as u64), Some(v) => { self.mem.insert(a, v as u32); Some(0) } }
        }
        fn now_ms(&mut self) -> u64 { self.t += 1; self.t }
    }
    fn fadt() -> Vec<u8> { let mut f = vec![0u8; 244]; f[..4].copy_from_slice(b"FACP"); f[56..60].copy_from_slice(&0x1800u32.to_le_bytes()); f[80..84].copy_from_slice(&0x1880u32.to_le_bytes()); f[88] = 4; f[92] = 8; f[48..52].copy_from_slice(&0xB2u32.to_le_bytes()); f[52] = 0xA0; f[53] = 0xA1; f[64..68].copy_from_slice(&0x1804u32.to_le_bytes()); f }
    fn notify(path: &str, v: u8) -> Vec<u8> { cat(&[vec![0x86], nm(path), byte(v)]) }
    fn dsdt() -> Vec<u8> {
        let ec = device("EC0_", cat(&[
            name("_HID", dword(0x090C_D041)), name("ECOK", byte(0)),
            method("_REG", 2, vec![0x70, 0x69, b'E', b'C', b'O', b'K']),
            method("_Q05", 0, notify("\\_SB.PWRB", 0x80)),
            method("_Q06", 0, notify("\\_SB.HIDD", 0xC0)),
        ]));
        let pwrb = device("PWRB", name("_HID", dword(0x0C0C_D041)));
        let hidd = device("HIDD", cat(&[name("_HID", cat(&[vec![0x0D], b"INT33D5\0".to_vec()])), name("HVAL", byte(0xCE)),
            method("HDEM", 0, vec![0xA4, b'H', b'V', b'A', b'L']), method("HDSM", 1, vec![0xA4, 0x68])]));
        cat(&[scope("\\_SB", cat(&[ec, pwrb, hidd])), scope("\\_GPE", method("_L10", 0, notify("\\_SB.PWRB", 0x80)))])
    }
    fn eng() -> Engine<Mock> { let t = table(dsdt()); Engine::start(&[&t], &fadt(), Mock::default()) }

    #[test]
    fn c3125_prepare_s5_evaluates_the_package_and_runs_pts() {
        // Name(_S5_, Package(4){7, 7, 0, 0}); Name(PTSV, 0); Method(_PTS, 1){ Store(Arg0, PTSV) }
        let body = cat(&[
            dsdt(),
            name("_S5_", vec![0x12, 0x08, 0x04, 0x0A, 0x07, 0x0A, 0x07, 0x00, 0x00]),
            name("PTSV", byte(0)),
            method("_PTS", 1, vec![0x70, 0x68, b'P', b'T', b'S', b'V']),
        ]);
        let t = table(body);
        let mut e = Engine::start(&[&t], &fadt(), Mock::default());
        assert_eq!(e.prepare_s5(), Some((7, 7)));
        assert_eq!(int(e.it.eval_path("\\PTSV")), 5, "_PTS(5) rodou");
        assert!(e.log.iter().any(|l| l.contains("SLP_TYPa=7")));
        // sem _S5_: None (o kernel tenta a DSDT e, sem nada, as portas de emulador)
        let mut e2 = eng();
        assert_eq!(e2.prepare_s5(), None);
        assert!(!e2.volume_pins_ok(), "sem janela GPIO legivel/pinos: volume fica com o teclado do firmware");
    }

    #[test]
    fn start_opens_the_ec_with_reg_finds_devices_and_enables_hidd() {
        let mut e = eng();
        assert_eq!(int(e.it.eval_path("\\_SB.EC0_.ECOK")), 1, "_REG(3,1) tem de rodar: {:?}", e.log);
        let l = e.log.join("\n");
        assert!(l.contains("EC _REG(3,1) ok") && l.contains("HIDD") && l.contains("HDSM(1)=1") && l.contains("PWRB"), "{l}");
        e.poll(); assert!(e.events.is_empty());
    }
    #[test]
    fn ec_query_runs_the_q_method_and_the_notify_becomes_a_power_press() {
        let mut e = eng();
        e.it.host.hw.q.push_back(0x05);
        e.poll();
        assert_eq!(e.events, [Btn::Power], "{:?}", e.ev);
        assert!(e.ev.iter().any(|x| x.contains("EC Q05")));
    }
    #[test]
    fn hidd_notify_c0_calls_hdem_and_maps_keys() {
        let mut e = eng();
        e.it.host.hw.q.push_back(0x06);
        e.poll(); assert_eq!(e.events, [Btn::Power], "{:?}", e.ev); // HDEM = 0xCE
        e.events.clear();
        e.it.call_path("\\_SB.HIDD.HVAL", &[]).ok(); // so garante que o metodo existe; troca o valor pelo overlay do AML:
        // muda HVAL via Store AML nao e necessario: substitui o codigo recarregando com outro valor
        let t = table(cat(&[scope("\\_SB", device("HIDD", cat(&[name("_HID", cat(&[vec![0x0D], b"INT33D5\0".to_vec()])), method("HDEM", 0, vec![0xA4, 0x0A, 0xC4])]))),
            scope("\\_SB", device("EC0_", cat(&[name("_HID", dword(0x090C_D041)), method("_Q06", 0, notify("\\_SB.HIDD", 0xC0))])))]));
        let mut e2 = Engine::start(&[&t], &fadt(), Mock::default());
        e2.it.host.hw.q.push_back(0x06); e2.poll();
        assert_eq!(e2.events, [Btn::VolUp]);
    }
    #[test]
    fn level_gpe_runs_its_method_and_the_status_bit_is_cleared() {
        let mut e = eng();
        e.it.host.hw.gpe[2] = 0x01; // GPE 0x10
        e.poll();
        assert_eq!(e.events, [Btn::Power], "{:?}", e.ev);
        assert_eq!(e.it.host.hw.gpe[2], 0, "status limpo por escrita de 1");
        // nao escreve nunca nos registradores de ENABLE (metade alta do bloco)
        assert!(e.it.host.hw.io_log.iter().all(|&(p, w, _)| !w || !(0x1884..0x1888).contains(&p) && !(0x1802..0x1804).contains(&p)));
    }
    #[test]
    fn fixed_power_button_in_pm1_is_reported_and_acknowledged() {
        let mut e = eng();
        e.it.host.hw.pm1 = 0x0100; e.poll();
        assert_eq!(e.events, [Btn::Power]);
        assert_eq!(e.it.host.hw.pm1 & 0x0100, 0);
    }
    #[test]
    fn pending_status_at_start_is_cleared_without_running_methods_and_a_storm_is_muted() {
        let mut m = Mock::default(); m.gpe[2] = 0x01; m.pm1 = 0x0100;
        let t = table(dsdt());
        let mut e = Engine::start(&[&t], &fadt(), m);
        assert!(e.events.is_empty() && e.it.host.hw.gpe[2] == 0 && e.it.host.hw.pm1 == 0);
        assert!(e.log.iter().any(|l| l.contains("GPE0_STS=00000100") || l.contains("GPE0_STS=")));
        for _ in 0..80 { e.it.host.hw.gpe[2] = 1; e.poll(); }
        assert!(e.events.len() <= 41, "tempestade limitada: {}", e.events.len());
        assert!(e.ev.iter().any(|l| l.contains("tempestade")));
    }
    #[test]
    fn dead_ec_is_disabled_instead_of_hanging() {
        let mut m = Mock::default(); m.ec_dead = true;
        let t = table(dsdt());
        let mut e = Engine::start(&[&t], &fadt(), m);
        assert!(e.log.iter().any(|l| l.contains("EC sem resposta")));
        for _ in 0..5 { e.poll(); }
    }
    #[test]
    fn passive_gpio_detector_logs_a_pad_level_change_and_mutes_noisy_pads() {
        let mut e = eng();
        assert!(e.log.iter().any(|l| l.starts_with("GPIO:")));
        let a = 0xFDAE_0000u64 + 0x400 + 16 * 7;
        // C3.132: uma comunidade de GPIO por segundo (rodizio de 3): uma volta completa = 3 rodadas de 1 s
        let cycle = |e: &mut Engine<Mock>| for _ in 0..3 { e.it.host.hw.t += 1000; e.poll(); };
        e.it.host.hw.mem.insert(a, 0x2); // nivel 1
        cycle(&mut e);
        assert!(e.ev.iter().any(|l| l.starts_with("pino E7 0->1")), "{:?}", e.ev);
        for i in 0..12 { e.it.host.hw.mem.insert(a, if i % 2 == 0 { 0 } else { 2 }); cycle(&mut e); }
        assert!(e.ev.iter().any(|l| l.contains("E7 ruidoso")));
    }

    #[test]
    fn aei_gpio_interrupt_pin_is_watched_and_its_event_method_runs_on_the_active_edge() {
        let name_s = b"\\_SB.PCI0.GPI0\0".to_vec();
        let mut d = vec![0x8C, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 23, 0, 0, 25, 0, 0, 0, 0, 0, 10, 0];
        d.extend(&name_s);
        let l = (d.len() - 3) as u16; d[1..3].copy_from_slice(&l.to_le_bytes());
        d.extend([0x79, 0x00]);
        let aei = name("_AEI", cat(&[vec![0x11], pk(cat(&[byte(d.len() as u8), d]))]));
        let gpi0 = device("GPI0", cat(&[name("_HID", cat(&[vec![0x0D], b"INT344B\0".to_vec()])), aei, method("_E0A", 0, notify("\\_SB.PWRB", 0x80))]));
        let t = table(cat(&[scope("\\_SB", cat(&[device("PWRB", name("_HID", dword(0x0C0C_D041))), device("PCI0", gpi0)]))]));
        let mut m = Mock::default();
        let a = 0xFDAF_0000u64 + 0x400 + 16 * 10;
        m.mem.insert(a, 0x2); // nivel alto = solto (ativo em baixa)
        let mut e = Engine::start(&[&t], &fadt(), m);
        let l = e.log.join("\n");
        assert!(l.contains("_AEI:") && l.contains("1 pinos") && l.contains("p10 F10"), "{l}");
        e.poll(); assert!(e.events.is_empty());
        e.it.host.hw.mem.insert(a, 0x0); // aperta: nivel cai
        e.poll();
        assert_eq!(e.events, [Btn::Power], "{:?}", e.ev);
        e.events.clear();
        e.it.host.hw.mem.insert(a, 0x2); e.poll(); // solta: transicao inativa, nao dispara
        assert!(e.events.is_empty(), "{:?}", e.ev);
    }

    #[test]
    fn acpi_mode_handoff_writes_only_the_fadt_commands_and_waits_for_sci_en() {
        let mut e = eng();
        assert!(e.log.iter().any(|l| l.contains("SCI_EN=0")));
        let m = e.set_acpi_mode(true);
        assert!(m.contains("SCI_EN=1") && m.contains("escrito"), "{m}");
        assert!(e.it.host.hw.io_log.iter().any(|&(p, w, v)| p == 0xB2 && w && v == 0xA0));
        assert!(e.set_acpi_mode(true).contains("ja estava"));
        let m = e.set_acpi_mode(false);
        assert!(m.contains("SCI_EN=0"), "{m}");
        assert!(e.it.host.hw.io_log.iter().filter(|&&(p, w, _)| p == 0xB2 && w).all(|&(_, _, v)| v == 0xA0 || v == 0xA1));
    }
}

// ---------------- driver de bateria (battery) ----------------
mod bateria {
    use super::*;
    use crate::battery::*;
    use crate::engine::Hw;

    /// EC simulado (comandos 0x80/0x81 de leitura/escrita) com relogio controlavel; qualquer porta fora do EC e recusada.
    #[derive(Default)]
    struct Mock { out: Option<u8>, st: u8, addr: u8, ecregs: Vec<u8>, t: u64, ec_dead: bool, ports: Vec<u16> }
    impl Hw for Mock {
        fn io(&mut self, port: u16, _w: u8, write: Option<u32>) -> Option<u32> {
            self.ports.push(port);
            if self.ecregs.is_empty() { self.ecregs = vec![0; 256]; }
            match (port, write) {
                (0x66, None) => Some(if self.ec_dead { 0xFF } else { self.out.is_some() as u32 }),
                (0x62, None) => Some(self.out.take().unwrap_or(0) as u32),
                (0x66, Some(c)) => { self.st = match c { 0x80 => 1, 0x81 => 2, _ => 0 }; Some(0) }
                (0x62, Some(v)) => { match self.st { 1 => { self.out = Some(self.ecregs[v as usize]); self.st = 0 } 2 => { self.addr = v as u8; self.st = 3 } 3 => { self.ecregs[self.addr as usize] = v as u8; self.st = 0 } _ => {} } Some(0) }
                _ => None,
            }
        }
        fn mem(&mut self, _a: u64, _b: u32, w: Option<u64>) -> Option<u64> { if w.is_none() { Some(0) } else { None } }
        fn now_ms(&mut self) -> u64 { self.t }
    }
    // registradores do EC usados pelo AML de teste
    const ACPW: usize = 0; const BSTA: usize = 1; const RATE: usize = 2; const REM: usize = 3; const VOLT: usize = 4; const PRES: usize = 5;

    fn field_list() -> Vec<u8> {
        let mut v = Vec::new();
        for n in ["ACPW", "BSTA", "RATE", "REM_", "VOLT", "PRES"] { v.extend_from_slice(n.as_bytes()); v.push(8); }
        v
    }
    fn ec() -> Vec<u8> {
        device("EC0_", cat(&[
            name("_HID", dword(0x090C_D041)),
            cat(&[vec![0x5B, 0x80], nm("ECOR"), vec![0x03], vec![0x0A, 0x00], vec![0x0B, 0x00, 0x01]]),
            cat(&[vec![0x5B, 0x81], pk(cat(&[nm("ECOR"), vec![0x01], field_list()]))]),
            method("_REG", 2, vec![]),
        ]))
    }
    fn pkg(items: Vec<Vec<u8>>) -> Vec<u8> { cat(&[vec![0x12], pk(cat(&[vec![items.len() as u8], cat(&items)]))]) }
    fn bat(n: &str, hid: Vec<u8>, bif: Vec<u8>) -> Vec<u8> {
        device(n, cat(&[hid, method("_STA", 0, cat(&[vec![0xA0], pk(cat(&[vec![0x92, 0x93], nm("\\_SB.EC0_.PRES"), vec![0x00], vec![0xA4, 0x0A, 0x1F]])), vec![0xA1], pk(vec![0xA4, 0x0A, 0x0F])])),
            bif,
            method("_BST", 0, cat(&[vec![0xA4], pkg(vec![nm("\\_SB.EC0_.BSTA"), nm("\\_SB.EC0_.RATE"), nm("\\_SB.EC0_.REM_"), nm("\\_SB.EC0_.VOLT")])]))]))
    }
    fn bif(design: u8, full: u8) -> Vec<u8> { method("_BIF", 0, cat(&[vec![0xA4], pkg(vec![byte(1), byte(design), byte(full), byte(1), dword(12000)])])) }
    fn ac() -> Vec<u8> { device("ADP1", cat(&[name("_HID", cat(&[vec![0x0D], b"ACPI0003\0".to_vec()])), method("_PSR", 0, cat(&[vec![0xA4], nm("\\_SB.EC0_.ACPW")]))])) }
    fn hid_pnp() -> Vec<u8> { name("_HID", dword(0x0A0C_D041)) }
    fn hid_str(s: &str) -> Vec<u8> { name("_HID", cat(&[vec![0x0D], format!("{}\0", s).into_bytes()])) }
    fn driver_with(bats: Vec<Vec<u8>>, with_ac: bool) -> BatteryDriver<Mock> {
        let mut items = vec![ec()];
        items.extend(bats);
        if with_ac { items.push(ac()); }
        let t = table(scope("\\_SB", cat(&items)));
        let mut hw = Mock::default();
        hw.ecregs = vec![0; 256];
        hw.ecregs[PRES] = 1;
        BatteryDriver::probe(&[&t], hw)
    }
    fn set(d: &mut BatteryDriver<Mock>, ac: u8, state: u8, rate: u8, rem: u8, volt: u8) {
        let r = &mut d.it.host.hw.ecregs; r[ACPW] = ac; r[BSTA] = state; r[RATE] = rate; r[REM] = rem; r[VOLT] = volt;
    }
    fn advance(d: &mut BatteryDriver<Mock>, ms: u64) -> bool { d.it.host.hw.t += ms; d.poll() }

    #[test]
    fn reads_percent_state_and_ac_from_the_ec_through_aml() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        // o EC nasce zerado: leitura invalida (nunca um "0%" falso)
        assert!(d.reading.is_none(), "{}", d.report(2000));
        set(&mut d, 0, 1, 20, 77, 12);
        assert!(advance(&mut d, 11_000));
        let r = d.reading.clone().expect("lida");
        assert_eq!((r.pct, r.state, r.ac, r.full, r.design, r.rate, r.volt_mv, r.count), (77, PowerState::Discharging, Some(false), 100, 100, 20, 12, 1), "{}", d.report(2000));
        assert_eq!(d.icon(), Some((77, false)));
        assert_eq!(r.minutes, Some(77 * 60 / 20));
        assert!(d.report(2000).contains("bateria BAT1"), "{}", d.report(2000));
    }

    #[test]
    fn plugging_the_charger_changes_the_icon_at_once_and_rereads_bst_after_the_firmware_delay() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        set(&mut d, 0, 1, 20, 40, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((40, false)));
        // liga a tomada, mas o `_BST` ainda diz "descarregando" (atraso do firmware): o icone ja mostra o raio
        set(&mut d, 1, 1, 20, 40, 12);
        assert!(advance(&mut d, 2_100));
        assert_eq!(d.reading.as_ref().unwrap().state, PowerState::Idle);
        assert_eq!(d.icon(), Some((40, true)), "tomada ligada nunca pisca vermelho");
        // o firmware acorda: o _BST relido 1,5 s depois mostra carregando
        set(&mut d, 1, 2, 30, 41, 12);
        advance(&mut d, 1_600);
        assert_eq!(d.reading.as_ref().unwrap().state, PowerState::Charging);
        // desliga a tomada com o _BST ainda dizendo "carregando": descarregando na hora
        set(&mut d, 0, 2, 30, 41, 12);
        advance(&mut d, 2_100);
        assert_eq!(d.reading.as_ref().unwrap().state, PowerState::Discharging);
        assert_eq!(d.icon(), Some((41, false)));
    }

    #[test]
    fn full_on_ac_and_idle_below_full() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        set(&mut d, 1, 0, 0, 100, 12);
        advance(&mut d, 11_000);
        assert_eq!((d.reading.as_ref().unwrap().state, d.icon()), (PowerState::Full, Some((100, true))));
        set(&mut d, 1, 0, 0, 80, 12);
        advance(&mut d, 11_000);
        assert_eq!((d.reading.as_ref().unwrap().state, d.icon()), (PowerState::Idle, Some((80, true))));
    }

    #[test]
    fn no_adapter_falls_back_to_the_bst_flags() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], false);
        set(&mut d, 0, 2, 30, 55, 12);
        advance(&mut d, 11_000);
        let r = d.reading.clone().unwrap();
        assert_eq!((r.state, r.ac), (PowerState::Charging, None), "{}", d.report(2000));
        set(&mut d, 0, 1, 30, 54, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.reading.as_ref().unwrap().state, PowerState::Discharging);
    }

    #[test]
    fn finds_the_surface_go_3_hid_the_cid_and_a_bare_bst() {
        for (hid, by_id) in [(hid_str("MSHW0146"), true), (hid_str("PNP0C0A"), true), (name("_CID", cat(&[vec![0x0D], b"PNP0C0A\0".to_vec()])), true), (vec![], false)] {
            let mut d = driver_with(vec![bat("BAT1", hid, bif(100, 100))], true);
            set(&mut d, 0, 1, 20, 60, 12);
            advance(&mut d, 11_000);
            assert_eq!(d.icon(), Some((60, false)), "{}", d.report(2000));
            assert_eq!(d.report(2000).contains("so por _BST"), !by_id, "{}", d.report(2000));
        }
    }

    #[test]
    fn uses_bix_when_present_and_design_when_the_full_capacity_is_unknown() {
        let bix = method("_BIX", 0, cat(&[vec![0xA4], pkg(vec![byte(0), byte(1), byte(200), byte(100), byte(1), byte(1)])]));
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bix)], true);
        set(&mut d, 0, 1, 20, 50, 12);
        advance(&mut d, 11_000);
        let r = d.reading.clone().unwrap();
        assert_eq!((r.pct, r.full, r.design), (50, 100, 200), "cheia (100) manda, nao o projeto (200)");
        // BIF com a capacidade da ultima carga desconhecida (0xFFFFFFFF): usa a de projeto
        let unk = method("_BIF", 0, cat(&[vec![0xA4], pkg(vec![byte(1), byte(200), dword(0xFFFF_FFFF), byte(1), dword(12000)])]));
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), unk)], true);
        set(&mut d, 0, 1, 20, 100, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.reading.as_ref().map(|r| (r.pct, r.full)), Some((50, 200)));
    }

    #[test]
    fn sums_two_batteries_and_ignores_a_bad_one() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100)), bat("BAT2", hid_pnp(), bif(100, 100))], true);
        set(&mut d, 0, 1, 20, 60, 12);
        advance(&mut d, 11_000);
        let r = d.reading.clone().unwrap();
        assert_eq!((r.pct, r.count, r.full, r.remaining), (60, 2, 200, 120));
        // sem capacidade conhecida: a bateria e ignorada, a outra continua valendo
        let none = method("_BIF", 0, cat(&[vec![0xA4], pkg(vec![byte(1), dword(0xFFFF_FFFF), dword(0xFFFF_FFFF), byte(1), dword(12000)])]));
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100)), bat("BAT2", hid_pnp(), none)], true);
        set(&mut d, 0, 1, 20, 60, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.reading.as_ref().map(|r| (r.pct, r.count)), Some((60, 1)));
    }

    #[test]
    fn battery_absent_hides_the_icon_and_returns_when_inserted() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        set(&mut d, 0, 1, 20, 60, 12);
        advance(&mut d, 11_000);
        assert!(d.icon().is_some());
        d.it.host.hw.ecregs[PRES] = 0;
        set(&mut d, 0, 0, 0, 0, 0); // bateria retirada: o EC tambem zera os dados
        assert!(advance(&mut d, 11_000));
        assert!(d.icon().is_none() && d.summary().contains("sem bateria"), "{}", d.summary());
        d.it.host.hw.ecregs[PRES] = 1;
        set(&mut d, 0, 1, 20, 60, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((60, false)));
    }

    #[test]
    fn sta_says_absent_but_bst_has_valid_data_so_the_icon_is_shown() {
        // caso do Surface Go real: `_STA` = 0x0F (o AML roda sem parte do ambiente), mas o `_BST` e valido
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        d.it.host.hw.ecregs[PRES] = 0;
        set(&mut d, 0, 1, 20, 70, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((70, false)), "{}", d.report(2000));
        assert!(d.report(2000).contains("diz ausente"), "{}", d.report(2000));
        assert!(d.report(2000).contains("acessos do _STA0"), "{}", d.report(2000));
        assert!(d.ec_report().contains("despejo 1") && d.aml_report().contains("_STA ("), "{}{}", d.ec_report(), d.aml_report());
    }

    #[test]
    fn dead_ec_never_shows_a_fake_zero_percent() {
        let t = table(scope("\\_SB", cat(&[ec(), bat("BAT1", hid_pnp(), bif(100, 100)), ac()])));
        let mut hw = Mock::default();
        hw.ec_dead = true;
        let mut d = BatteryDriver::probe(&[&t], hw);
        assert!(d.reading.is_none(), "{}", d.report(2000));
        assert!(d.report(2000).contains("EC sem resposta"), "{}", d.report(2000));
        advance(&mut d, 11_000);
        assert!(d.icon().is_none());
    }

    #[test]
    fn isolated_failures_keep_the_last_reading_but_three_in_a_row_hide_it() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        set(&mut d, 0, 1, 20, 60, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((60, false)));
        set(&mut d, 0, 0, 0, 0, 0); // EC devolve tudo zero
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((60, false)), "1a falha: segura");
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((60, false)), "2a falha: segura");
        assert!(advance(&mut d, 11_000));
        assert!(d.icon().is_none(), "3a falha: some");
        set(&mut d, 0, 1, 20, 59, 12);
        advance(&mut d, 11_000);
        assert_eq!(d.icon(), Some((59, false)), "voltou");
    }

    #[test]
    fn only_the_ec_ports_are_touched() {
        let mut d = driver_with(vec![bat("BAT1", hid_pnp(), bif(100, 100))], true);
        set(&mut d, 0, 1, 20, 60, 12);
        advance(&mut d, 11_000);
        assert!(d.it.host.hw.ports.iter().all(|&p| p == 0x62 || p == 0x66), "o driver de bateria so fala com o EC");
    }

    // ---- funcoes puras ----
    fn u(state: u32, rate: u32, rem: u32, volt: u32, design: u32, full: u32) -> (Info, Bst) { (Info { design, full, ..Default::default() }, Bst { state, rate, remaining: rem, volt }) }

    #[test]
    fn evaluate_rejects_garbage_and_never_invents_a_percentage() {
        assert_eq!(evaluate(&[u(1, 5, 0xFFFF_FFFF, 12000, 100, 100)], None), Err("restante desconhecido"));
        assert_eq!(evaluate(&[u(0, 0, 0, 0, 100, 100)], None), Err("leitura toda zerada (EC mudo?)"));
        assert_eq!(evaluate(&[u(1, 5, 50, 12000, 0, 0)], None), Err("capacidade desconhecida"));
        assert_eq!(evaluate(&[u(1, 5, 500, 12000, 100, 100)], None), Err("restante maior que o dobro da capacidade"));
        assert_eq!(evaluate(&[], None), Err("sem bateria"));
        // 0% de verdade (tensao presente) e aceito
        assert_eq!(evaluate(&[u(1, 5, 0, 3000, 100, 100)], Some(false)).map(|r| r.pct), Ok(0));
        // restante um pouco acima da capacidade: limita em 100
        assert_eq!(evaluate(&[u(0, 0, 103, 12000, 100, 100)], Some(true)).map(|r| (r.pct, r.state)), Ok((100, PowerState::Full)));
    }

    #[test]
    fn evaluate_handles_negative_rate_critical_flag_and_time_limits() {
        let r = evaluate(&[u(5, (-30i32) as u32, 60, 12000, 100, 100)], None).unwrap();
        assert_eq!((r.state, r.critical, r.rate, r.minutes), (PowerState::Discharging, true, 30, Some(120)));
        let r = evaluate(&[u(1, 1, 90, 12000, 100, 100)], None).unwrap();
        assert_eq!(r.minutes, None, "mais de 48 h: implausivel");
        let r = evaluate(&[u(2, 50, 40, 12000, 100, 100)], Some(true)).unwrap();
        assert_eq!((r.state, r.minutes), (PowerState::Charging, Some(72)));
        let r = evaluate(&[u(1, 0xFFFF_FFFF, 40, 12000, 100, 100)], None).unwrap();
        assert_eq!((r.rate, r.minutes), (0, None));
    }

    #[test]
    fn smoothing_blocks_noise_in_the_direction_of_the_state_only() {
        let base = evaluate(&[u(1, 5, 50, 12000, 100, 100)], Some(false)).unwrap();
        let mut up = evaluate(&[u(1, 5, 51, 12000, 100, 100)], Some(false)).unwrap();
        smooth(Some(&base), &mut up); assert_eq!(up.pct, 50, "descarregando nao sobe por 1");
        let mut up3 = evaluate(&[u(1, 5, 53, 12000, 100, 100)], Some(false)).unwrap();
        smooth(Some(&base), &mut up3); assert_eq!(up3.pct, 53, "3 pontos ou mais: recalibracao");
        let mut down = evaluate(&[u(1, 5, 49, 12000, 100, 100)], Some(false)).unwrap();
        smooth(Some(&base), &mut down); assert_eq!(down.pct, 49);
        let chg = evaluate(&[u(2, 5, 50, 12000, 100, 100)], Some(true)).unwrap();
        let mut d = evaluate(&[u(2, 5, 49, 12000, 100, 100)], Some(true)).unwrap();
        smooth(Some(&chg), &mut d); assert_eq!(d.pct, 50, "carregando nao desce por 1");
        let mut other = evaluate(&[u(1, 5, 52, 12000, 100, 100)], Some(false)).unwrap();
        smooth(Some(&chg), &mut other); assert_eq!(other.pct, 52, "mudou de estado: sem filtro");
    }

    #[test]
    fn icon_levels_match_the_status_bar_spec() {
        let r = |pct: u8, state| Reading { pct, state, ac: None, critical: false, minutes: None, volt_mv: 0, rate: 0, remaining: 0, full: 0, design: 0, count: 1, unit_mah: false, design_mv: 0, cycles: None };
        assert_eq!(r(30, PowerState::Discharging).icon(), (30, false));
        assert_eq!(r(30, PowerState::Charging).icon(), (30, true));
        assert_eq!(r(30, PowerState::Idle).icon(), (30, true));
        assert_eq!(r(100, PowerState::Full).icon(), (100, true), "carregada com a tomada ligada: raio");
        assert_eq!(r(100, PowerState::Discharging).icon(), (100, false));
    }
}

#[cfg(test)]
mod c25_saude {
    use crate::battery::*;
    const U: u64 = 0xFFFF_FFFF;

    #[test]
    fn bix_e_bif_dao_unidade_tensao_e_ciclos() {
        // _BIX do Surface Go (mWh): revisao 0, unidade 0, projeto 27500, cheia 25300, tecnologia 1, 7660 mV, ..., ciclos 142
        let bix = [0, 0, 27_500, 25_300, 1, 7_660, 1_375, 275, 142, 100, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0];
        let i = Info::parse(&bix, true).unwrap();
        assert_eq!((i.design, i.full, i.unit_mah, i.design_mv, i.cycles), (27_500, 25_300, false, 7_660, Some(142)));
        // ciclos "desconhecido" (0xFFFFFFFF) e _BIF sem ciclos (mAh)
        let mut b2 = bix; b2[8] = U;
        assert_eq!(Info::parse(&b2, true).unwrap().cycles, None);
        let bif = [1, 3_600, 3_300, 1, 7_600, 360, 100, 1, 1, 0, 0, 0, 0];
        let j = Info::parse(&bif, false).unwrap();
        assert_eq!((j.design, j.full, j.unit_mah, j.design_mv, j.cycles), (3_600, 3_300, true, 7_600, None));
        assert!(Info::parse(&[0, 1], false).is_none());
    }

    #[test]
    fn saude_potencia_e_energia_em_mwh() {
        let mwh = Info { design: 27_500, full: 25_300, unit_mah: false, design_mv: 7_660, cycles: Some(142) };
        let r = evaluate(&[(mwh, Bst { state: 1, rate: 5_200, remaining: 18_000, volt: 7_900 })], Some(false)).unwrap();
        assert_eq!(r.health_pct(), Some(92));
        assert_eq!(r.power_mw(), Some(5_200));
        assert_eq!(r.cycles, Some(142));
        assert_eq!(r.to_mwh(r.remaining), 18_000);
        // em mAh: taxa vira corrente; potencia = mA x V
        let mah = Info { design: 3_600, full: 3_300, unit_mah: true, design_mv: 7_600, cycles: None };
        let r = evaluate(&[(mah, Bst { state: 1, rate: 600, remaining: 2_000, volt: 8_000 })], Some(false)).unwrap();
        assert_eq!(r.power_mw(), Some(4_800));
        assert_eq!(r.to_mwh(2_000), 15_200, "pela tensao de projeto");
        assert_eq!(r.health_pct(), Some(92));
        // sem projeto: sem saude; taxa 0 ou desconhecida: sem potencia
        let r = evaluate(&[(Info { full: 3_000, ..Default::default() }, Bst { state: 2, rate: 0, remaining: 1_000, volt: 7_500 })], Some(true)).unwrap();
        assert_eq!(r.health_pct(), None, "sem projeto, saude desconhecida (e nao 100% falso)");
        assert_eq!(r.power_mw(), None);
    }
}
