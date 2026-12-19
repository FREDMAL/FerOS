//! **Navegador do Fer em processo próprio** (C3.184). O motor de páginas, de CSS e de JavaScript, a decodificação
//! de imagens e a conversa com o serviço de rede rodam aqui, num processo isolado (CR3 próprio, sem acesso a tela,
//! toque, PCI ou DMA). A janela "Navegador" continua sendo da interface: ela mostra o quadro que este processo
//! escreve numa superfície compartilhada e manda o toque e as teclas para cá (`fer_core::webproto`).
//!
//! Se uma página travar, um script estourar a memória ou este processo entrar em pânico, só ele para: a interface
//! segue respondendo, avisa e reabre com um toque.
//!
//! Permissões: arquivos (ler as respostas do `net-svc`, gravar o console), IPC (a interface e o `net-svc`) e a
//! superfície de app. Nada mais.
#![no_std]
#![no_main]
extern crate alloc;

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use fer_core::shell::WebApp;
use fer_core::webproto::{FromApp, ToApp, MAX_SIDE};
use netcore::proto as np;
use fer_rt::{app_protocol, println, sys};

fer_rt::entry!(main);

/// C3.189: o app nunca disputa o processador de igual para igual com a interface: prioridade 5 visível, 1 escondido
/// (a interface fica com 15, mais o empurrão do toque). Os pesos do escalonador dão a ela uns 9 vezes mais tempo que um app visível e uns 28 vezes mais que um escondido.
fn prio(visible: bool) { let _ = fer_rt::kernel_kit::set_thread_priority(0, if visible { 5 } else { 1 }); }
/// C3.189: no máximo um quadro a cada 16 ms (antes desenhava e avisava a cada volta: a interface copiava dezenas de
/// quadros por volta). C3.190: escondido e sem trabalho, o app fica pausado (espera mensagem no kernel).
const FRAME_MS: u64 = 16;

/// Endpoint da interface: aprendido na primeira mensagem dela (C3.185; o kernel a numera na partida).
fn parent() -> u32 { app_protocol::parent_endpoint() }
/// C22.8: o navegador roda em sandbox (só alcança /cache): console do JS e opções vivem lá; a interface copia o console
/// para /downloads/js-console.txt.
const CONSOLE: &str = "/cache/js-console.txt";
/// Opções que a interface copiou de /config/navegador.cfg antes de abrir este processo.
pub const OPTS: &str = "/cache/navegador.cfg";

fn send(to: u32, kind: u16, p: &[u8]) -> bool {
    // C27: comando à interface pela IDA dela (os eventos dela vêm pela nossa volta)
    for _ in 0..50 { if fer_rt::rodovia::mandar(to, kind, p) >= 0 { return true; } sys::sleep_ms(0); }
    false
}
fn to_parent(m: &FromApp) { let (k, p) = m.encode(); let _ = send(parent(), k, &p); }

fn read_file(path: &str, max: usize) -> Option<Vec<u8>> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut out = Vec::new();
    if let Ok((_, len)) = sys::stat(path) { let _ = out.try_reserve_exact((len as usize).min(max)); }
    let mut buf = [0u8; 4096];
    loop {
        let n = sys::read(fd as u64, &mut buf);
        if n <= 0 { break; }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() >= max { out.truncate(max); break; }
    }
    sys::close(fd as u64);
    Some(out)
}
fn write_file(path: &str, b: &[u8]) {
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { return; }
    let _ = sys::write(fd as u64, b);
    sys::close(fd as u64);
}

/// A rede deste processo: fala direto com o `net-svc` (a interface só passou o endpoint dele).
/// C3.186: o que nao coube na fila do `net-svc` (8 mensagens) espera aqui e vai na proxima volta; fila cheia nao desliga mais
/// a rede (so o servico ter sumido).
/// C3.193: os numeros dos pedidos deste processo ficam numa faixa so dele. O `net-svc` grava cada resposta em
/// `/cache/r<numero>.bin`. A interface e o navegador comecavam ambos do 1, e um navegador reaberto tambem, entao um
/// podia ler (e apagar) a resposta do outro.
struct Net { ep: u32, hello_at: u64, hello_pending: bool, outbox: VecDeque<(u16, Vec<u8>)>, id_base: u32,
    /// numero na rede -> numero do pedido no navegador (os 16 bits de baixo nao bastam: o contador dele passa de 65535)
    ids: Vec<(u32, u32)> }
