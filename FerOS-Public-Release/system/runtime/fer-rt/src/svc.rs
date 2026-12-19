//! C22: os dois lados do `svc_protocol` (drivers em processo próprio).
//!
//! - `Server`: dentro do serviço. Aprende quem é a interface, clona a área que ela criou e responde os pedidos.
//! - `Client`: dentro da interface. Cria a área, manda os pedidos e espera a resposta com prazo; quem chama diz como
//!   esperar (no laço da interface: deixar a tela andar entre uma olhada e outra).
//!
//! C27: pelas **duas rodovias** (`rodovia`). O pedido vai pela ida reservando o lugar da resposta; a resposta volta pela
//! volta e sempre cabe, então o serviço responde e segue (antes tentava de novo a cada 1 ms, até 50 vezes, parado, quando
//! a fila da interface estava cheia de eventos de outros). Os eventos vão pela volta sem nunca esperar: recusado, o
//! evento fica guardado e sai na próxima volta do serviço. E o serviço parado dorme em `wait` até o próximo pedido, em
//! vez de acordar a cada tantos ms para olhar uma fila vazia.
use crate::kernel_kit::{self as kk, Area};
use crate::rodovia::{self, Carta};
use crate::svc_protocol::*;
use crate::{app_protocol, sys};

/// C27: eventos que esperam lugar na volta da interface (saem no próximo `poll`).
const HELD_EVENTS: usize = 8;

/// O que o serviço faz com cada pedido e com as outras mensagens.
pub trait Handler {
    /// `area[..r.n]` traz os dados do pedido; a resposta vai em `area[..n]`. Devolve `(resultado, n)`.
    fn request(&mut self, r: Req, area: &mut [u8]) -> (i64, u32);
    /// Mensagem que não é do protocolo comum.
    fn other(&mut self, _kind: u16, _payload: &[u8]) {}
}

pub struct Server {
    area: Option<Area>,
    pub requests: u64,
    /// C27: mensagem que chegou durante `wait` (o `poll` seguinte a atende primeiro).
    held: Option<[u8; 72]>,
    /// C27: eventos recusados pela volta cheia, esperando a próxima volta (`(tipo, tamanho, dados)`).
    events: [(u16, u8, [u8; 64]); HELD_EVENTS],
    n_events: usize,
    /// C27: eventos que nem couberam em `events` (perdidos) e respostas que não couberam (o cliente não reservou).
    pub events_lost: u32,
    pub replies_lost: u32,
}

