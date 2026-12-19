//! C3.176 — **app-server**: o processo das janelas (o `app_server` do BeOS), agora **dono da tela** e com **uma thread
//! por janela**.
//!
//! * **Dono da tela.** Aberto pela GUI com `CAP_FB`, o servidor recebe da GUI a camada de baixo (o shell inteiro numa
//!   área do kernel, já no formato da tela) e passa a compor a tela de verdade: a camada da GUI, as janelas dos
//!   aplicativos por cima, com as abas nas bordas, em tela cheia e na resolução do painel. O vídeo da GUI é um
//!   **overlay**: a GUI escreve o vídeo direto no buraco dele (nenhuma cópia a mais por quadro) e o servidor não pinta
//!   ali, a menos que uma janela o cubra (aí avisa pelo mapa da tela e a GUI manda o vídeo pela camada). Um mapa da
//!   tela numa área compartilhada diz à GUI onde estão as janelas: toque numa janela vem para cá; no resto, fica lá.
//!   Sem `CAP_FB`, ou se a GUI não entregar a tela, ele volta a ser uma janela da GUI (superfície de 1280x800, C3.175).
//! * **Uma thread por janela** (`ServerWindow`). Cada janela de cliente tem uma porta e uma thread no servidor: os
//!   pedidos dela (redesenhar, título, aba, fechar) chegam ali sem disputar fila com as outras, e na hora de compor a
//!   thread pinta a parte visível da janela dela. As partes não se tocam (recorte por regiões), então as janelas são
//!   pintadas ao mesmo tempo, nos vários processadores. Acima de `MAX_WINDOW_THREADS` (ou se o kernel recusar a
//!   thread), a janela é pintada pela thread principal, como antes.
//!
//! Prioridade `B_DISPLAY_PRIORITY` (15). Cliente que morre some sozinho; fechar a janela de informações fecha o
//! servidor (e a GUI retoma a tela).
#![no_std]
#![no_main]
extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fer_window::compose::{self, Buf, Plan};
use fer_window::decor::{self, Canvas, PixFmt};
use fer_window::desktop::{Desktop, Edge, Out, SERVER};
use fer_window::proto::{self, ToClient, ToServer, SERVER_PORT};
use fer_window::region::{Rect, Region};
use fer_window::screenmap::{self, Map};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use fer_rt::kernel_kit::{self as kk, Area, Benaphore, KitErr, Port, Sem};
use fer_rt::{app_protocol, println, sys};

fer_rt::entry!(main);

/// Superfície do modo janela (dentro da GUI).
const SW: u32 = 1280;
const SH: u32 = 800;
const INFO_W: i32 = 380;
const INFO_H: i32 = 190;
const CAP_FB: u64 = 1 << 2;
/// Threads de janela no máximo (o kernel tem 32 entradas para todos os processos e threads).
const MAX_WINDOW_THREADS: usize = 6;

// ───────────────────────── estado compartilhado entre as threads ─────────────────────────

/// Um trabalho de pintura para a thread de uma janela: a parte dela neste quadro.
struct Job { desk: *const Desktop, part: Region, px: *mut u32, len: usize, w: i32, h: i32, stride: usize, fmt: PixFmt, buf: Option<(*const u32, usize, i32, i32, usize)> }

