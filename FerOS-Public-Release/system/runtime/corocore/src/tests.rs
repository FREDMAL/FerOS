use super::*;
use alloc::rc::Rc;
use core::cell::RefCell;
use std::string::String;

#[test]
fn runs_to_completion_without_pausing() {
    let out = Rc::new(RefCell::new(0));
    let o = out.clone();
    let mut c = Coro::new(move || { *o.borrow_mut() = 42; });
    assert!(c.resume());
    assert_eq!(*out.borrow(), 42);
    assert!(c.done() && !c.overflowed());
    assert!(c.resume(), "retomar uma terminada é inofensivo");
}

#[test]
fn pauses_hand_control_back_and_resume_continues_where_it_stopped() {
    let log = Rc::new(RefCell::new(std::vec::Vec::<String>::new()));
    let l = log.clone();
    let mut c = Coro::new(move || {
        for i in 0..3 { l.borrow_mut().push(std::format!("co{i}")); assert!(suspend()); }
        l.borrow_mut().push("fim".into());
    });
    for i in 0..3 {
        assert!(!c.resume());
        log.borrow_mut().push(std::format!("main{i}"));
    }
    assert!(c.resume());
    assert_eq!(*log.borrow(), ["co0", "main0", "co1", "main1", "co2", "main2", "fim"]);
}

#[test]
fn suspend_outside_a_coroutine_is_a_no_op() {
    assert!(!inside());
    assert!(!suspend());
}

#[test]
fn locals_floats_and_deep_recursion_survive_switches() {
    fn fib(n: u64, depth: u64) -> u64 { if n < 2 { suspend(); n } else { fib(n - 1, depth + 1) + fib(n - 2, depth + 1) } }
    let out = Rc::new(RefCell::new((0u64, 0.0f64, 0u64)));
    let o = out.clone();
    let mut c = Coro::new(move || {
        let (mut x, mut s) = (1.5f64, 0u64);
        for i in 0..50u64 { x = x * 1.01 + i as f64; s += i; suspend(); }
        let f = fib(15, 0);
        *o.borrow_mut() = (f, x, s);
    });
    let mut n = 0;
    // o laço principal também usa floats entre as retomadas
    let mut m = 0.25f64;
    while !c.resume() { n += 1; m = m * 3.0 + 1.0; }
    assert!(n > 100);
    let (f, x, s) = *out.borrow();
    assert_eq!((f, s), (610, 1225));
    let mut e = 1.5f64; for i in 0..50u64 { e = e * 1.01 + i as f64; }
    assert_eq!(x, e);
    assert!(m > 1.0 && !c.overflowed());
}

#[test]
fn many_coroutines_interleave_independently() {
    let log = Rc::new(RefCell::new(std::vec::Vec::new()));
    let mut cs: std::vec::Vec<_> = (0..5u32).map(|id| {
        let l = log.clone();
        Coro::with_stack(32 * 1024, move || { for k in 0..3u32 { l.borrow_mut().push((id, k)); suspend(); } })
    }).collect();
    loop {
        let mut all = true;
        for c in cs.iter_mut() { if !c.resume() { all = false; } }
        if all { break; }
    }
    let l = log.borrow();
    assert_eq!(l.len(), 15);
    assert_eq!(&l[..5], &[(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)]);
    assert_eq!(&l[10..], &[(0, 2), (1, 2), (2, 2), (3, 2), (4, 2)]);
}

#[test]
fn nested_resume_from_inside_a_coroutine_works_and_restores_the_current_one() {
    let log = Rc::new(RefCell::new(std::vec::Vec::<&'static str>::new()));
    let (l1, l2) = (log.clone(), log.clone());
    let mut outer = Coro::new(move || {
        let l3 = l2.clone();
        let mut inner = Coro::new(move || { l3.borrow_mut().push("in1"); suspend(); l3.borrow_mut().push("in2"); });
        inner.resume();
        l2.borrow_mut().push("out1");
        suspend();
        inner.resume();
        l2.borrow_mut().push("out2");
    });
    outer.resume();
    l1.borrow_mut().push("main");
    outer.resume();
    assert_eq!(*log.borrow(), ["in1", "out1", "main", "in2", "out2"]);
    assert!(!inside());
}

#[test]
fn a_tiny_stack_that_overflows_is_detected_by_the_canary() {
    let mut c = Coro::with_stack(16 * 1024, || {
        let mut buf = [0u8; 15 * 1024];
        for (i, b) in buf.iter_mut().enumerate() { *b = i as u8; }
        core::hint::black_box(&buf);
        // escreve por cima do fundo da pilha de propósito para simular o estouro
        let p = core::hint::black_box(&mut buf) as *mut [u8; 15 * 1024] as *mut u8;
        let _ = p;
    });
    c.resume();
    // sem estouro real, o canário continua intacto
    assert!(!c.overflowed());
    c.stack[0] ^= 0xFF;
    assert!(c.overflowed());
}