impl Server {
    /// Espera o `KIND_PARENT` da interface (até 3 s).
    pub fn new() -> Server {
        let _ = app_protocol::parent_endpoint();
        Server { area: None, requests: 0, held: None, events: [(0, 0, [0; 64]); HELD_EVENTS], n_events: 0, events_lost: 0, replies_lost: 0 }
    }
    /// C27: dorme até chegar um pedido (ou qualquer mensagem) ou passar `ms`. Devolve `true` se chegou mensagem (o
    /// `poll` seguinte a atende). Substitui o `sleep_ms` fixo dos laços dos serviços: o pedido acorda o serviço na hora.
    pub fn wait(&mut self, ms: u64) -> bool {
        if self.held.is_some() || self.n_events > 0 { return true; }
        let mut m = [0u8; 72];
        if rodovia::esperar_ms(&mut m, ms) >= 0 { self.held = Some(m); true } else { false }
    }
    fn next(&mut self, m: &mut [u8; 72]) -> bool {
        if let Some(h) = self.held.take() { *m = h; return true; }
        rodovia::receber(m, 0) >= 0
    }
    /// C27: manda os eventos guardados enquanto a volta tiver lugar.
    fn flush_events(&mut self) {
        let mut sent = 0;
        while sent < self.n_events {
            let (k, n, d) = self.events[sent];
            if rodovia::avisar(app_protocol::parent_endpoint(), k, &d[..n as usize]) < 0 { break; }
            sent += 1;
        }
        if sent > 0 { self.events.copy_within(sent..self.n_events, 0); self.n_events -= sent; }
    }
    /// C27: evento pela volta; recusado (volta cheia), guarda para a próxima volta. Nunca espera.
    fn push_event(&mut self, kind: u16, payload: &[u8]) {
        self.flush_events();
        let n = payload.len().min(64);
        if self.n_events == 0 && rodovia::avisar(app_protocol::parent_endpoint(), kind, &payload[..n]) >= 0 { return; }
        if self.n_events == HELD_EVENTS { self.events_lost += 1; return; }
        let mut d = [0u8; 64];
        d[..n].copy_from_slice(&payload[..n]);
        self.events[self.n_events] = (kind, n as u8, d);
        self.n_events += 1;
    }
    pub fn has_area(&self) -> bool { self.area.is_some() }
    /// C22: a página de folga depois dos dados (`AREA_DATA..`): estado que o serviço publica sem mensagem (o anel de
    /// relatórios do toque, por exemplo). Fora do alcance dos pedidos.
    pub fn tail(&self) -> Option<*mut u8> {
        // SEGURANCA: a área tem AREA_PAGES páginas (AREA_DATA + 4 KiB) mapeadas
        self.area.as_ref().map(|a| unsafe { a.address().add(AREA_DATA) })
    }
    /// Lê tudo o que chegou e atende. Devolve quantos pedidos atendeu.
    pub fn poll(&mut self, h: &mut dyn Handler) -> usize {
        let mut m = [0u8; 72];
        let mut served = 0;
        self.flush_events();
        while self.next(&mut m) {
            let carta = Carta::new(m);
            let from = u32::from_le_bytes([m[0], m[1], m[2], m[3]]);
            let kind = u16::from_le_bytes([m[4], m[5]]);
            let len = (m[6] as usize).min(64);
            let p = &m[8..8 + len];
            // só a interface (quem nos lançou) manda pedidos; o kernel carimba o remetente
            if from != app_protocol::parent_endpoint() { continue; }
            match kind {
                app_protocol::KIND_PARENT => {}
                K_AREA if p.len() >= 4 && self.area.is_none() => {
                    let id = i32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    match Area::clone_from("fer:svc:dados", id, kk::B_READ_AREA | kk::B_WRITE_AREA) {
                        Ok(a) => self.area = Some(a),
                        Err(e) => crate::println!("[svc] nao consegui clonar a area {}: {:?}", id, e),
                    }
                }
                K_CRASH_TEST => {
                    crate::println!("[svc] teste de auto-recuperacao: caindo de proposito");
                    // SEGURANCA: de propósito: escrita em endereço nulo derruba só este processo
                    unsafe { core::ptr::write_volatile(core::ptr::null_mut::<u32>(), 0xDEAD) };
                }
                K_REQ => {
                    let Some(r) = Req::decode(p) else {
                        // C27: pedido ilegível: responde mesmo assim (o cliente reservou o lugar e espera)
                        if carta.quer_resposta() { let _ = rodovia::responder(from, K_RSP, &Rsp { seq: 0, res: -22, n: 0, flags: 0 }.encode()); }
                        continue
                    };
                    let (res, n) = match self.area.as_ref() {
                        Some(a) if (r.n as usize) <= AREA_DATA => {
                            // SEGURANCA: a área tem AREA_PAGES páginas mapeadas aqui; a interface só mexe nela entre o
                            // K_REQ e o K_RSP do mesmo pedido (um por vez)
                            let s = unsafe { core::slice::from_raw_parts_mut(a.address(), AREA_DATA) };
                            h.request(r, s)
                        }
                        _ => (-5, 0),
                    };
                    self.requests += 1;
                    served += 1;
                    let rsp = Rsp { seq: r.seq, res, n: n.min(AREA_DATA as u32), flags: 0 }.encode();
                    // C27: pela volta, com o lugar que o pedido reservou: entra na hora, sem tentar de novo
                    if rodovia::devolver(&carta, K_RSP, &rsp) < 0 { self.replies_lost += 1; }
                }
                _ => h.other(kind, p),
            }
        }
        served
    }
    pub fn hello(&mut self, text: &str) { let n = text_len(text); self.push_event(K_HELLO, &text.as_bytes()[..n]); }
    pub fn event(&mut self, payload: &[u8]) { self.push_event(K_EVENT, payload); }
    /// C27: toca a campainha da interface (ela acorda na hora; o que aconteceu ela lê pelo anel ou pelo evento).
    pub fn ring(&mut self) -> bool { rodovia::avisar(app_protocol::parent_endpoint(), K_ACORDA, &[]) >= 0 }
}

fn text_len(text: &str) -> usize {
    let mut n = text.len().min(64);
    while !text.is_char_boundary(n) { n -= 1; }
    n
}