/// Faixa dos pedidos do navegador: acima de 2^30, 65536 numeros por abertura (a interface fica embaixo).
fn id_base_for(pid: u32) -> u32 { 0x4000_0000 + (pid % 0x3FFF) * 0x1_0000 }
impl Net {
    fn wire(&self, id: u32) -> u32 { self.id_base + (id & 0xFFFF) }
    fn local_id(&mut self, wire: u32) -> u32 {
        match self.ids.iter().rposition(|&(w, _)| w == wire) { Some(i) => self.ids.remove(i).1, None => wire - self.id_base }
    }
    fn on_message(&mut self, app: &mut WebApp, kind: u16, p: &[u8]) {
        let s = &mut app.shell;
        match kind {
            np::K_STATE if p.len() >= 12 => {
                self.hello_pending = false;
                let (mut ip, mut mac) = ([0u8; 4], [0u8; 6]);
                ip.copy_from_slice(&p[1..5]);
                mac.copy_from_slice(&p[5..11]);
                s.net_state(p[0], ip, mac, p[11] != 0);
            }
            np::K_DONE => if let Some(mut d) = np::decode_done(p) {
                // so as respostas da faixa deste processo
                if d.id < self.id_base || d.id >= self.id_base + 0x1_0000 { return; }
                let wire = d.id;
                d.id = self.local_id(wire);
                // cada resposta vem num arquivo; lida, é apagada
                let body = s.net_body_cap(&d).and_then(|cap| { let path = np::cache_path(wire); let b = read_file(&path, cap); let _ = sys::unlink(&path); b });
                if body.is_none() { let _ = sys::unlink(&np::cache_path(wire)); }
                // C23: endereço final depois de redirecionamento (os links relativos partem dele)
                if let Some(u) = read_file(&np::url_path(wire), netcore::MAX_URL) { let _ = sys::unlink(&np::url_path(wire)); if let Ok(u) = core::str::from_utf8(&u) { s.net_final_url(d.id, u); } }
                s.net_done(&d, body.as_deref());
            },
            _ => {}
        }
    }
    /// Manda o que couber; fila cheia (EAGAIN) fica para a proxima volta; servico sumido desliga a rede.
    fn flush(&mut self, app: &mut WebApp) {
        while let Some((k, p)) = self.outbox.front() {
            // C27: pedidos ao net-svc pela ida dele; as respostas voltam pela nossa volta
            let r = fer_rt::rodovia::mandar(self.ep, *k, p);
            if r >= 0 { self.outbox.pop_front(); continue; }
            if r == -11 { return; }
            println!("[navegador] net-svc nao existe mais (errno {}); sem rede", r);
            self.ep = 0;
            self.outbox.clear();
            app.shell.net_lost();
            return;
        }
    }
    fn pump(&mut self, app: &mut WebApp, now: u64) {
        if self.ep == 0 { return; }
        self.flush(app);
        while let Some(r) = app.shell.take_net_request() {
            let id = self.wire(r.id);
            self.ids.push((id, r.id));
            if self.ids.len() > 4096 { self.ids.remove(0); }
            if !r.body.is_empty() { write_file(&np::body_path(id), &r.body); }
            for part in np::encode_req(id, r.mode, &r.url) { if self.outbox.len() < 512 { self.outbox.push_back((np::K_REQ, part)); } }
        }
        let every = if app.shell.net_info().state == 2 { 10_000 } else { 1_000 };
        if !self.hello_pending && now.saturating_sub(self.hello_at) >= every {
            self.hello_at = now;
            self.hello_pending = true;
            self.outbox.push_back((np::K_HELLO, Vec::new()));
        }
        self.flush(app);
        if self.ep == 0 { return; }
        if self.hello_pending && now.saturating_sub(self.hello_at) > 5_000 { self.hello_pending = false; }
    }
}