/// A thread de uma janela (`ServerWindow`).
struct Sw { port: Port, job: &'static AtomicPtr<Job> }

/// Janela de cliente: a área clonada (só leitura), a porta de eventos do dono e a thread dela no servidor.
struct ClientWin { id: u32, port: Port, area: Area, w: i32, h: i32, stride: usize, sw: Option<Sw>, dead: bool }

/// A GUI entregou a tela.
/// C22.8: `direct` = sem janela de aplicativo, a GUI escreve direto na tela e o servidor não compõe nada (custo zero).
/// Ao sair do modo direto a camada pode estar velha: o servidor espera o primeiro dano da GUI (`layer_fresh`), no
/// máximo até `wait_until` (µs do sistema).
struct Owner { gui: Port, layer: Area, lw: i32, lh: i32, lstride: usize, fb_off: usize, pitch: usize, fmt: PixFmt, overlay: Option<Rect>, covered: bool, redamage: u32, direct: bool, layer_fresh: bool, wait_until: u64 }

struct World {
    desk: Desktop,
    clients: Vec<ClientWin>,
    info_id: u32,
    info: Vec<u32>,
    owner: Option<Owner>,
    msgs: u64, events: u64, dropped: u64, frames: u64, parallel: u64,
    shift: bool,
    quit: bool,
}

struct Shared { lock: Benaphore, world: UnsafeCell<World> }
// SEGURANCA: `world` so e tocado com `lock` (ou por uma thread so, antes das outras existirem)
unsafe impl Sync for Shared {}

struct Guard { s: &'static Shared }
impl core::ops::Deref for Guard { type Target = World; fn deref(&self) -> &World { unsafe { &*self.s.world.get() } } }
impl core::ops::DerefMut for Guard { fn deref_mut(&mut self) -> &mut World { unsafe { &mut *self.s.world.get() } } }
impl Drop for Guard { fn drop(&mut self) { let _ = self.s.lock.unlock(); } }
fn lock(s: &'static Shared) -> Guard { let _ = s.lock.lock(); Guard { s } }

/// Pinturas terminadas pelas threads de janela neste quadro.
static DONE: AtomicU64 = AtomicU64::new(0);
/// Uma thread de janela passou do prazo: daqui em diante tudo é pintado pela principal (a contagem não é mais confiável).
static PARALLEL_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static mut DONE_SEM: i32 = -1;

// ───────────────────────── regras (com o mundo na mão) ─────────────────────────

impl World {
    fn draw_info(&mut self) {
        let mut cv = Canvas::new(&mut self.info, INFO_W, INFO_H, INFO_W as usize);
        let all = Rect::new(0, 0, INFO_W, INFO_H);
        cv.fill(all, all, 0x00F2F2F2);
        cv.text(12, 12, "APP SERVER DO FEROS", 0x00203040, 2, all);
        let owners = { let mut o: Vec<i32> = self.desk.wins.iter().map(|w| w.owner).filter(|&o| o != SERVER).collect(); o.sort(); o.dedup(); o.len() };
        let threads = self.clients.iter().filter(|c| c.sw.is_some()).count();
        let lines = [
            format!("TELA: {}", if self.owner.is_some() { "DONO (TELA CHEIA)" } else { "JANELA DA GUI" }),
            format!("JANELAS: {}  CLIENTES: {}  THREADS: {}", self.desk.wins.len(), owners, threads),
            format!("MENSAGENS: {}  EVENTOS: {}", self.msgs, self.events),
            format!("QUADROS: {}  EM PARALELO: {}", self.frames, self.parallel),
            String::from("TOQUE DUPLO NA ABA: TROCA A BORDA"),
            String::from("SHIFT + ARRASTAR A ABA: DESLIZA"),
            String::from("ABA SOBRE ABA: EMPILHA AS JANELAS"),
            String::from("FECHAR ESTA JANELA FECHA O SERVIDOR"),
        ];
        for (i, l) in lines.iter().enumerate() { cv.text(12, 42 + i as i32 * 17, l, 0x00303030, 1, all); }
        let id = self.info_id;
        self.desk.invalidate(id, all);
    }

    /// Manda um evento ao dono sem nunca bloquear; `false` = porta apagada (o cliente morreu).
    fn send(&mut self, owner: i32, m: ToClient) -> bool {
        let Some(c) = self.clients.iter().find(|c| c.port.id() == owner) else { return true };
        let (code, b, n) = m.encode();
        match c.port.write_etc(code, &b[..n], kk::B_RELATIVE_TIMEOUT, 0) {
            Ok(()) => { self.events += 1; true }
            // fila cheia: o cliente esta vivo, so lento; o evento se perde (movimento primeiro, como no BeOS)
            Err(KitErr::WouldBlock) | Err(KitErr::TimedOut) => { self.dropped += 1; true }
            Err(_) => false,
        }
    }

    fn dispatch(&mut self, outs: Vec<Out>) {
        for o in outs {
            let (owner, m) = proto::event_for(&o);
            if owner == SERVER {
                if let Out::QuitRequested { id, .. } = o { if id == self.info_id { self.quit = true; } }
                continue;
            }
            if !self.send(owner, m) { self.drop_owner(owner); }
        }
    }

    fn drop_owner(&mut self, owner: i32) {
        let ids = self.desk.remove_owner(owner);
        for c in self.clients.iter_mut().filter(|c| ids.contains(&c.id)) { c.dead = true; }
        if !ids.is_empty() { println!("[app-server] cliente da porta {} sumiu: {} janela(s) fechada(s)", owner, ids.len()); }
    }

    /// Pedido de um cliente. `from_window`: veio pela porta da thread da janela (só pode mexer nela).
    fn apply(&mut self, m: ToServer, from_window: Option<u32>) {
        self.msgs += 1;
        let ok = |w: &World, win: u32| from_window.map_or(true, |f| f == win) && w.clients.iter().any(|c| c.id == win && !c.dead);
        match m {
            ToServer::Invalidate { win, r } => if ok(self, win) { self.desk.invalidate(win, r); },
            ToServer::SetTitle { win, title } => if ok(self, win) { self.desk.set_title(win, &title); },
            ToServer::SetTab { win, edge, off } => if ok(self, win) { self.desk.set_tab(win, edge, off as i32); },
            ToServer::CloseWindow { win } => if ok(self, win) {
                self.desk.remove(win);
                if let Some(c) = self.clients.iter_mut().find(|c| c.id == win) { c.dead = true; }
            },
            _ => {}
        }
    }

    /// Retângulo da tela composta agora.
    fn screen(&self) -> Rect { match &self.owner { Some(o) => Rect::new(0, 0, o.lw, o.lh), None => Rect::new(0, 0, SW as i32, SH as i32) } }

    /// Mapa da tela para a GUI e vídeo coberto ou não.
    fn publish_map(&mut self, map: Option<&Map>) {
        let Some(map) = map else { return };
        let Some(o) = self.owner.as_mut() else { map.publish(0, &[]); return };
        let rects = self.desk.covered_rects();
        let covered = o.overlay.is_some_and(|ov| rects.iter().any(|r| !r.intersect(&ov).is_empty()));
        if covered && !o.covered { o.redamage = 12; } // a GUI pode ter escrito o video por cima mais uma vez: repinta
        o.covered = covered;
        let focus_app = self.desk.focus.and_then(|f| self.desk.get(f)).is_some_and(|w| w.owner != SERVER);
        // C22.8: sem janela de aplicativo, a tela é da GUI (direto); com a primeira janela, composição de novo
        let direct = !self.desk.wins.iter().any(|w| w.owner != SERVER);
        if o.direct && !direct {
            let full = Rect::new(0, 0, o.lw, o.lh);
            self.desk.damage.add(full);
            o.layer_fresh = false;
            o.wait_until = kk::system_time() + 300_000;
            println!("[app-server] janela de aplicativo: compondo de novo (a GUI vai para a camada)");
        } else if !o.direct && direct {
            println!("[app-server] nenhuma janela de aplicativo: a GUI escreve direto na tela (sem composicao)");
        }
        o.direct = direct;
        let rects = if direct { alloc::vec::Vec::new() } else { rects };
        let flags = screenmap::F_OWNER | if focus_app { screenmap::F_APP_FOCUS } else { 0 } | if covered { screenmap::F_OVERLAY_COVERED } else { 0 } | if direct { screenmap::F_DIRECT } else { 0 };
        if direct { self.desk.take_damage(); }
        map.publish(flags, &rects);
    }
}

// ───────────────────────── thread de janela (ServerWindow) ─────────────────────────

fn window_thread(shared: &'static Shared, port: i32, win: u32, job: &'static AtomicPtr<Job>) -> i64 {
    let _ = kk::set_thread_priority(0, kk::B_DISPLAY_PRIORITY);
    let port = Port::from_id(port);
    let mut buf = [0u8; 128];
    loop {
        let Ok((code, n)) = port.read(&mut buf) else { break };
        match code {
            proto::AS_SW_DRAW => {
                let p = job.swap(core::ptr::null_mut(), Ordering::AcqRel);
                if !p.is_null() {
                    // SEGURANCA: a thread principal montou o trabalho e so o libera depois de contar este DONE; a parte
                    // desta janela nao toca a de nenhuma outra (plano por regioes disjuntas)
                    let j = unsafe { &*p };
                    let px = unsafe { core::slice::from_raw_parts_mut(j.px, j.len) };
                    let mut cv = Canvas { px, w: j.w, h: j.h, stride: j.stride, fmt: j.fmt };
                    let b = j.buf.map(|(p, l, w, h, s)| Buf { px: unsafe { core::slice::from_raw_parts(p, l) }, w, h, stride: s });
                    compose::draw_window(&mut cv, unsafe { &*j.desk }, win, b, &j.part);
                }
                DONE.fetch_add(1, Ordering::AcqRel);
                // SEGURANCA: DONE_SEM e escrito uma vez antes de qualquer thread de janela existir
                let s = unsafe { DONE_SEM };
                if s >= 0 { let _ = Sem::from_id(s).release_etc(1, kk::B_DO_NOT_RESCHEDULE); }
            }
            proto::AS_SW_QUIT => break,
            _ => if let Some(m) = ToServer::decode(code, &buf[..n.min(buf.len())]) { let mut w = lock(shared); w.apply(m, Some(win)); },
        }
    }
    0
}

// ───────────────────────── a thread principal ─────────────────────────

struct Main {
    shared: &'static Shared,
    port: Port,
    surface: *mut u32,
    published: bool,
    fb: Option<(*mut u32, usize)>,
    map: Option<Area>,
}

impl Main {
    fn map(&self) -> Option<Map<'static>> { self.map.as_ref().map(|a| unsafe { Map::from_ptr(a.address() as *mut u32) }) }

    fn publish_surface(&mut self) {
        if self.published { return; }
        let _ = app_protocol::send_parent(app_protocol::KIND_TITLE, b"App Server");
        if app_protocol::publish_surface(self.surface as u64, SW, SH).is_ok() { self.published = true; }
        else { println!("[app-server] a GUI recusou a superficie"); }
    }

    fn handle(&mut self, code: i32, p: &[u8]) {
        let Some(m) = ToServer::decode(code, p) else { return };
        match m {
            ToServer::CreateWindow { reply, area, w, h, stride, edge, title } => self.create(reply, area, w, h, stride, edge, &title),
            ToServer::DesktopAttach { reply, area, w, h, stride, fb_off, fb_pitch, red, green, blue, bright } => self.attach(reply, area, w as i32, h as i32, stride as usize, fb_off as usize, fb_pitch as usize, PixFmt { red, green, blue, bright: bright as u32 }),
            ToServer::DesktopDetach => self.detach("a GUI pediu"),
            other => {
                let mut w = lock(self.shared);
                match other {
                    ToServer::DesktopDamage { y0, y1 } => if let Some(o) = w.owner.as_mut() {
                        o.layer_fresh = true;
                        let r = Rect::new(0, y0 as i32, o.lw, y1 as i32 - y0 as i32);
                        if !o.direct { w.desk.damage.add(r); }
                    },
                    // C22.8: só o retângulo que mudou
                    ToServer::DesktopDamageRect { x0, y0, x1, y1 } => if let Some(o) = w.owner.as_mut() {
                        o.layer_fresh = true;
                        let r = Rect::new(x0 as i32, y0 as i32, x1 as i32 - x0 as i32, y1 as i32 - y0 as i32).intersect(&Rect::new(0, 0, o.lw, o.lh));
                        if !o.direct && !r.is_empty() { w.desk.damage.add(r); }
                    },
                    ToServer::DesktopOverlay { r } => if let Some(o) = w.owner.as_mut() {
                        let new = (r.w > 0 && r.h > 0).then_some(r);
                        if new != o.overlay {
                            // o que era video volta a ser camada da GUI (e vice-versa)
                            let old = o.overlay;
                            o.overlay = new;
                            if let Some(a) = old { w.desk.damage.add(a); }
                        }
                    },
                    ToServer::DesktopFormat { red, green, blue, bright } => if let Some(o) = w.owner.as_mut() {
                        o.fmt = PixFmt { red, green, blue, bright: bright as u32 };
                        let s = w.screen();
                        w.desk.damage.add(s);
                    },
                    ToServer::DesktopUnfocus => { if let Some(o) = w.desk.unfocus() { w.dispatch(alloc::vec![o]); } }
                    ToServer::InputPointer { x, y, buttons } => {
                        let shift = w.shift;
                        let outs = w.desk.pointer(x as i32, y as i32, buttons, sys::time_ms(), shift);
                        w.dispatch(outs);
                    }
                    ToServer::InputKey { code, pressed } => {
                        if code == 0x2A || code == 0x36 { w.shift = pressed; }
                        if let Some(o) = w.desk.key(code, pressed) { w.dispatch(alloc::vec![o]); }
                    }
                    m => w.apply(m, None),
                }
                let map = self.map();
                w.publish_map(map.as_ref());
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create(&mut self, reply: i32, area: i32, w: u16, h: u16, stride: u16, edge: Edge, title: &str) {
        let reply_err = |e: i32| { let (c, b, n) = ToClient::Error { code: e }.encode(); let _ = Port::from_id(reply).write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 0); };
        if w == 0 || h == 0 || stride < w || w > 4096 || h > 4096 { reply_err(-22); return; }
        let clone = match Area::clone_from("fer:app_server:janela", area, kk::B_READ_AREA) {
            Ok(a) => a,
            Err(e) => { println!("[app-server] area {} recusada: {:?}", area, e); reply_err(-1); return; }
        };
        if clone.len() < stride as usize * h as usize * 4 { reply_err(-22); return; }
        let mut wd = lock(self.shared);
        let id = wd.desk.add(reply, title, w as i32, h as i32);
        if edge != Edge::Top { wd.desk.set_edge(id, Some(edge)); }
        let outs = wd.desk.activate(id);
        // a thread desta janela (ServerWindow), se ainda cabe
        let threads = wd.clients.iter().filter(|c| c.sw.is_some() && !c.dead).count();
        let sw = if threads < MAX_WINDOW_THREADS { spawn_window_thread(self.shared, id) } else { None };
        let sw_port = sw.as_ref().map_or(0, |s| s.port.id());
        wd.clients.push(ClientWin { id, port: Port::from_id(reply), area: clone, w: w as i32, h: h as i32, stride: stride as usize, sw, dead: false });
        if !wd.send(reply, ToClient::WindowCreated { win: id, port: sw_port }) { wd.drop_owner(reply); return; }
        println!("[app-server] janela {} \"{}\" {}x{} (area {}, porta {}, thread {})", id, title, w, h, area, reply, if sw_port > 0 { "propria" } else { "a principal" });
        wd.dispatch(outs);
        wd.draw_info();
        let map = self.map();
        wd.publish_map(map.as_ref());
    }

    #[allow(clippy::too_many_arguments)]
    fn attach(&mut self, reply: i32, area: i32, w: i32, h: i32, stride: usize, fb_off: usize, pitch: usize, fmt: PixFmt) {
        let gui = Port::from_id(reply);
        let refuse = |why: &str, e: i32| { println!("[app-server] tela recusada: {}", why); let (c, b, n) = ToClient::Error { code: e }.encode(); let _ = Port::from_id(reply).write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 0); };
        let Some((_, fb_len)) = self.fb else { refuse("sem CAP_FB (aberto sem acesso a tela)", -1); return };
        if w <= 0 || h <= 0 || stride < w as usize || pitch < w as usize || fb_off % 4 != 0 || fb_off + pitch * 4 * h as usize > fb_len { refuse("geometria fora da janela da tela", -22); return; }
        let layer = match Area::clone_from("fer:app_server:gui", area, kk::B_READ_AREA) { Ok(a) => a, Err(e) => { refuse(&format!("area da GUI: {:?}", e), -1); return } };
        if layer.len() < stride * h as usize * 4 { refuse("area da GUI pequena", -22); return; }
        if self.map.is_none() {
            match Area::create("fer:app_server:mapa", 1, kk::B_READ_AREA | kk::B_WRITE_AREA | kk::B_CLONEABLE_AREA) {
                Ok(a) => self.map = Some(a),
                Err(e) => { refuse(&format!("mapa da tela: {:?}", e), -12); return; }
            }
        }
        let map_id = self.map.as_ref().unwrap().id();
        let mut wd = lock(self.shared);
        wd.owner = Some(Owner { gui, layer, lw: w, lh: h, lstride: stride, fb_off, pitch, fmt, overlay: None, covered: false, redamage: 0, direct: false, layer_fresh: true, wait_until: 0 });
        wd.desk.set_screen(Rect::new(0, 0, w, h));
        let map = self.map();
        wd.publish_map(map.as_ref());
        let (c, b, n) = ToClient::DesktopAttached { map: map_id }.encode();
        let _ = wd.owner.as_ref().unwrap().gui.write_etc(c, &b[..n], kk::B_RELATIVE_TIMEOUT, 100_000);
        println!("[app-server] DONO DA TELA: {}x{} (passo {} px, deslocamento {:#x}); a GUI e a camada de baixo", w, h, pitch, fb_off);
        wd.draw_info();
    }

    fn detach(&mut self, why: &str) {
        let mut wd = lock(self.shared);
        if wd.owner.take().is_none() { return; }
        println!("[app-server] a tela volta para a GUI ({}); sigo como janela", why);
        if let Some(m) = self.map() { m.publish(0, &[]); }
        wd.desk.set_screen(Rect::new(0, 0, SW as i32, SH as i32));
        wd.draw_info();
        drop(wd);
        self.publish_surface();
    }

    /// Remove de vez as janelas mortas (fora do quadro: nenhuma pintura em andamento usa as áreas delas).
    fn reap(&mut self) {
        let dead: Vec<ClientWin> = {
            let mut wd = lock(self.shared);
            let mut out = Vec::new();
            let mut i = 0;
            while i < wd.clients.len() { if wd.clients[i].dead { out.push(wd.clients.remove(i)); } else { i += 1; } }
            if !out.is_empty() { wd.draw_info(); }
            out
        };
        for c in dead {
            if let Some(sw) = &c.sw { let _ = sw.port.write_etc(proto::AS_SW_QUIT, &[], kk::B_RELATIVE_TIMEOUT, 100_000); }
            drop(c); // desmapeia a area clonada; a porta da thread e apagada ao sair do escopo
        }
    }

    fn check_clients(&mut self) {
        let mut wd = lock(self.shared);
        let dead: Vec<i32> = wd.clients.iter().filter(|c| !c.dead && c.port.count().is_err()).map(|c| c.port.id()).collect();
        for o in dead { wd.drop_owner(o); }
        let gui_gone = wd.owner.as_ref().is_some_and(|o| o.gui.count().is_err());
        drop(wd);
        if gui_gone { self.detach("a GUI sumiu"); }
    }

    /// Compõe o dano: as janelas com thread própria pintam ao mesmo tempo; o resto e o fundo, aqui.
    fn compose(&mut self) {
        let mut wd = lock(self.shared);
        // C22.8: o mapa (com o modo direto) acompanha as janelas que nasceram/morreram desde o último quadro
        let map = self.map();
        wd.publish_map(map.as_ref());
        if let Some(o) = wd.owner.as_ref() {
            if o.direct { return; }
            // saiu do modo direto: espera a GUI refazer a camada (no máximo 300 ms)
            if !o.layer_fresh && kk::system_time() < o.wait_until { return; }
        }
        let ov = wd.owner.as_mut().and_then(|o| if o.redamage > 0 { o.redamage -= 1; o.overlay } else { None });
        if let Some(ov) = ov {
            let mut cov = Region::new();
            for r in wd.desk.covered_rects() { cov.add(r); }
            let x = Region::from_rect(ov).intersect_region(&cov);
            wd.desk.damage.add_region(&x);
        }
        if wd.desk.damage.is_empty() { return; }
        let screen = wd.screen();
        let damage = wd.desk.take_damage();
        let snap = Box::new(wd.desk.clone());
        let plan: Plan = compose::plan(&snap, &damage, screen);
        // destino: a tela (dono) ou a superficie
        let (px, len, cw, ch, stride, fmt) = match (&wd.owner, self.fb) {
            (Some(o), Some((fb, fb_len))) => (unsafe { fb.add(o.fb_off / 4) }, (fb_len - o.fb_off) / 4, o.lw, o.lh, o.pitch, o.fmt),
            _ => (self.surface, (SW * SH) as usize, SW as i32, SH as i32, SW as usize, PixFmt::NATIVE),
        };
        let mut inline: Vec<(u32, Region)> = Vec::new();
        let mut posted: Vec<Box<Job>> = Vec::new();
        for (id, part) in plan.parts.iter() {
            let c = wd.clients.iter().find(|c| c.id == *id && !c.dead);
            let job_slot = if PARALLEL_OFF.load(Ordering::Relaxed) { None } else { c.and_then(|c| c.sw.as_ref().map(|s| (s.job, s.port.id()))) };
            let buf = c.map(|c| (c.area.address() as *const u32, c.stride * c.h as usize, c.w, c.h, c.stride));
            match job_slot {
                Some((slot, port)) => {
                    let mut j = Box::new(Job { desk: &*snap as *const Desktop, part: part.clone(), px, len, w: cw, h: ch, stride, fmt, buf });
                    slot.store(&mut *j as *mut Job, Ordering::Release);
                    if Port::from_id(port).write_etc(proto::AS_SW_DRAW, &[], kk::B_RELATIVE_TIMEOUT, 0).is_ok() { posted.push(j); }
                    else { slot.store(core::ptr::null_mut(), Ordering::Release); inline.push((*id, part.clone())); }
                }
                None => inline.push((*id, part.clone())),
            }
        }
        // o que a thread principal pinta: janelas sem thread (a de informacoes) e o fundo
        let bufs: Vec<(u32, (*const u32, usize, i32, i32, usize))> = inline.iter().filter_map(|(id, _)| {
            if *id == wd.info_id { Some((*id, (wd.info.as_ptr(), wd.info.len(), INFO_W, INFO_H, INFO_W as usize))) }
            else { wd.clients.iter().find(|c| c.id == *id).map(|c| (*id, (c.area.address() as *const u32, c.stride * c.h as usize, c.w, c.h, c.stride))) }
        }).collect();
        let layer = wd.owner.as_ref().map(|o| (o.layer.address() as *const u32, o.lstride, o.lw, o.lh, if o.covered { None } else { o.overlay }));
        wd.frames += 1;
        if !posted.is_empty() { wd.parallel += 1; }
        // as threads de janela podem pegar o mundo (pedidos dos clientes) enquanto pintam: nada aqui o segura
        drop(wd);
        // SEGURANCA: `px` cobre `len` pixels da tela ou da superficie; as partes pintadas aqui e nas threads sao disjuntas
        let mut cv = Canvas { px: unsafe { core::slice::from_raw_parts_mut(px, len) }, w: cw, h: ch, stride, fmt };
        for (id, part) in &inline {
            let b = bufs.iter().find(|b| b.0 == *id).map(|(_, (p, l, w, h, s))| Buf { px: unsafe { core::slice::from_raw_parts(*p, *l) }, w: *w, h: *h, stride: *s });
            compose::draw_window(&mut cv, &snap, *id, b, part);
        }
        for r in plan.background.rects() {
            match layer {
                Some((lp, ls, lw, lh, overlay)) => {
                    // a camada da GUI, menos o buraco do video (a GUI escreve o video direto na tela)
                    let mut g = Region::from_rect(*r);
                    if let Some(ov) = overlay { g.subtract(ov); }
                    let src = unsafe { core::slice::from_raw_parts(lp, ls * lh as usize) };
                    for q in g.rects() { cv.blit_raw(src, lw, lh, ls, 0, 0, *q); }
                }
                None => {
                    cv.fill(*r, *r, decor::DESKTOP);
                    cv.text(24, SH as i32 - 40, "FEROS APP SERVER - ABRA UM APLICATIVO (EX.: FER-DEMO)", 0x00C8D8F0, 2, *r);
                }
            }
        }
        // espera as threads de janela (no maximo 2 s; passou disso, os trabalhos ficam vazados em vez de liberados
        // enquanto alguem ainda poderia le-los)
        let want = posted.len() as u64;
        let mut ok = true;
        if want > 0 {
            let s = unsafe { DONE_SEM };
            let deadline = kk::system_time() + 2_000_000;
            while DONE.load(Ordering::Acquire) < want {
                if s >= 0 { let _ = Sem::from_id(s).acquire_etc(1, kk::B_ABSOLUTE_TIMEOUT, deadline); } else { core::hint::spin_loop(); }
                if kk::system_time() >= deadline { ok = false; break; }
            }
            DONE.fetch_sub(DONE.load(Ordering::Acquire).min(want), Ordering::AcqRel);
        }
        unsafe { core::arch::x86_64::_mm_sfence(); }
        if ok { drop(posted); drop(snap); } else {
            println!("[app-server] uma thread de janela nao terminou em 2 s: pintura so pela thread principal daqui em diante");
            PARALLEL_OFF.store(true, Ordering::Relaxed);
            core::mem::forget(posted); core::mem::forget(snap);
        }
        if self.published && !self.owner_active() && app_protocol::present_surface().is_err() { println!("[app-server] a GUI recusou o quadro"); }
    }
    fn owner_active(&self) -> bool { lock(self.shared).owner.is_some() }
}

fn spawn_window_thread(shared: &'static Shared, win: u32) -> Option<Sw> {
    let port = Port::create(32, "fer:app_server:janela").ok()?;
    let job: &'static AtomicPtr<Job> = Box::leak(Box::new(AtomicPtr::new(core::ptr::null_mut())));
    let pid = port.id();
    fer_rt::thread::spawn_with_stack(48 * 1024, move || window_thread(shared, pid, win, job))?;
    Some(Sw { port, job })
}

fn main() -> u8 {
    println!("[app-server] C3.176 App Server: dono da tela, uma thread por janela, mensagens por portas, abas nas bordas");
    if let Err(e) = kk::set_thread_priority(0, kk::B_DISPLAY_PRIORITY) { println!("[app-server] prioridade 15 recusada: {:?}", e); }
    if Port::find(SERVER_PORT).is_ok() { println!("[app-server] ja existe um servidor; saindo"); return 1; }
    let (surface, _) = match sys::app_surface_alloc(SW, SH) { Ok(v) => v, Err(e) => { println!("[app-server] superficie: {}", e); return 2; } };
    let _ = app_protocol::send_parent(app_protocol::KIND_HELLO, &[app_protocol::VERSION]);
    // a tela: so com CAP_FB (a GUI o abre assim); o kernel mapeou a imagem (ou a abertura grafica) em FB_BASE
    let fb = if sys::caps() & CAP_FB != 0 {
        match sys::fb_info() {
            Ok(d) if d.bpp == 32 => {
                let win = (d.reserved >> 52) << 20;
                let len = if win > 0 { win as usize } else { d.pitch as usize * d.height as usize };
                println!("[app-server] acesso a tela: {}x{}, {} KiB mapeados", d.width, d.height, len >> 10);
                Some((fer_rt::abi::FB_BASE as *mut u32, len))
            }
            _ => None,
        }
    } else { None };
    let port = match Port::create(64, SERVER_PORT) { Ok(p) => p, Err(e) => { println!("[app-server] porta: {:?}", e); return 4; } };
    match Sem::new(0, "fer:app_server:pintado") { Ok(s) => { unsafe { DONE_SEM = s.id(); } core::mem::forget(s); } Err(e) => println!("[app-server] semaforo: {:?} (espera girando)", e) }
    let lock_b = match Benaphore::new("fer:app_server:mundo") { Ok(b) => b, Err(e) => { println!("[app-server] benaphore: {:?}", e); return 5; } };
    let world = World { desk: Desktop::new(Rect::new(0, 0, SW as i32, SH as i32)), clients: Vec::new(), info_id: 0, info: alloc::vec![0; (INFO_W * INFO_H) as usize], owner: None, msgs: 0, events: 0, dropped: 0, frames: 0, parallel: 0, shift: false, quit: false };
    let shared: &'static Shared = Box::leak(Box::new(Shared { lock: lock_b, world: UnsafeCell::new(world) }));
    {
        let mut w = lock(shared);
        w.info_id = w.desk.add(SERVER, "App Server", INFO_W, INFO_H);
        let id = w.info_id;
        w.desk.set_edge(id, Some(Edge::Left));
        w.draw_info();
    }
    println!("[app-server] porta {} \"{}\" pronta; {}", port.id(), SERVER_PORT, if fb.is_some() { "esperando a GUI entregar a tela" } else { "sem CAP_FB: janela da GUI" });
    let mut m = Main { shared, port, surface, published: false, fb, map: None };
    // com acesso a tela, espera ate 1,5 s pela GUI; sem ele (ou sem resposta), vira janela da GUI como na C3.175
    let t_start = sys::time_ms();
    if m.fb.is_none() { m.publish_surface(); }
    let mut last_check = kk::system_time();
    let mut gave_up = false;
    let mut buf = [0u8; 128];
    loop {
        // sem a tela em 1,5 s: tenta virar janela da GUI UMA vez (C3.175); recusada (a GUI o iniciou como compositor e a
        // tela não cabe agora: tela girada, escala), fica quieto esperando a GUI entregar a tela (C22.8: antes tentava a
        // cada volta, enchendo o serial e gastando processador)
        if !m.published && !gave_up && m.fb.is_some() && !m.owner_active() && sys::time_ms().saturating_sub(t_start) > 1500 {
            println!("[app-server] a GUI nao entregou a tela: tento ser janela");
            m.publish_surface();
            if !m.published { gave_up = true; println!("[app-server] a GUI nao quer a janela: espero ela entregar a tela (quieto)"); }
        }
        // 1. modo janela: a entrada vem da GUI pelo protocolo de aplicativo (coordenadas da superficie)
        while let Some(ev) = app_protocol::poll_input() {
            let mut w = lock(shared);
            if w.owner.is_some() { continue; }
            match ev {
                app_protocol::AppInput::Pointer { x, y, buttons } => { let s = w.shift; let outs = w.desk.pointer(x as i32, y as i32, buttons, sys::time_ms(), s); w.dispatch(outs); }
                app_protocol::AppInput::Key { code, pressed } => {
                    if code == 0x2A || code == 0x36 { w.shift = pressed; }
                    if let Some(o) = w.desk.key(code, pressed) { w.dispatch(alloc::vec![o]); }
                }
                app_protocol::AppInput::Resize { .. } => {}
            }
        }
        // 2. pedidos (clientes sem thread propria, criacao de janelas, a GUI dona da tela): espera ate 8 ms se nada a pintar
        // C22.8: em modo direto (sem janelas) nada a compor: dorme até um pedido chegar (máx. 250 ms)
        let wait = { let w = lock(shared); if w.owner.as_ref().is_some_and(|o| o.direct) || (w.owner.is_none() && gave_up) { 250_000 } else if w.desk.damage.is_empty() { 8_000 } else { 0 } };
        let mut first = true;
        loop {
            let r = m.port.read_etc(&mut buf, kk::B_RELATIVE_TIMEOUT, if first { wait } else { 0 });
            first = false;
            match r { Ok((code, n)) => m.handle(code, &buf[..n.min(buf.len())]), Err(_) => break }
        }
        if lock(shared).quit { break; }
        let now = kk::system_time();
        if now.saturating_sub(last_check) >= 1_000_000 { last_check = now; m.check_clients(); lock(shared).draw_info(); }
        m.reap();
        // 3. compoe so o dano
        m.compose();
    }
    println!("[app-server] fechando (janela de informacoes fechada); a tela volta para a GUI");
    if let Some(map) = m.map() { map.publish(0, &[]); }
    {
        let mut w = lock(shared);
        for c in w.clients.iter_mut() { c.dead = true; let (code, b, n) = ToClient::QuitRequested { win: c.id }.encode(); let _ = c.port.write_etc(code, &b[..n], kk::B_RELATIVE_TIMEOUT, 0); }
    }
    m.reap();
    let _ = app_protocol::send_parent(app_protocol::KIND_CLOSE_REQUEST, &[]);
    loop { sys::sleep_ms(1000); }
}
