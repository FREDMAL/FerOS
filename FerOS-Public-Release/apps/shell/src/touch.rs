//! C22: **cliente do `input-svc`**. O driver do painel de toque (ELAN por I2C-HID) e o do sensor de rotação (Intel
//! ISH) saíram da interface e rodam em processo próprio (`system/services/input-svc`). Esta é a mesma interface de antes
//! (`init`, `Touch::poll`, `recover`...): os relatórios chegam como eventos prontos. Se o serviço cair, `poll` devolve
//! erro (como um barramento parado), a recuperação do toque que já existia o recria, e a interface continua com mouse e
//! teclado enquanto isso. A conversão para a tela (`to_screen`) continua aqui: depende da rotação e da escala da tela.
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_core::supervisor::{Supervised, Verdict};
use fer_rt::svc::Client;
use fer_rt::svc_protocol::{self as sp, input::*, Rsp};
use fer_rt::{println, sys};
pub use touchcore::hid::Pointer;

/// Número do programa no catálogo do kernel (`kernel/src/runtime/process.rs::PROG_INPUT`).
pub const PROG_INPUT: u32 = 27;
/// FS (diagnósticos) | IPC | PCI (só os controladores I2C e o ISH da lista do kernel).
pub const INPUT_CAPS: u32 = 1 | 2 | 128;

/// Cadencia de consulta I2C: 50 Hz em repouso e tentativa rapida durante contato (agora feita pelo serviço; a
/// interface usa o mesmo ritmo para olhar os eventos).
#[allow(dead_code)] // C22.7: o ritmo de leitura do painel é o do input-svc; a interface lê o anel a cada volta
pub fn poll_interval_ms(touch_down: bool) -> u64 { if touch_down { 8 } else { 20 } }

struct InputSvc {
    cli: Option<Client>,
    sup: Supervised,
    ptrs: VecDeque<Pointer>,
    bus_dead: bool,
    stats: (u32, u32, u32, u32),
    sensor: Option<bool>,
    rots: VecDeque<u8>,
    crash_at: u64,
    test_down: bool,
    test_last: u64,
    test_gap: u64,
    test_moves: u32,
    test_plast: u64,
    test_pgap: u64,
    /// estado do último relatório entregue à interface (tocando ou não)
    delivered: bool,
    /// `fer.test.crash=...,toque`: painel sintético (QEMU)
    test: bool,
    /// C22.6: respostas do serviço que chegaram fora de um `call` (a procura do painel sem parar a interface)
    rsps: VecDeque<Rsp>,
    /// C22.6: procura/reabertura do painel em andamento: (pedido, quando, operação)
    pend: Option<(u32, u64, u16)>,
}

static mut INPUT: Option<InputSvc> = None;
fn svc() -> &'static mut InputSvc {
    // SEGURANCA: a interface tem um fio só e ninguém guarda esta referência além da chamada
    unsafe {
        let p = &mut *core::ptr::addr_of_mut!(INPUT);
        p.get_or_insert_with(|| InputSvc { cli: None, sup: Supervised::new("input-svc"), ptrs: VecDeque::new(), bus_dead: false, stats: (0, 0, 0, 0), sensor: None, rots: VecDeque::new(), crash_at: 0, test_down: false, test_last: 0, test_gap: 0, test_moves: 0, test_plast: 0, test_pgap: 0, delivered: false, test: crate::servicos::crash_test_list().contains("toque"), rsps: VecDeque::new(), pend: None })
    }
}

/// Teste do painel sintético ligado (`fer.test.crash=...,toque`).
pub fn test_mode() -> bool { svc().test }

/// `fer.test.crash=input`: derruba o serviço de propósito em `at_ms`.
pub fn arm_crash_test(at_ms: u64) { svc().crash_at = at_ms; }

fn absorb(m: &[u8; 72]) -> Option<Rsp> {
    let s = svc();
    let (k, p) = crate::ipc::parts(m);
    match k {
        sp::K_RSP => return Rsp::decode(p),
        sp::K_EVENT if !p.is_empty() => match p[0] {
            EV_BUS_DEAD => s.bus_dead = true,
            EV_SENSOR if p.len() >= 2 => s.sensor = Some(p[1] != 0),
            EV_ROTATION if p.len() >= 2 => s.rots.push_back(p[1] & 3),
            _ => {}
        },
        _ => {}
    }
    None
}