/// Superfície compartilhada com a interface: quadrada, do maior lado da tela (serve em qualquer rotação).
struct Surface { px: *mut u32, side: usize }
impl Surface {
    /// Copia o corpo da janela; só as linhas que mudaram. Devolve `(y0, y1)` mudadas (vazio = nada mudou).
    fn put(&mut self, cv: &fer_core::gfx::Canvas, bx: usize, by: usize, bw: usize, bh: usize, force: bool) -> (usize, usize) {
        let (bw, bh) = (bw.min(self.side), bh.min(self.side));
        let (mut y0, mut y1) = (usize::MAX, 0);
        for y in 0..bh {
            let src = &cv.px[(by + y) * cv.w + bx..(by + y) * cv.w + bx + bw];
            // SEGURANCA: a superficie tem `side`x`side` pixels (o kernel a alocou e a mapeou aqui e na interface)
            let dst = unsafe { core::slice::from_raw_parts_mut(self.px.add(y * self.side), bw) };
            if force || dst != src { dst.copy_from_slice(src); y0 = y0.min(y); y1 = y + 1; }
        }
        if y0 == usize::MAX { (0, 0) } else { (y0, y1) }
    }
}

fn main() -> u8 {
    fer_core::set_js_clock(sys::time_ms);
    let mut buf = [0u8; 72];
    // espera o tamanho da tela e o endpoint da rede (a interface manda logo depois de lançar)
    let t0 = sys::time_ms();
    let cfg = loop {
        // so a interface alcanca este processo (o kernel fixou isso quando ela o lancou): quem mandou a configuracao e ela
        if sys::recv_nowait(&mut buf) >= 0 && !app_protocol::note_parent(&buf) {
            let (k, len) = (u16::from_le_bytes([buf[4], buf[5]]), (buf[6] as usize).min(64));
            if let Some(ToApp::Config { w, h, net_ep, unix, .. }) = ToApp::decode(k, &buf[8..8 + len]) { app_protocol::set_parent_endpoint(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])); break (w as usize, h as usize, net_ep, unix); }
        }
        if sys::time_ms().saturating_sub(t0) > 10_000 { println!("[navegador] a interface nao mandou a configuracao"); return 2; }
        sys::sleep_ms(2);
    };
    let (w, h, net_ep, unix) = cfg;
    println!("[navegador] a interface esta no endpoint {}", parent());
    let _ = fer_rt::rodovia::mandar(parent(), app_protocol::KIND_HELLO, &[app_protocol::VERSION]);
    let _ = fer_rt::rodovia::mandar(parent(), app_protocol::KIND_TITLE, "Navegador".as_bytes());
    let side = (w.max(h) as u32).min(MAX_SIDE);
    let (px, _) = match sys::app_surface_alloc(side, side) {
        Ok(s) => s,
        Err(e) => { println!("[navegador] superficie {}x{} recusada (errno {})", side, side, -e); return 3; }
    };
    let mut surf = Surface { px, side: side as usize };
    if let Err(e) = app_protocol::publish_surface(px as u64, side, side) { println!("[navegador] a interface recusou a superficie ({})", e); return 4; }
    println!("[navegador] processo proprio: tela {}x{}, superficie {}x{}, rede no endpoint {}", w, h, side, side, net_ep);

    let mut app = WebApp::new(w, h);
    // C3.193: páginas com CSS de verdade (caixas, flex, grid); `css=0` em /config/navegador.cfg volta ao desenho antigo
    let css_off = read_file(OPTS, 4096).is_some_and(|b| alloc::string::String::from_utf8_lossy(&b).lines().any(|l| l.trim() == "css=0"));
    app.shell.set_css_engine(!css_off);
    println!("[navegador] motor de CSS: {}", if css_off { "desligado (css=0)" } else { "ligado" });
    let (mut unix0, mut mono0) = (unix, sys::time_ms());
    app.set_time(unix0);
    let mut net = Net { ep: net_ep, hello_at: 0, hello_pending: false, outbox: VecDeque::new(), id_base: id_base_for(sys::getpid() as u32), ids: Vec::new() };
    println!("[navegador] pedidos de rede na faixa {:#x}..", net.id_base);
    let (mut visible, mut force, mut last) = (true, true, sys::time_ms());
    let mut last_frame = 0u64;
    // C3.190: mensagem que acordou o app pausado (tratada no comeco da volta seguinte)
    let mut held: Option<[u8; 72]> = None;
    prio(true);
    let mut console_at = 0u64;
    loop {
        // mensagens: da interface (toque, teclas, pulso) e do net-svc (respostas)
        let mut got = 0;
        while got < 64 && (held.take().map(|m| { buf = m; }).is_some() || sys::recv_nowait(&mut buf) >= 0) {
            got += 1;
            let from = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            let (k, len) = (u16::from_le_bytes([buf[4], buf[5]]), (buf[6] as usize).min(64));
            let p = &buf[8..8 + len];
            if from == parent() {
                match ToApp::decode(k, p) {
                    Some(ToApp::Config { w, h, net_ep, unix, .. }) => {
                        app.resize((w as usize).min(side as usize), (h as usize).min(side as usize));
                        if net_ep != 0 { net.ep = net_ep; }
                        unix0 = unix; mono0 = sys::time_ms();
                        app.set_time(unix);
                        force = true;
                    }
                    Some(ToApp::Pointer { x, y, down }) => app.pointer(x as f32, y as f32, down),
                    Some(ToApp::Key(key)) => app.key(key),
                    Some(ToApp::CloseStep) => app.close_step(),
                    Some(ToApp::Ping(n)) => to_parent(&FromApp::Pong(n)),
                    Some(ToApp::Visible(v)) => { visible = v; if v { force = true; } prio(v); }
                    Some(ToApp::Event { code: fer_core::webproto::EV_STYLE, arg }) => { app.shell.set_style(arg as u8); force = true; println!("[navegador] estilo: {}", fer_core::theme::key(arg as u8)); } // C32
                    Some(ToApp::FsDone(_) | ToApp::DrivesChanged | ToApp::Event { .. }) | None => {}
                }
            } else if from == net.ep {
                net.on_message(&mut app, k, p);
            }
        }
        let now = sys::time_ms();
        // C3.189: escondido (janela fechada ou outro app na frente), os scripts e timers da página andam a cada 200 ms
        if visible || now.saturating_sub(last) >= 200 {
            let dt = now.saturating_sub(last) as f32 / 1000.0;
            last = now;
            app.set_time(unix0 + now.saturating_sub(mono0) / 1000);
            // C24 (N2½): `requestAnimationFrame` só nas voltas que podem mandar quadro (a cadência de `FRAME_MS`)
            app.shell.set_frame_planned(visible && now.saturating_sub(last_frame) >= FRAME_MS);
            app.update(dt.min(0.1));
        }
        net.pump(&mut app, now);
        for m in app.take_out() { to_parent(&m); }
        // quadro novo (escondido, só guarda o estado: o cartão dos apps abertos usa o último quadro)
        if visible && (force || (app.needs_redraw() && sys::time_ms().saturating_sub(last_frame) >= FRAME_MS)) {
            last_frame = sys::time_ms();
            let (cv, b) = app.render();
            let (bx, by, bw, bh) = (b.x as usize, b.y as usize, b.w as usize, b.h as usize);
            let (y0, y1) = surf.put(cv, bx, by, bw, bh, force);
            if y1 > y0 || force {
                let bw = bw.min(surf.side);
                let bh = bh.min(surf.side);
                to_parent(&FromApp::Frame { w: bw as u16, h: bh as u16, stride: surf.side as u16, y0: y0.min(bh) as u16, y1: if force { bh as u16 } else { y1 as u16 } });
            }
            force = false;
        }
        // C18: a cada 5 s e so os ultimos 32 KiB (uma pagina como o YouTube enche o console; regravar 256 KiB a cada 2 s
        // ocupava o trabalhador de arquivos do kernel, que e um so para todos os processos)
        if now.saturating_sub(console_at) >= 5000 {
            console_at = now;
            if let Some(t) = app.shell.take_js_console() { let b = t.as_bytes(); write_file(CONSOLE, &b[b.len().saturating_sub(32 * 1024)..]); }
        }
        // C3.190: escondido e sem trabalho = PAUSADO: fica parado no kernel esperando a proxima mensagem (zero processador,
        // sem acordar a cada 50 ms). `Visible(true)` da interface acorda na hora; um pedido respondido tambem.
        //   Os scripts e timers da pagina ficam parados junto (como no celular); carregamento em andamento continua.
        if !visible && !app.busy() && net.outbox.is_empty() {
            let mut m = [0u8; 72];
            if sys::recv(&mut m) >= 0 { held = Some(m); }
            continue;
        }
        // C25: parado, 16 ms (o ritmo dos quadros; antes 8 ms, 125 acordadas por segundo sem nada acontecendo); com a tela
        // apagada e sem trabalho, 250 ms (os pedidos de rede respondidos e o "Visible" da interface chegam na volta seguinte)
        sys::sleep_ms(if app.busy() { 1 } else if got > 0 { 2 } else if net.outbox.is_empty() { sys::pace(16, 250, 1000) } else { 16 });
    }
}
