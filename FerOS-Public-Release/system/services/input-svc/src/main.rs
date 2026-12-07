//! **Toque e sensor de rotação em processo próprio** (C22). Até a C21 o driver do painel de toque (ELAN por I2C-HID)
//! e o do acelerômetro (Intel ISH) rodavam DENTRO da interface: uma leitura I2C que não voltasse ou um defeito no
//! driver travava ou derrubava a tela. Agora rodam aqui; a interface recebe eventos prontos (dedo, posição, rotação)
//! e, se este processo cair, ela continua (com mouse e teclado) e o recria.
//!
//! Privilégios: `CAP_PCI` (só os controladores I2C e o ISH da lista do kernel), `CAP_FS` (os diagnósticos em
//! `/downloads`) e `CAP_IPC`. Sem tela, sem disco, sem DMA.
#![no_std]
#![no_main]
#![allow(dead_code)]
extern crate alloc;

mod arq;
mod rot;
mod touch;

use alloc::string::String;
use alloc::vec::Vec;
use fer_rt::svc::{Handler, Server};
use fer_rt::svc_protocol::{input::*, Req};
use fer_rt::{println, sys};

fer_rt::entry!(main);

/// Teste (QEMU não tem painel I2C): um painel sintético que faz um gesto a cada 3 s: arrasta 60 relatórios a cada
/// 8 ms (meio segundo, como arrastar para desbloquear) e, nos gestos pares, NÃO manda "soltou" (como o painel do
/// Surface): quem solta é o tempo, aqui no serviço.
struct Fake { t0: u64, made: u32, sent: u32, reports: u32 }

struct Svc { touch: Option<touch::Touch>, dead: bool, down: bool, srv_events: Vec<Vec<u8>>, fake: Option<Fake> }

fn put_lines(area: &mut [u8], lines: &[String]) -> u32 {
    let t = lines.join("\n");
    let n = t.len().min(area.len());
    area[..n].copy_from_slice(&t.as_bytes()[..n]);
    n as u32
}

impl Handler for Svc {
    fn request(&mut self, r: Req, area: &mut [u8]) -> (i64, u32) {
        match r.op {
            OP_RESCAN => {
                let p = touch::init();
                if p.touch.is_none() && r.a == 1 {
                    self.fake = Some(Fake { t0: sys::time_ms(), made: 0, sent: 0, reports: 0 });
                    return (1, put_lines(area, &[String::from("painel de teste (sintetico): um gesto a cada 3 s")]));
                }
                self.touch = p.touch;
                self.dead = false;
                self.down = false;
                let mut lines = Vec::new();
                lines.push(p.summary.clone());
                lines.extend(p.log.into_iter().rev().take(20).rev());
                (self.touch.is_some() as i64, put_lines(area, &lines))
            }
            OP_RECOVER => {
                let mut log = Vec::new();
                let ok = match self.touch.as_mut() {
                    Some(t) => t.recover(&mut log),
                    None => { let p = touch::init(); log.push(alloc::format!("nova procura do painel: {}", p.summary)); self.touch = p.touch; self.touch.is_some() }
                };
                if ok { self.dead = false; self.down = false; if let Some(t) = self.touch.as_mut() { t.force_up(); } }
                (ok as i64, put_lines(area, &log))
            }
            OP_FORCE_UP => { if let Some(t) = self.touch.as_mut() { t.force_up(); } self.down = false; (0, 0) }
            _ => (-38, 0),
        }
    }
}

/// Põe um relatório no anel (se a interface estiver muito atrás, o mais velho se perde: ela junta os movimentos).
fn publish(t: *mut u8, down: bool, x: u16, y: u16, st: (u32, u32, u32, u32)) {
    use core::sync::atomic::{AtomicU32, Ordering};
    // SEGURANCA: página de folga da área (4 KiB): cabeçalho de 24 bytes e RING_N entradas de 8 bytes a partir de RING_AT
    unsafe {
        let w = &*(t as *const AtomicU32);
        let r = &*(t.add(4) as *const AtomicU32);
        let (wv, rv) = (w.load(Ordering::Relaxed), r.load(Ordering::Acquire));
        if wv.wrapping_sub(rv) >= RING_N { return; } // cheio: a interface parou de ler; descarta este
        let e = t.add(RING_AT + (wv % RING_N) as usize * 8);
        core::ptr::write_volatile(e, down as u8);
        core::ptr::write_volatile(e.add(2) as *mut u16, x);
        core::ptr::write_volatile(e.add(4) as *mut u16, y);
        for (k, v) in [st.0, st.1, st.2, st.3].into_iter().enumerate() { (*(t.add(8 + 4 * k) as *const AtomicU32)).store(v, Ordering::Relaxed); }
        w.store(wv.wrapping_add(1), Ordering::Release);
    }
}