/// Texto curto (até 64 bytes, cortado em fronteira de caractere), pela volta. Nunca espera (C27).
pub fn send_text(kind: u16, text: &str) -> bool {
    rodovia::avisar(app_protocol::parent_endpoint(), kind, &text.as_bytes()[..text_len(text)]) >= 0
}

/// Por que um pedido não teve resposta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallErr { NoService, Send, Timeout, Died }

pub struct Client { pub ep: u32, pub pid: u32, area: Area, seq: u32, pub timeouts: u32 }

impl Client {
    /// Depois do `spawn`: cria a área e manda o "eu sou o seu pai" + o id da área.
    pub fn attach(ep: u32, pid: u32, name: &str) -> Result<Client, kk::KitErr> {
        let area = Area::create(name, AREA_PAGES, kk::B_READ_AREA | kk::B_WRITE_AREA | kk::B_CLONEABLE_AREA)?;
        let _ = rodovia::mandar(ep, app_protocol::KIND_PARENT, &[app_protocol::VERSION]);
        let _ = rodovia::mandar(ep, K_AREA, &area.id().to_le_bytes());
        Ok(Client { ep, pid, area, seq: 0, timeouts: 0 })
    }
    /// C22: a página de folga depois dos dados (o serviço publica estado ali; veja `Server::tail`).
    pub fn tail(&self) -> *mut u8 {
        // SEGURANCA: área própria com AREA_PAGES páginas (AREA_DATA + 4 KiB)
        unsafe { self.area.address().add(AREA_DATA) }
    }
    pub fn data(&mut self) -> &mut [u8] {
        // SEGURANCA: área própria com AREA_PAGES páginas; o serviço só mexe nela durante um pedido
        unsafe { core::slice::from_raw_parts_mut(self.area.address(), AREA_DATA) }
    }
    /// C22: um comando sem esperar a resposta (só `a`/`b`, sem área). Nunca espera: se a ida do serviço estiver
    /// cheia (ou já há pedidos demais em andamento), o comando se perde (devolve `false`).
    /// C27: vai como pedido (reserva o lugar da resposta): quem quer o resultado o pega por `seq`, sem parar.
    pub fn post(&mut self, op: u16, a: u64, b: u64) -> bool {
        self.seq = self.seq.wrapping_add(1);
        rodovia::pedir(self.ep, K_REQ, &Req { seq: self.seq, op, a, b, n: 0 }.encode()) >= 0
    }
    /// C22.6: número do último pedido mandado (para quem usa `post` e espera a resposta sem parar, por `seq`).
    pub fn seq(&self) -> u32 { self.seq }
    /// Um pedido: `input` vai para a área; a resposta (`res`, bytes em `data()[..n]`). `recv` entrega as respostas
    /// deste serviço já separadas pela interface; `pause` deixa o resto andar entre uma olhada e outra.
    pub fn call(&mut self, op: u16, a: u64, b: u64, input: &[u8], timeout_ms: u64,
                recv: &mut dyn FnMut() -> Option<Rsp>, pause: &mut dyn FnMut()) -> Result<(i64, usize), CallErr> {
        if input.len() > AREA_DATA { return Err(CallErr::Send); }
        while recv().is_some() {} // respostas velhas (de um pedido que venceu o prazo)
        self.data()[..input.len()].copy_from_slice(input);
        self.seq = self.seq.wrapping_add(1);
        let r = Req { seq: self.seq, op, a, b, n: input.len() as u32 };
        // C27: pela ida, reservando o lugar da resposta. Ida cheia: a tela anda (`pause`) e tenta de novo, até o prazo
        let t0 = sys::time_ms();
        loop {
            if rodovia::pedir(self.ep, K_REQ, &r.encode()) >= 0 { break; }
            if sys::time_ms().saturating_sub(t0) > timeout_ms.min(2000) { return Err(CallErr::Send); }
            pause();
        }
        let mut spins = 0u32;
        loop {
            while let Some(rsp) = recv() {
                if rsp.seq == self.seq { return Ok((rsp.res, (rsp.n as usize).min(AREA_DATA))); }
            }
            spins += 1;
            if spins % 64 == 0 && !sys::proc_alive(self.pid) { return Err(CallErr::Died); }
            if sys::time_ms().saturating_sub(t0) > timeout_ms { self.timeouts += 1; return Err(CallErr::Timeout); }
            pause();
        }
    }
}