/// C22.1: tira do anel compartilhado tudo o que o serviço publicou. Movimentos seguidos no mesmo estado viram um só
/// (o mais novo): a interface nunca fica atrás do dedo, e cada toca/solta é entregue na ordem.
fn drain_ring() {
    use core::sync::atomic::{AtomicU32, Ordering};
    let s = svc();
    let Some(c) = s.cli.as_ref() else { return };
    let t = c.tail();
    // SEGURANCA: página de folga da área própria (4 KiB); o serviço só escreve entradas que W ainda não cobre
    unsafe {
        let w = &*(t as *const AtomicU32);
        let r = &*(t.add(4) as *const AtomicU32);
        let (wv, mut rv) = (w.load(Ordering::Acquire), r.load(Ordering::Relaxed));
        if wv.wrapping_sub(rv) > RING_N { rv = wv.wrapping_sub(RING_N); }
        while rv != wv {
            let e = t.add(RING_AT + (rv % RING_N) as usize * 8);
            let p = Pointer { down: core::ptr::read_volatile(e) != 0, x: core::ptr::read_volatile(e.add(2) as *const u16), y: core::ptr::read_volatile(e.add(4) as *const u16) };
            // junta só movimentos: o primeiro relatório de cada toca/solta fica como está (é onde o dedo encostou)
            let n = s.ptrs.len();
            let before = if n >= 2 { Some(s.ptrs[n - 2].down) } else if n == 1 { Some(s.delivered) } else { None };
            match s.ptrs.back_mut() {
                Some(last) if last.down == p.down && before == Some(p.down) => *last = p,
                _ => s.ptrs.push_back(p),
            }
            rv = rv.wrapping_add(1);
        }
        r.store(rv, Ordering::Release);
        let rd = |k: usize| (*(t.add(8 + 4 * k) as *const AtomicU32)).load(Ordering::Relaxed);
        s.stats = (rd(0), rd(1), rd(2), rd(3));
    }
    while s.ptrs.len() > 16 { s.ptrs.pop_front(); }
}

/// Lê o que o serviço mandou e vigia se ele ainda vive. `false` = o serviço não está de pé.
fn pump() -> bool {
    let s = svc();
    crate::ipc::pump();
    drain_ring();
    while let Some(m) = crate::ipc::next_input() { if let Some(r) = absorb(&m) { if s.rsps.len() < 8 { s.rsps.push_back(r); } } }
    let now = sys::time_ms();
    if s.crash_at != 0 && now >= s.crash_at {
        s.crash_at = 0;
        if let Some(c) = s.cli.as_ref() { println!("[supervisor] teste: derrubando o input-svc de proposito"); let _ = sys::send(c.ep, sp::K_CRASH_TEST, &[]); }
    }
    if let Some(pid) = s.sup.pid {
        if !sys::proc_alive_cached(pid) {
            s.cli = None;
            crate::ipc::set_input_ep(0);
            s.ptrs.clear();
            match s.sup.died(now) {
                Verdict::Scheduled { at_ms } => println!("[supervisor] input-svc caiu; recriando em {} ms", at_ms.saturating_sub(now)),
                Verdict::Cooling { until_ms } => println!("[supervisor] input-svc caiu varias vezes seguidas; nova tentativa em {} s", until_ms.saturating_sub(now) / 1000),
                Verdict::GaveUp => println!("[supervisor] input-svc caiu demais desde o boot; desisti"),
                Verdict::Fine => {}
            }
        }
    }
    s.cli.is_some()
}

/// Lança o serviço se ele não está de pé (respeitando a regra do supervisor depois de uma queda).
fn ensure_running() -> bool {
    if pump() { return true; }
    let s = svc();
    let now = sys::time_ms();
    // depois de uma queda (`fell_at`), só quando o supervisor mandar (`due` conta a recriação)
    let after_fall = s.sup.fell_at != 0;
    if s.sup.verdict() == Verdict::GaveUp || (after_fall && !s.sup.due(now)) { return false; }
    let fell = s.sup.fell_at;
    match sys::spawn(PROG_INPUT, INPUT_CAPS, fer_rt::app_protocol::TO_PARENT) {
        Ok((ep, pid)) => {
            crate::ipc::set_input_ep(ep);
            s.sup.started(pid);
            match Client::attach(ep, pid, "fer:gui:entrada") {
                Ok(c) => s.cli = Some(c),
                Err(e) => { println!("[toque] area do input-svc recusada: {:?}", e); return false; }
            }
            println!("[fer] input-svc lancado (pid {}, endpoint {}): toque e sensor de rotacao fora da interface", pid, ep);
            if after_fall { println!("[supervisor] input-svc recriado em {} ms depois da queda ({}a vez)", sys::time_ms().saturating_sub(fell), s.sup.restarts); }
            true
        }
        Err(e) => { println!("[toque] sem input-svc (spawn errno {})", e); false }
    }
}