/// C22.7: **sinal leve para a interface**: quando o dedo encosta (não a cada relatório: esses vão pelo anel), uma
/// mensagem vazia na porta "gui-acorda" tira a interface do sono na hora. Assim ela pode dormir mais quando nada
/// acontece (menos voltas por segundo, menos calor) sem atrasar o primeiro toque.
struct Wake { port: Option<fer_rt::kernel_kit::Port>, next_try: u64, pokes: u32 }
impl Wake {
    fn new() -> Wake { Wake { port: None, next_try: 0, pokes: 0 } }
    fn poke(&mut self, now: u64) {
        if self.port.is_none() && now >= self.next_try {
            self.port = fer_rt::kernel_kit::Port::find("gui-acorda").ok();
            self.next_try = now + 2000;
        }
        let Some(p) = self.port.as_ref() else { return };
        // nunca espera: fila cheia = a interface já tem o que acordá-la
        match p.write_etc(1, &[], fer_rt::kernel_kit::B_RELATIVE_TIMEOUT, 0) {
            Ok(()) => { self.pokes += 1; if self.pokes <= 3 { println!("[input-svc] toque: interface acordada pela porta ({}a vez)", self.pokes); } }
            Err(fer_rt::kernel_kit::KitErr::WouldBlock) | Err(fer_rt::kernel_kit::KitErr::TimedOut) => {}
            Err(_) => { self.port = None; }
        }
    }
}

