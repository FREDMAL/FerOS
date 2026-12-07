use super::*;

fn reg() -> Registry { let mut r = Registry::new(); r.register("toque", Tier::Essential); r.register("usb", Tier::Experimental); r }

#[test]
fn clean_runs_keep_everything_allowed() {
    let mut r = reg();
    for i in 0..50 { assert_eq!(r.report("usb", i * 100, 20, true, "x"), None); }
    assert!(r.allowed("usb", 6000) && r.health("usb", 6000) == Health::Ok);
}

#[test]
fn three_problems_in_a_minute_quarantine_an_experimental_driver_and_requests_are_refused() {
    let mut r = reg();
    assert_eq!(r.report("usb", 1000, 2500, true, "lista"), None);
    assert_eq!(r.health("usb", 1001), Health::Degraded);
    assert_eq!(r.report("usb", 5000, 10, false, "lista"), None);
    let ev = r.report("usb", 9000, 8000, false, "foto").unwrap();
    assert!(matches!(ev, Event::Quarantined { name: "usb", secs: 30, .. }));
    assert!(!r.allowed("usb", 9001) && r.health("usb", 9001) == Health::Quarantined);
    assert_eq!(r.quarantine_left_s("usb", 9001), 30);
    assert!(r.allowed("toque", 9001), "os essenciais não são afetados");
}

#[test]
fn old_problems_expire_so_slow_but_rare_hiccups_never_quarantine() {
    let mut r = reg();
    for k in 0..10u64 { assert_eq!(r.report("usb", k * 70_000, 3000, true, "x"), None); }
    assert!(r.allowed("usb", 700_000));
}

#[test]
fn release_puts_the_driver_on_probation_and_the_next_problem_doubles_the_quarantine() {
    let mut r = reg();
    for t in [1000, 2000, 3000] { r.report("usb", t, 10, false, "x"); }
    assert!(!r.allowed("usb", 4000));
    assert!(r.tick(20_000).is_empty());
    assert_eq!(r.tick(33_000), [Event::Released { name: "usb" }]);
    assert!(r.allowed("usb", 33_001));
    // um único problema na prova já volta para a quarentena, agora com 60 s
    let ev = r.report("usb", 34_000, 9000, true, "foto").unwrap();
    assert!(matches!(ev, Event::Quarantined { secs: 60, .. }));
    r.tick(95_000);
    let ev = r.report("usb", 96_000, 10, false, "x").unwrap();
    assert!(matches!(ev, Event::Quarantined { secs: 120, .. }));
}

#[test]
fn clean_runs_after_probation_forgive_the_history() {
    let mut r = reg();
    for t in [1000, 2000, 3000] { r.report("usb", t, 10, false, "x"); }
    r.tick(40_000);
    for i in 0..CLEAN_TO_FORGIVE as u64 { assert_eq!(r.report("usb", 41_000 + i, 10, true, "x"), None); }
    assert_eq!(r.health("usb", 50_000), Health::Ok);
    // perdoado: voltou ao nível 0 (30 s)
    for t in [60_000, 61_000, 62_000] { let ev = r.report("usb", t, 10, false, "x"); if t == 62_000 { assert!(matches!(ev, Some(Event::Quarantined { secs: 30, .. }))); } }
}

#[test]
fn essential_drivers_are_never_quarantined_only_recorded() {
    let mut r = reg();
    for t in 0..20u64 { assert_eq!(r.report("toque", t * 100, 5000, false, "i2c"), None); }
    assert!(r.allowed("toque", 3000));
    assert_eq!(r.health("toque", 3000), Health::Degraded);
    let txt = r.report_text(3000);
    assert!(txt.contains("-- ESSENCIAIS --") && txt.contains("toque: com problemas recentes") && txt.contains("20 falhas"));
}

#[test]
fn quarantine_length_is_capped_and_the_report_shows_the_remaining_time() {
    let mut r = reg();
    let mut now = 0u64;
    let mut last = 0;
    for _ in 0..12 {
        for k in 0..3 { r.report("usb", now + k, 10, false, "x"); }
        last = r.quarantine_left_s("usb", now + 3);
        now += 1_000_000;
        r.tick(now);
    }
    assert_eq!(last, MAX_QUARANTINE_MS / 1000);
    let mut r2 = reg();
    for t in [1000, 2000, 3000] { r2.report("usb", t, 10, false, "lista"); }
    assert!(r2.report_text(4000).contains("usb: QUARENTENA (29 s)"));
}

#[test]
fn unknown_names_are_allowed_and_ignored() {
    let mut r = reg();
    assert!(r.allowed("nada", 0));
    assert_eq!(r.report("nada", 0, 9999, false, "x"), None);
}