fn call(op: u16, a: u64, timeout_ms: u64) -> Option<(i64, Vec<String>)> {
    let s = svc();
    let mut cli = s.cli.take()?;
    let r = cli.call(op, a, 0, &[], timeout_ms,
        &mut || { if let Some(r) = svc().rsps.pop_front() { return Some(r); } crate::ipc::pump(); while let Some(m) = crate::ipc::next_input() { if let Some(r) = absorb(&m) { return Some(r); } } None },
        &mut || crate::jobs::pause_reply());
    let lines = match &r { Ok((_, n)) => String::from_utf8_lossy(&cli.data()[..*n]).lines().map(String::from).collect(), Err(_) => Vec::new() };
    svc().cli = Some(cli);
    match r { Ok((res, _)) => Some((res, lines)), Err(e) => { println!("[toque] input-svc sem resposta ({:?})", e); None } }
}

/// O painel achado (o resumo do diagnóstico: controlador, endereço, VID/PID).
pub struct Touch { #[allow(dead_code)] pub name: String }

pub struct Probe {
    pub touch: Option<Touch>,
    pub summary: String,
    pub log: Vec<String>,
}

/// Procura o painel (pelo serviço; o serviço sobe se não estiver de pé).
pub fn init() -> Probe {
    if !ensure_running() { return Probe { touch: None, summary: "input-svc fora do ar".into(), log: Vec::new() }; }
    let test = svc().test;
    match call(OP_RESCAN, test as u64, 15_000) {
        Some((found, lines)) => {
            let summary = lines.first().cloned().unwrap_or_default();
            // C22.3: o passo a passo só vai para o serial quando o resultado muda (sem painel, a procura se repete)
            static mut LAST: Option<String> = None;
            // SEGURANCA: a interface tem um fio só
            let last = unsafe { &mut *core::ptr::addr_of_mut!(LAST) };
            if last.as_deref() != Some(summary.as_str()) { for l in &lines { println!("[toque] {}", l); } *last = Some(summary.clone()); }
            Probe { touch: (found == 1).then(|| Touch { name: summary.clone() }), summary, log: lines }
        }
        None => Probe { touch: None, summary: "o input-svc nao respondeu".into(), log: Vec::new() },
    }
}

/// C22.6: **procura (ou reabre) o painel sem parar a interface.** Antes a interface esperava a resposta do
/// `input-svc` parada (até 15 s): sem painel, cada nova tentativa a deixava muda por até 5,5 s, e o teclado digitado
/// nesse meio se perdia (era o "teclado que às vezes não chega" do teste do Instalador). Agora o pedido vai e a
/// interface continua; `retry_poll` pega a resposta quando ela vier. `false` = o serviço não está de pé (o
/// chamador usa o caminho antigo, que o recria).
pub fn retry_begin(touch_present: bool) -> bool {
    if !pump() { return false; }
    let s = svc();
    if s.pend.is_some() { return true; }
    let test = s.test;
    let Some(c) = s.cli.as_mut() else { return false };
    let (op, a) = if touch_present { (OP_RECOVER, 0) } else { (OP_RESCAN, test as u64) };
    s.rsps.clear();
    if !c.post(op, a, 0) { return false; }
    s.pend = Some((c.seq(), sys::time_ms(), op));
    true
}

pub fn retry_pending() -> bool { svc().pend.is_some() }

/// A resposta da procura/reabertura, se já chegou: `(achou, linhas do diagnóstico, painel)`.
pub fn retry_poll() -> Option<(bool, Vec<String>, Option<Touch>)> {
    let alive = pump();
    let s = svc();
    let (seq, t0, op) = s.pend?;
    if let Some(i) = s.rsps.iter().position(|r| r.seq == seq) {
        let r = s.rsps.remove(i).unwrap();
        s.pend = None;
        let mut lines: Vec<String> = match s.cli.as_mut() { Some(c) => String::from_utf8_lossy(&c.data()[..(r.n as usize).min(sp::AREA_DATA)]).lines().map(String::from).collect(), None => Vec::new() };
        let ok = r.res == 1;
        if op == OP_RESCAN {
            let summary = lines.first().cloned().unwrap_or_default();
            static mut LAST: Option<String> = None;
            // SEGURANCA: a interface tem um fio só
            let last = unsafe { &mut *core::ptr::addr_of_mut!(LAST) };
            if last.as_deref() != Some(summary.as_str()) { for l in &lines { println!("[toque] {}", l); } *last = Some(summary.clone()); }
            lines = alloc::vec![format!("nova procura do painel: {}", summary)];
            return Some((ok, lines, ok.then(|| Touch { name: summary })));
        }
        return Some((ok, lines, None));
    }
    if !alive || s.cli.is_none() { s.pend = None; return Some((false, alloc::vec!["input-svc caiu durante a procura do painel".into()], None)); }
    if sys::time_ms().saturating_sub(t0) > 15_000 { s.pend = None; return Some((false, alloc::vec!["o input-svc nao respondeu".into()], None)); }
    None
}

/// Eventos do sensor de rotação: `(tem leituras, rotações novas)`.
pub fn rotation_events() -> (Option<bool>, Vec<u8>) {
    pump();
    let s = svc();
    (s.sensor.take(), s.rots.drain(..).collect())
}

/// Grava um texto em `path` (cria /downloads se preciso). Falhas so vao para a serial.
pub fn save_text(path: &str, text: &str) {
    let _ = sys::mkdir("/downloads");
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { fer_rt::println!("[toque] nao consegui gravar o arquivo (errno {})", -fd); return; }
    let b = text.as_bytes();
    let mut off = 0;
    while off < b.len() {
        let take = (b.len() - off).min(1024);
        if sys::write(fd as u64, &b[off..off + take]) <= 0 { break; }
        off += take;
    }
    sys::close(fd as u64);
}

/// Primeiros 64 bytes de um arquivo de texto (None se nao existe).
pub fn load_text(path: &str) -> Option<alloc::string::String> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut buf = [0u8; 64];
    let n = sys::read(fd as u64, &mut buf);
    sys::close(fd as u64);
    if n < 0 { return None; }
    Some(alloc::string::String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

impl Touch {
    /// (leituras, relatorios vazios/invalidos, erros de barramento, relatorios entendidos), lidos agora do anel.
    pub fn stats(&self) -> (u32, u32, u32, u32) { drain_ring(); svc().stats }
    /// C22.2: há relatório no anel que a interface ainda não pegou (então o dedo não "sumiu": ela é que atrasou).
    pub fn pending(&self) -> bool { drain_ring(); !svc().ptrs.is_empty() }
    pub fn force_up(&mut self) { if let Some(c) = svc().cli.as_mut() { let _ = c.post(OP_FORCE_UP, 0, 0); } }
    /// No máximo um relatório. `Err` = o barramento morreu ou o serviço caiu (a recuperação o reabre/recria).
    pub fn poll(&mut self) -> Result<Option<Pointer>, ()> {
        if !pump() { return Err(()); }
        let s = svc();
        if core::mem::take(&mut s.bus_dead) { return Err(()); }
        if s.test {
            // teste: de quanto em quanto tempo a interface vem buscar (separa "a interface demorou" de "o toque atrasou")
            let now = sys::time_ms();
            if s.test_down { s.test_pgap = s.test_pgap.max(now.saturating_sub(s.test_plast)); }
            s.test_plast = now;
        }
        let p = s.ptrs.pop_front();
        if let Some(p) = p { s.delivered = p.down; }
        // teste do painel sintético: cada toca/solta entregue à interface vai para o serial
        if let Some(p) = p {
            if s.test {
                // teste: o maior intervalo entre dois movimentos entregues durante o arrasto (o "travando" do arrastar)
                let now = sys::time_ms();
                if p.down && s.test_down { s.test_gap = s.test_gap.max(now.saturating_sub(s.test_last)); s.test_moves += 1; }
                s.test_last = now;
                if p.down != s.test_down {
                    s.test_down = p.down;
                    if p.down { println!("[toque] teste: interface recebeu TOCA em ({},{})", p.x, p.y); s.test_gap = 0; s.test_moves = 0; s.test_pgap = 0; }
                    else { println!("[toque] teste: interface recebeu SOLTA em ({},{}); {} movimentos no arrasto, maior intervalo {} ms; maior intervalo entre buscas da interface {} ms", p.x, p.y, s.test_moves, s.test_gap, s.test_pgap); }
                }
            }
        }
        Ok(p)
    }
    /// **Recuperação automática**: reabre o painel pelo serviço; se o serviço caiu, ele é recriado e procura de novo.
    pub fn recover(&mut self, log: &mut Vec<String>) -> bool {
        if !pump() {
            if !ensure_running() { log.push("input-svc fora do ar (aguardando o supervisor)".into()); return false; }
            let p = init();
            log.push(format!("input-svc recriado; nova procura do painel: {}", p.summary));
            return p.touch.is_some();
        }
        match call(OP_RECOVER, 0, 15_000) {
            Some((ok, lines)) => { log.extend(lines); ok == 1 }
            None => false,
        }
    }
}

/// Posicao normalizada do painel (0..65535) -> coordenadas do shell, considerando a rotacao da interface (a mesma do mouse)
/// e o escalonamento: `fb` e a tela fisica; `img` o tamanho (fisico, antes de girar) da imagem interna, que ocupa `dest_rect`.
pub fn to_screen(p: Pointer, fb: (usize, usize), img: (usize, usize), rot: u8) -> (f32, f32) {
    let (fw, fh) = fb;
    let fx = (p.x as u64 * (fw as u64 - 1) / 65535) as i64;
    let fy = (p.y as u64 * (fh as u64 - 1) / 65535) as i64;
    let (dx, dy, dw, dh) = fer_core::display::dest_rect(img.0, img.1, fw, fh);
    // a imagem fisica (iw x ih) e o que cai no retangulo; fora dele (barras) gruda na borda
    let (iw, ih) = img;
    let px = ((fx - dx as i64).clamp(0, dw as i64 - 1) * (iw as i64 - 1) / (dw as i64 - 1).max(1)) as f32;
    let py = ((fy - dy as i64).clamp(0, dh as i64 - 1) * (ih as i64 - 1) / (dh as i64 - 1).max(1)) as f32;
    let (w, h) = (iw as f32 - 1.0, ih as f32 - 1.0);
    match rot { 0 => (px, py), 1 => (py, w - px), 2 => (w - px, h - py), _ => (h - py, px) }
}

#[cfg(test)]
mod to_screen_tests {
    use super::*;
    #[test]
    fn poll_cadence_is_slower_when_idle_and_fast_during_contact() {
        assert_eq!(poll_interval_ms(false), 20);
        assert_eq!(poll_interval_ms(true), 8);
    }
    fn pt(x: u16, y: u16) -> Pointer { Pointer { down: true, x, y } }

    #[test]
    fn same_size_is_the_old_direct_mapping() {
        assert_eq!(to_screen(pt(0, 0), (1024, 768), (1024, 768), 0), (0.0, 0.0));
        assert_eq!(to_screen(pt(65535, 65535), (1024, 768), (1024, 768), 0), (1023.0, 767.0));
        assert_eq!(to_screen(pt(65535, 0), (1024, 768), (1024, 768), 1), (0.0, 0.0), "rot 90: canto superior direito do painel e a origem");
    }

    #[test]
    fn scaled_image_maps_to_internal_pixels_and_bars_clamp_to_the_edge() {
        // tela 1800x1200, imagem 16:9 de 1280x720 -> faixa de 1012 px de altura, com barras de 94 px
        let (x, y) = to_screen(pt(32768, 32768), (1800, 1200), (1280, 720), 0);
        assert!((x - 639.5).abs() < 2.0 && (y - 359.5).abs() < 2.0, "{x},{y}");
        let (_, y) = to_screen(pt(32768, 0), (1800, 1200), (1280, 720), 0);
        assert_eq!(y, 0.0, "barra de cima gruda na primeira linha");
        let (_, y) = to_screen(pt(32768, 65535), (1800, 1200), (1280, 720), 0);
        assert_eq!(y, 719.0);
    }
}

pub use touchcore::watch::Silence;