fn main() -> u8 {
    let mut srv = Server::new();
    let mut svc = Svc { touch: None, dead: false, down: false, srv_events: Vec::new(), fake: None };
    let t0 = sys::time_ms();
    while !srv.has_area() && sys::time_ms().saturating_sub(t0) < 2000 { srv.poll(&mut svc); sys::sleep_ms(1); }
    println!("[input-svc] toque e sensor de rotacao em processo proprio (C22)");
    srv.hello("input-svc pronto");
    let mut rot = rot::Rotacao::init();
    let mut next_touch = 0u64;
    let mut last_has: Option<bool> = None;
    let mut next_rot = 0u64;
    let (mut last_rep, mut last_pos) = (0u64, (0u16, 0u16));
    // C22.7: leituras inteiras até este instante (depois de um relatório); fora disso, a consulta leve de 2 bytes
    let mut hot_until = 0u64;
    let mut wake = Wake::new();
    // C22.2: o toque passa na frente da interface (15) e de tudo o que não é tempo real: como o input_server do BeOS.
    // Na C22.1 ficava na prioridade normal (10): arrastando, a interface desenhava sem parar e o serviço esperava a vez,
    // os relatórios atrasavam e o dedo "soltava" no meio do arrasto para desbloquear. Dorme quase o tempo todo.
    match fer_rt::kernel_kit::set_thread_priority(0, fer_rt::kernel_kit::B_REAL_TIME_DISPLAY_PRIORITY) {
        Ok(_) => println!("[input-svc] toque na prioridade {} (acima da interface)", fer_rt::kernel_kit::B_REAL_TIME_DISPLAY_PRIORITY),
        Err(e) => println!("[input-svc] prioridade recusada ({:?})", e),
    }
    // C22.3: no processador reservado aos drivers (a interface desenha nos outros e nunca é interrompida por este)
    if let Some(m) = fer_rt::kernel_kit::driver_cpu_mask() {
        if fer_rt::kernel_kit::set_thread_affinity(0, m).is_ok() { println!("[input-svc] no processador {:#x} (o dos drivers)", m); }
    }
    loop {
        srv.poll(&mut svc);
        let now = sys::time_ms();
        if now >= next_touch {
            if let Some(t) = svc.touch.as_mut().filter(|_| !svc.dead) {
                // C22.7: em repouso só o tamanho do relatório (2 bytes, ~0,1 ms de barramento em vez de ~1,5 ms); quando
                // há algo, as leituras inteiras começam na hora e seguem enquanto o dedo estiver na tela
                let r = if svc.down || now < hot_until { t.poll() } else {
                    match t.probe() { Ok(true) => { hot_until = now + 250; t.poll() } Ok(false) => Ok(None), Err(()) => Err(()) }
                };
                match r {
                    Ok(Some(p)) => {
                        // C22.1: no anel da página de folga (a interface lê quando puder, sem mensagem por relatório)
                        let st = t.stats();
                        if let Some(tail) = srv.tail() { publish(tail, p.down, p.x, p.y, st); }
                        // C22.7: o dedo encostou: acorda a interface na hora (ela dorme mais quando nada acontece)
                        if p.down && !svc.down { wake.poke(now); }
                        svc.down = p.down;
                        last_rep = now;
                        hot_until = now + 250;
                        last_pos = (p.x, p.y);
                    }
                    Ok(None) => {}
                    Err(()) => { println!("[input-svc] barramento I2C parou de responder"); svc.dead = true; srv.event(&[EV_BUS_DEAD]); }
                }
            }
            // 20 ms em repouso (~50 Hz); 8 ms durante contato
            next_touch = now + if svc.down { 8 } else { 20 };
        }
        if let (Some(f), Some(tail)) = (svc.fake.as_mut(), srv.tail()) {
            let start = f.t0 + 3_000 * (f.made as u64 + 1);
            if now >= start {
                const MOVES: u32 = 60;
                let due = (((now - start) / 8) as u32).min(MOVES);
                let says_up = f.made % 2 == 1;
                if f.sent < MOVES && f.sent <= due {
                    f.reports += 1;
                    let x = 20_000 + f.sent as u16 * 300;
                    publish(tail, true, x, 30_000, (f.reports, 0, 0, f.reports));
                    if f.sent == 0 { wake.poke(now); }
                    svc.down = true; last_rep = now; last_pos = (x, 30_000);
                    f.sent += 1;
                } else if f.sent == MOVES {
                    if says_up { f.reports += 1; publish(tail, false, last_pos.0, last_pos.1, (f.reports, 0, 0, f.reports)); svc.down = false; }
                    f.made += 1; f.sent = 0;
                    println!("[input-svc] teste: gesto {} gerado ({} movimentos, {})", f.made, MOVES, if says_up { "soltou" } else { "sem soltar: o tempo solta" });
                }
                next_touch = now + 8;
            }
        }
        // C22.2: o painel do Surface não manda "soltou": 120 ms sem relatório com o dedo na tela = soltou. Decidido
        // AQUI, onde o painel é lido (antes a interface decidia, e um atraso dela na fila do processador soltava o
        // dedo no meio do arrasto)
        if svc.down && now.saturating_sub(last_rep) > 120 {
            if let Some(tail) = srv.tail() {
                let st = svc.touch.as_ref().map_or((0, 0, 0, 0), |t| t.stats());
                publish(tail, false, last_pos.0, last_pos.1, st);
            }
            if let Some(t) = svc.touch.as_mut() { t.force_up(); }
            svc.down = false;
        }
        let (mut has, mut r) = (None, None);
        // C22.1: o ISH a cada 20 ms (antes a cada 2 ms: 500 leituras de MMIO por segundo e o processador sem descanso)
        if now >= next_rot { next_rot = now + 20; rot.poll(now, &mut has, &mut r); }
        if has.is_some() && has != last_has { last_has = has; srv.event(&[EV_SENSOR, has.unwrap_or(false) as u8]); }
        if let Some(r) = r { srv.event(&[EV_ROTATION, r]); }
        // C22.1: dorme até o próximo compromisso (toque: 8 ms tocando, 20 ms em repouso; sensor: 20 ms). Pedidos da
        // interface esperam no máximo isso. Antes acordava a cada 2 ms e esquentava o tablet.
        let now = sys::time_ms();
        let wake = next_touch.min(next_rot).max(now + 1);
        sys::sleep_ms(wake - now);
    }
}
