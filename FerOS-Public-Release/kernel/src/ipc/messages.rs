//! IPC de mensagens com filas limitadas por endpoint.
//! Implementado apenas com `core`, para poder ser compartilhado por host e bare-metal.
//!
//! C27: **duas rodovias**. Cada endpoint tem a fila de IDA (comandos e pedidos que chegam para ele atender) e a de VOLTA
//! (respostas aos pedidos que ele fez e eventos). Uma não trava a outra, e a resposta tem lugar garantido: quem pede com
//! `P_QUER_RESPOSTA` reserva um lugar na própria volta (`fer_abi::rodovia`).
//!
//! Identidade: o `from` de toda mensagem e carimbado pelo KERNEL a partir do endpoint do
//! processo chamador; o usuario nunca escolhe o remetente. Quem pode enviar para quem e
//! decidido por uma mascara de destinos por processo (`may_send`).
use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, Ordering};

pub type TaskId = u32;
/// C3.191: 32 (era 16): um por processo do grupo (agora ate 16) com folga; os enderecos continuam `1..32`.
pub const MAX_ENDPOINTS: usize = 32;
/// C3.188: 32 (era 8). Com o navegador, o Arquivos, o Imagens e o Vídeos em processos próprios, a interface recebe de
/// muito mais gente (quadros, pulsos, pedidos da caixa de correio, rede, FerMedia): 8 lugares enchiam e mensagens se
/// perdiam (um pedido perdido deixava o app esperando 20 s).
pub const QUEUE_CAPACITY: usize = IDA_CAPACITY;
/// C27: lugares de cada pista (a ida mantém os 32 de antes; a volta é a fila das respostas e eventos).
pub const IDA_CAPACITY: usize = fer_abi::rodovia::IDA_CAP;
pub const VOLTA_CAPACITY: usize = fer_abi::rodovia::VOLTA_CAP;
pub const MAX_PAYLOAD: usize = 64;
pub use fer_abi::rodovia::{P_IDA, P_QUER_RESPOSTA, P_RESPOSTA, P_VOLTA, R_IDA, R_VOLTA, MAX_PEDIDOS_POR_DESTINO, MAX_RESERVAS};

/// Enderecos de servico bem conhecidos (ids de endpoint, `1..32`).
pub const SVC_ROOT_MANAGER: TaskId = 1;
pub const SVC_SHELL: TaskId = 2;

/// Mascara de destinos permitidos: bit `n` = pode enviar ao endpoint `n` (`n < 32`).
pub const fn send_bit(id: TaskId) -> u32 { if id < 32 { 1 << id } else { 0 } }
pub const fn may_send(mask: u32, to: TaskId) -> bool { send_bit(to) & mask != 0 }

/// Protocolo Shell <-> Root Manager (campo `kind` da mensagem).
pub mod proto {
    /// payload = caminho do arquivo a ler.
    pub const K_READ_REQ: u16 = 1;
    /// payload = bytes do arquivo (resposta de sucesso).
    pub const K_DATA: u16 = 2;
    /// payload = motivo em texto (acesso negado pela politica).
    pub const K_DENIED: u16 = 3;
    /// payload = 1 byte com o errno positivo da falha (politica permitiu, a leitura falhou).
    pub const K_ERROR: u16 = 4;
    /// encerra o Root Manager (so aceito do Shell).
    pub const K_SHUTDOWN: u16 = 9;

    /// Politica de referencia do Root Manager para `K_READ_REQ`. O Root Manager em
    /// Ring 3 (`user.S`) implementa exatamente esta regra; os testes comparam os dois.
    /// Permite apenas `/public/<algo>` sem `..` e sem bytes NUL.
    pub fn rm_allows(path: &[u8]) -> bool {
        path.len() > b"/public/".len()
            && path.starts_with(b"/public/")
            && !path.contains(&0)
            && !path.windows(2).any(|w| w == b"..")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    pub from: TaskId,
    pub to: TaskId,
    pub kind: u16,
    pub len: u8,
    /// C27: pista e papel (`fer_abi::rodovia::P_*`, já normalizado). 0 = ida sem resposta (o `SYS_SEND` de sempre).
    pub lane: u8,
    pub payload: [u8; MAX_PAYLOAD],
}

impl Message {
    pub const fn empty() -> Self {
        Self { from: 0, to: 0, kind: 0, len: 0, lane: 0, payload: [0; MAX_PAYLOAD] }
    }
    /// C27: a mesma mensagem, noutra pista (`p` já normalizado por `fer_abi::rodovia::normaliza`).
    pub const fn on_lane(mut self, p: u8) -> Self { self.lane = p; self }
    pub const fn is_volta(&self) -> bool { self.lane as u64 & P_VOLTA != 0 }

    pub fn new(from: TaskId, to: TaskId, kind: u16, data: &[u8]) -> Result<Self, IpcError> {
        if data.len() > MAX_PAYLOAD { return Err(IpcError::PayloadTooLarge); }
        let mut msg = Self::empty();
        msg.from = from;
        msg.to = to;
        msg.kind = kind;
        msg.len = data.len() as u8;
        msg.payload[..data.len()].copy_from_slice(data);
        Ok(msg)
    }

    pub fn data(&self) -> &[u8] { &self.payload[..self.len as usize] }

    /// Tamanho da mensagem como o usuario a recebe (ABI).
    pub const WIRE_SIZE: usize = 8 + MAX_PAYLOAD;

    /// Layout ABI (little-endian): `from:u32 @0`, `kind:u16 @4`, `len:u8 @6`, pista @7 (C27; antes sempre 0),
    /// `payload[64] @8` (completado com zeros; nada alem de `len` carrega dados).
    pub fn to_wire(&self) -> [u8; Self::WIRE_SIZE] {
        let mut w = [0u8; Self::WIRE_SIZE];
        w[0..4].copy_from_slice(&self.from.to_le_bytes());
        w[4..6].copy_from_slice(&self.kind.to_le_bytes());
        w[6] = self.len;
        w[7] = self.lane;
        let n = self.len as usize;
        w[8..8 + n].copy_from_slice(&self.payload[..n]);
        w
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpcError {
    InvalidTaskId,
    EndpointTableFull,
    EndpointNotFound,
    QueueFull,
    PayloadTooLarge,
    SelfSend,
    PermissionDenied,
    /// `claim` de um endpoint que ja existe.
    EndpointExists,
}

impl IpcError {
    /// Valor de retorno de syscall (`-errno`).
    pub const fn to_ret(self) -> i64 {
        match self {
            IpcError::InvalidTaskId | IpcError::SelfSend => -22,  // EINVAL
            IpcError::EndpointTableFull => -12,                  // ENOMEM
            IpcError::EndpointNotFound => -3,                    // ESRCH
            IpcError::QueueFull => -11,                          // EAGAIN
            IpcError::PayloadTooLarge => -90,                    // EMSGSIZE
            IpcError::PermissionDenied => -13,                   // EACCES
            IpcError::EndpointExists => -17,                     // EEXIST
        }
    }
}

/// C27: uma pista (fila circular de `N` lugares).
#[derive(Clone, Copy)]
struct Lane<const N: usize> { head: usize, tail: usize, count: usize, queue: [Message; N] }

impl<const N: usize> Lane<N> {
    const fn empty() -> Self { Self { head: 0, tail: 0, count: 0, queue: [Message::empty(); N] } }
    /// Esvazia sem copiar a fila inteira pela pilha (a volta tem 64 lugares).
    fn clear(&mut self) {
        for m in self.queue.iter_mut() { m.len = 0; m.payload = [0; MAX_PAYLOAD]; }
        self.head = 0; self.tail = 0; self.count = 0;
    }
    fn push(&mut self, msg: Message) {
        self.queue[self.tail] = msg;
        self.tail = (self.tail + 1) % N;
        self.count += 1;
    }
    fn pop(&mut self) -> Option<Message> {
        if self.count == 0 { return None; }
        let msg = self.queue[self.head];
        self.queue[self.head] = Message::empty();
        self.head = (self.head + 1) % N;
        self.count -= 1;
        Some(msg)
    }
}

#[derive(Clone, Copy)]
struct Endpoint {
    active: bool,
    id: TaskId,
    /// C3.193: enderecos que ja mandaram mensagem para este (bit `n` = o endpoint `n`). O dono deste endpoint pode
    /// RESPONDER a eles mesmo sem o bit na mascara de destinos. Quem puxou a conversa ja tinha permissao para falar com
    /// ele. Sem isso o `net-svc` (que so alcanca a interface) nao respondia ao navegador em processo proprio, e a pagina
    /// ficava para sempre em "Conectando a rede".
    contacted_by: u32,
    /// C27: pista de ida (pedidos e comandos para este endpoint atender).
    ida: Lane<IDA_CAPACITY>,
    /// C27: pista de volta (respostas aos pedidos deste endpoint e eventos para ele).
    volta: Lane<VOLTA_CAPACITY>,
    /// C27: lugares da volta guardados para respostas ainda não chegadas (soma de `owed`).
    reserved: u8,
    /// C27: `owed[n]` = respostas que o endpoint `n` ainda deve a este (pedidos com `P_QUER_RESPOSTA` em andamento).
    owed: [u8; MAX_ENDPOINTS],
}

impl Endpoint {
    const fn empty() -> Self {
        Self { active: false, id: 0, contacted_by: 0, ida: Lane::empty(), volta: Lane::empty(), reserved: 0, owed: [0; MAX_ENDPOINTS] }
    }
    /// Reaproveita a entrada para `id` (no lugar: a entrada tem ~7 KiB, não passa pela pilha).
    fn reset(&mut self, id: TaskId) {
        self.ida.clear(); self.volta.clear();
        self.active = true; self.id = id; self.contacted_by = 0; self.reserved = 0; self.owed = [0; MAX_ENDPOINTS];
    }
    fn wipe(&mut self) { self.reset(0); self.active = false; }
    /// Lugares da volta livres para EVENTOS (os reservados ficam para as respostas).
    fn event_room(&self) -> bool { self.volta.count + (self.reserved as usize) < VOLTA_CAPACITY }
    fn pending(&self) -> usize { self.ida.count + self.volta.count }
}

/// C27: contadores das rodovias (diagnóstico).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaneStats {
    /// respostas entregues pela reserva (nunca acharam fila cheia)
    pub replies: u64,
    /// eventos recusados por volta cheia (o remetente soube na hora, sem esperar)
    pub events_refused: u64,
    /// pedidos recusados na ida cheia ou por reservas demais (quem pediu soube na hora)
    pub requests_refused: u64,
    /// reservas devolvidas porque quem devia a resposta saiu (serviço caiu)
    pub reservations_freed: u64,
}

struct State { endpoints: [Endpoint; MAX_ENDPOINTS], stats: LaneStats }
impl State {
    const fn new() -> Self { Self { endpoints: [Endpoint::empty(); MAX_ENDPOINTS], stats: LaneStats { replies: 0, events_refused: 0, requests_refused: 0, reservations_freed: 0 } } }
    fn find(&self, id: TaskId) -> Option<usize> { self.endpoints.iter().position(|e| e.active && e.id == id) }
}

/// Broker IPC global com spinlock curto. Não bloqueia enquanto espera mensagens:
/// `receive` retorna `Ok(None)` quando a fila está vazia.
pub struct Ipc {
    locked: AtomicBool,
    state: UnsafeCell<State>,
}
unsafe impl Sync for Ipc {}

impl Ipc {
    pub const fn new() -> Self { Self { locked: AtomicBool::new(false), state: UnsafeCell::new(State::new()) } }

    fn with_state<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        while self.locked.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            spin_loop();
        }
        // SAFETY: the atomic lock grants exclusive access to State.
        let result = f(unsafe { &mut *self.state.get() });
        self.locked.store(false, Ordering::Release);
        result
    }

    pub fn register(&self, id: TaskId) -> Result<(), IpcError> {
        if id == 0 { return Err(IpcError::InvalidTaskId); }
        self.with_state(|s| {
            if s.endpoints.iter().any(|e| e.active && e.id == id) { return Ok(()); }
            let slot = s.endpoints.iter_mut().find(|e| !e.active).ok_or(IpcError::EndpointTableFull)?;
            slot.reset(id); Ok(())
        })
    }

    /// Como `register`, mas EXCLUSIVO: falha se o endpoint ja existe (usado para alocar enderecos
    /// de filhos sem jamais compartilhar uma fila entre dois processos).
    pub fn claim(&self, id: TaskId) -> Result<(), IpcError> {
        if id == 0 { return Err(IpcError::InvalidTaskId); }
        self.with_state(|s| {
            if s.endpoints.iter().any(|e| e.active && e.id == id) { return Err(IpcError::EndpointExists); }
            let slot = s.endpoints.iter_mut().find(|e| !e.active).ok_or(IpcError::EndpointTableFull)?;
            slot.reset(id); Ok(())
        })
    }

    pub fn unregister(&self, id: TaskId) -> Result<(), IpcError> {
        self.with_state(|s| {
            let e = s.endpoints.iter_mut().find(|e| e.active && e.id == id).ok_or(IpcError::EndpointNotFound)?;
            e.wipe();
            // C3.193: ninguem mais pode "responder" a um endereco que sumiu (um processo novo no mesmo numero nao herda)
            // C27: e as respostas que ele devia não vêm mais: quem pediu ganha os lugares da volta de volta
            let mut freed = 0u64;
            for o in s.endpoints.iter_mut() {
                o.contacted_by &= !send_bit(id);
                if (id as usize) < MAX_ENDPOINTS {
                    let n = core::mem::take(&mut o.owed[id as usize]);
                    o.reserved = o.reserved.saturating_sub(n);
                    freed += n as u64;
                }
            }
            s.stats.reservations_freed += freed;
            Ok(())
        })
    }

    /// C3.193: `from` pode responder a `to` porque `to` ja mandou mensagem para ele.
    pub fn may_reply(&self, from: TaskId, to: TaskId) -> bool {
        self.with_state(|s| s.endpoints.iter().any(|e| e.active && e.id == from && e.contacted_by & send_bit(to) != 0))
    }

    /// Envia somente quando a politica do processo autoriza o endpoint de destino, ou quando e uma resposta a quem
    /// puxou a conversa (C3.193). A verificacao no broker e uma segunda barreira: nao depende apenas da syscall.
    /// C27: uma resposta devida (o destino reservou lugar para nós) também é sempre permitida.
    pub fn send_authorized(&self, msg: Message, send_mask: u32) -> Result<(), IpcError> {
        if !may_send(send_mask, msg.to) && !self.may_reply(msg.from, msg.to) && !self.reply_owed(msg) { return Err(IpcError::PermissionDenied); }
        self.send(msg)
    }

    /// C27: `msg` é a resposta que o destino espera de nós (ele reservou lugar).
    fn reply_owed(&self, msg: Message) -> bool { msg.lane as u64 & P_RESPOSTA != 0 && self.owes_reply(msg.from, msg.to) }

    /// C27: `from` deve resposta a `to` (`to` pediu com `P_QUER_RESPOSTA` e ainda não recebeu).
    pub fn owes_reply(&self, from: TaskId, to: TaskId) -> bool {
        (from as usize) < MAX_ENDPOINTS && self.with_state(|s| s.find(to).is_some_and(|t| s.endpoints[t].owed[from as usize] > 0))
    }

    /// C27: entrega na pista da mensagem. Nunca espera: sem lugar, `QueueFull` (EAGAIN) na hora.
    /// - ida: cabe na ida do destino; com `P_QUER_RESPOSTA`, reserva também um lugar na volta de quem pede;
    /// - volta-resposta devida: entra sempre (usa a reserva);
    /// - volta (evento, ou resposta não devida): só nos lugares não reservados da volta.
    pub(crate) fn send(&self, msg: Message) -> Result<(), IpcError> {
        if msg.from == 0 || msg.to == 0 { return Err(IpcError::InvalidTaskId); }
        if msg.from == msg.to { return Err(IpcError::SelfSend); }
        if msg.len as usize > MAX_PAYLOAD { return Err(IpcError::PayloadTooLarge); }
        self.with_state(|s| {
            let f = s.find(msg.from).ok_or(IpcError::EndpointNotFound)?;
            let t = s.find(msg.to).ok_or(IpcError::EndpointNotFound)?;
            let lane = msg.lane as u64;
            if lane & P_VOLTA == 0 {
                if s.endpoints[t].ida.count == IDA_CAPACITY { s.stats.requests_refused += 1; return Err(IpcError::QueueFull); }
                if lane & P_QUER_RESPOSTA != 0 {
                    let to = msg.to as usize;
                    let me = &mut s.endpoints[f];
                    let room = me.volta.count + (me.reserved as usize) < VOLTA_CAPACITY;
                    if to >= MAX_ENDPOINTS || !room || me.reserved >= MAX_RESERVAS || me.owed[to] >= MAX_PEDIDOS_POR_DESTINO {
                        s.stats.requests_refused += 1;
                        return Err(IpcError::QueueFull);
                    }
                    me.owed[to] += 1;
                    me.reserved += 1;
                }
                let e = &mut s.endpoints[t];
                e.contacted_by |= send_bit(msg.from);
                e.ida.push(msg);
                return Ok(());
            }
            let from = msg.from as usize;
            let e = &mut s.endpoints[t];
            if lane & P_RESPOSTA != 0 && from < MAX_ENDPOINTS && e.owed[from] > 0 {
                // resposta devida: a reserva garante o lugar (invariante `count + reserved <= capacidade`, e
                // `reserved >= owed[from] >= 1`). A conferência abaixo só pega um erro de contagem: recusa em vez de
                // sobrescrever a fila
                if e.volta.count >= VOLTA_CAPACITY { s.stats.events_refused += 1; return Err(IpcError::QueueFull); }
                e.owed[from] -= 1;
                e.reserved = e.reserved.saturating_sub(1);
                e.contacted_by |= send_bit(msg.from);
                e.volta.push(msg);
                s.stats.replies += 1;
                return Ok(());
            }
            if !e.event_room() { s.stats.events_refused += 1; return Err(IpcError::QueueFull); }
            e.contacted_by |= send_bit(msg.from);
            e.volta.push(msg);
            Ok(())
        })
    }

    /// Próxima mensagem de qualquer pista (a VOLTA primeiro: terminar o que já está em andamento antes de pegar
    /// trabalho novo). É o `recv` de sempre.
    pub fn receive(&self, id: TaskId) -> Result<Option<Message>, IpcError> { self.receive_lanes(id, R_IDA | R_VOLTA) }

    /// C27: próxima mensagem das pistas pedidas (`R_IDA`, `R_VOLTA`; nenhuma = as duas).
    pub fn receive_lanes(&self, id: TaskId, lanes: u64) -> Result<Option<Message>, IpcError> {
        let lanes = if lanes & (R_IDA | R_VOLTA) == 0 { R_IDA | R_VOLTA } else { lanes };
        self.with_state(|s| {
            let i = s.find(id).ok_or(IpcError::EndpointNotFound)?;
            let e = &mut s.endpoints[i];
            if lanes & R_VOLTA != 0 { if let Some(m) = e.volta.pop() { return Ok(Some(m)); } }
            if lanes & R_IDA != 0 { if let Some(m) = e.ida.pop() { return Ok(Some(m)); } }
            Ok(None)
        })
    }

    /// Mensagens esperando nas duas pistas (o escalonador acorda quem espera quando isto passa de zero).
    pub fn pending(&self, id: TaskId) -> Result<usize, IpcError> {
        self.with_state(|s| s.find(id).map(|i| s.endpoints[i].pending()).ok_or(IpcError::EndpointNotFound))
    }

    /// C27: `(ida, volta, reservados)` de um endpoint (diagnóstico e testes).
    pub fn lanes(&self, id: TaskId) -> Result<(usize, usize, u8), IpcError> {
        self.with_state(|s| s.find(id).map(|i| { let e = &s.endpoints[i]; (e.ida.count, e.volta.count, e.reserved) }).ok_or(IpcError::EndpointNotFound))
    }

    /// C27: contadores das rodovias.
    pub fn stats(&self) -> LaneStats { self.with_state(|s| s.stats) }
}

impl Default for Ipc { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn claim_is_exclusive_unlike_register() {
        let ipc = Ipc::new();
        assert_eq!(ipc.claim(5), Ok(()));
        assert_eq!(ipc.claim(5), Err(IpcError::EndpointExists), "ninguem divide uma fila");
        assert_eq!(ipc.register(5), Ok(()), "register continua idempotente");
        assert_eq!(ipc.claim(0), Err(IpcError::InvalidTaskId));
        ipc.unregister(5).unwrap();
        assert_eq!(ipc.claim(5), Ok(()), "livre de novo apos unregister");
    }

    #[test]
    fn broker_rechecks_destination_authorization() {
        let ipc = Ipc::new();
        ipc.register(1).unwrap();
        ipc.register(2).unwrap();
        let msg = Message::new(1, 2, 7, b"blocked").unwrap();
        assert_eq!(ipc.send_authorized(msg, send_bit(3)), Err(IpcError::PermissionDenied));
        assert_eq!(ipc.pending(2), Ok(0), "destino nao autorizado nao recebe mensagem");
        assert_eq!(ipc.send_authorized(msg, send_bit(2)), Ok(()));
        assert_eq!(ipc.pending(2), Ok(1));
    }

    #[test]
    fn sends_and_receives_between_tasks() {
        let ipc = Ipc::new();
        ipc.register(1).unwrap(); ipc.register(2).unwrap();
        let msg = Message::new(1, 2, 7, b"ping").unwrap();
        ipc.send(msg).unwrap();
        let received = ipc.receive(2).unwrap().unwrap();
        assert_eq!(received.from, 1);
        assert_eq!(received.to, 2);
        assert_eq!(received.kind, 7);
        assert_eq!(received.data(), b"ping");
        assert_eq!(ipc.receive(2).unwrap(), None);
    }

    #[test]
    fn detects_full_queue_and_preserves_fifo() {
        let ipc = Ipc::new(); ipc.register(1).unwrap(); ipc.register(2).unwrap();
        for n in 0..QUEUE_CAPACITY {
            ipc.send(Message::new(1, 2, n as u16, &[n as u8]).unwrap()).unwrap();
        }
        assert_eq!(ipc.send(Message::new(1, 2, 99, b"x").unwrap()), Err(IpcError::QueueFull));
        for n in 0..QUEUE_CAPACITY {
            let m = ipc.receive(2).unwrap().unwrap();
            assert_eq!(m.kind, n as u16);
            assert_eq!(m.data(), &[n as u8]);
        }
    }

    #[test]
    fn rejects_unknown_sender_and_oversized_payload() {
        let ipc = Ipc::new(); ipc.register(2).unwrap();
        assert_eq!(ipc.send(Message::new(1, 2, 1, b"x").unwrap()), Err(IpcError::EndpointNotFound));
        assert_eq!(Message::new(1, 2, 1, &[0; MAX_PAYLOAD + 1]), Err(IpcError::PayloadTooLarge));
    }

    #[test]
    fn wire_layout_is_the_documented_abi() {
        let m = Message::new(7, 9, 0x0102, b"abc").unwrap();
        let w = m.to_wire();
        assert_eq!(w.len(), 72);
        assert_eq!(&w[0..4], &[7, 0, 0, 0]);
        assert_eq!(&w[4..6], &[2, 1]);
        assert_eq!(w[6], 3);
        assert_eq!(w[7], 0);
        assert_eq!(&w[8..11], b"abc");
        assert!(w[11..].iter().all(|&b| b == 0), "o resto do payload e zero (nao vaza bytes antigos)");
    }

    #[test]
    fn to_wire_never_emits_bytes_beyond_len_even_for_a_dirty_message() {
        let mut m = Message::new(1, 2, 3, b"ab").unwrap();
        m.payload[2..].fill(0xEE); // lixo alem de `len` (campos publicos permitem construir isso)
        let w = m.to_wire();
        assert_eq!(&w[8..10], b"ab");
        assert!(w[10..].iter().all(|&b| b == 0), "to_wire deve zerar tudo alem de len por conta propria");
    }

    #[test]
    fn send_mask_semantics() {
        let mask = send_bit(SVC_ROOT_MANAGER);
        assert!(may_send(mask, SVC_ROOT_MANAGER));
        assert!(!may_send(mask, SVC_SHELL));
        assert!(!may_send(mask, 3));
        assert!(!may_send(u32::MAX, 32), "ids >= 32 nunca sao enderecaveis");
        assert!(!may_send(u32::MAX, u32::MAX));
        assert!(!may_send(0, 1));
    }

    #[test]
    fn errno_mapping_is_stable() {
        assert_eq!(IpcError::QueueFull.to_ret(), -11);
        assert_eq!(IpcError::EndpointNotFound.to_ret(), -3);
        assert_eq!(IpcError::PayloadTooLarge.to_ret(), -90);
        assert_eq!(IpcError::PermissionDenied.to_ret(), -13);
    }

    #[test]
    fn root_manager_reference_policy() {
        use proto::rm_allows;
        assert!(rm_allows(b"/public/readme.txt"));
        assert!(rm_allows(b"/public/a/b/c.txt"));
        let denied: [&[u8]; 12] = [
            b"/public/", b"/public", b"/publicx/readme.txt", b"public/readme.txt",
            b"/PUBLIC/readme.txt", b"/system/shadow_passwords", b"/public/../system/shadow_passwords",
            b"/public/a/../../system/x", b"/public/x..y", b"", b"/", b"//public/x",
        ];
        for bad in denied {
            assert!(!rm_allows(bad), "deveria negar {:?}", core::str::from_utf8(bad));
        }
        assert!(!rm_allows(b"/public/a\x00b"), "NUL embutido deve ser negado");
        assert!(!rm_allows(&[b'/', b'p', b'u', b'b', b'l', b'i', b'c', b'/', b'a', 0, b'b']));
    }

    /// Le `.equ NOME, valor` de user.S.
    fn equ(src: &str, name: &str) -> u64 {
        for l in src.lines() {
            if let Some(rest) = l.trim().strip_prefix(".equ ") {
                let (n, v) = rest.split_once(',').expect("equ");
                if n.trim() == name { return v.split_whitespace().next().unwrap().trim().parse().expect("valor"); }
            }
        }
        panic!(".equ {name} ausente em user.S");
    }

    #[test]
    fn user_s_constants_match_the_kernel_abi() {
        use crate::syscall::*;
        let src = include_str!("../syscall/user.S");
        for (n, v) in [("SYS_EXIT", SYS_EXIT), ("SYS_WRITE", SYS_WRITE), ("SYS_READ", SYS_READ), ("SYS_OPEN", SYS_OPEN),
            ("SYS_CLOSE", SYS_CLOSE), ("SYS_LSEEK", SYS_LSEEK), ("SYS_STAT", SYS_STAT), ("SYS_FSTAT", SYS_FSTAT),
            ("SYS_READDIR", SYS_READDIR), ("SYS_MKDIR", SYS_MKDIR), ("SYS_UNLINK", SYS_UNLINK), ("SYS_RMDIR", SYS_RMDIR),
            ("SYS_GETPID", SYS_GETPID), ("SYS_SEND", SYS_SEND), ("SYS_RECV", SYS_RECV), ("RECV_NOWAIT", RECV_NOWAIT),
            ("RM_ID", SVC_ROOT_MANAGER as u64), ("SH_ID", SVC_SHELL as u64),
            ("K_READ_REQ", proto::K_READ_REQ as u64), ("K_DATA", proto::K_DATA as u64), ("K_DENIED", proto::K_DENIED as u64),
            ("K_ERROR", proto::K_ERROR as u64), ("K_SHUTDOWN", proto::K_SHUTDOWN as u64),
            ("TREE_FLAT_CHILDREN", crate::sched::engine::MAX_PROCESSES as u64 - 1)] {
            assert_eq!(equ(src, n), v, "{n} em user.S diverge do kernel");
        }
    }

    #[test]
    fn shell_case_table_in_user_s_agrees_with_the_reference_policy() {
        let src = include_str!("../syscall/user.S");
        let (mut allowed, mut denied) = (0, 0);
        for line in src.lines() {
            let l = line.trim();
            let (kind, path) = if let Some(r) = l.strip_prefix("RMCASE ") {
                r.split_once(',').map(|(k, p)| (k.trim(), p.trim())).expect("RMCASE kind, path")
            } else if let Some(r) = l.strip_prefix("# RMCASE-RAW ") {
                let r = r.split("  (").next().unwrap().trim();
                r.split_once(' ').map(|(k, p)| (k.trim(), p.trim())).expect("RMCASE-RAW kind path")
            } else { continue };
            match kind {
                "K_DATA" | "K_ERROR" => { assert!(proto::rm_allows(path.as_bytes()), "politica deveria permitir {path:?}"); allowed += 1; }
                "K_DENIED" => { assert!(!proto::rm_allows(path.as_bytes()), "politica deveria negar {path:?}"); denied += 1; }
                other => panic!("tipo desconhecido {other}"),
            }
            assert!(path.len() <= MAX_PAYLOAD, "caminho maior que o payload: {path:?}");
        }
        assert!(allowed >= 4 && denied >= 9, "tabela encolheu? permitidos={allowed} negados={denied}");
        assert!(src.contains(".ascii \"//public/readme.txt\""), "caso //public ausente");
    }

    #[test]
    fn unregister_removes_endpoint() {
        let ipc = Ipc::new(); ipc.register(1).unwrap(); ipc.register(2).unwrap();
        ipc.unregister(2).unwrap();
        assert_eq!(ipc.send(Message::new(1, 2, 1, b"x").unwrap()), Err(IpcError::EndpointNotFound));
    }

    /// C3.193: quem recebe uma mensagem pode responder ao remetente, mesmo sem o bit na mascara; antes do contato nao, e
    /// o direito some quando o remetente sai (o proximo processo no mesmo numero nao herda).
    #[test]
    fn c3193_the_receiver_may_reply_to_whoever_started_the_conversation() {
        let ipc = Ipc::new();
        for id in [2, 4, 7] { ipc.register(id).unwrap(); }
        // 4 = net-svc (so alcanca a interface, 2); 7 = navegador (alcanca o net-svc)
        let net_mask = send_bit(2);
        let reply = Message::new(4, 7, 9, b"estado").unwrap();
        assert_eq!(ipc.send_authorized(reply, net_mask), Err(IpcError::PermissionDenied), "sem contato, nada");
        assert!(!ipc.may_reply(4, 7));
        ipc.send_authorized(Message::new(7, 4, 1, b"hello").unwrap(), send_bit(4)).unwrap();
        assert!(ipc.may_reply(4, 7));
        assert_eq!(ipc.send_authorized(reply, net_mask), Ok(()), "responde a quem perguntou");
        assert_eq!(ipc.receive(7).unwrap().unwrap().data(), b"estado");
        // o navegador nao ganhou nada novo: continua sem alcancar a interface
        assert_eq!(ipc.send_authorized(Message::new(7, 2, 1, b"x").unwrap(), send_bit(4)), Err(IpcError::PermissionDenied));
        // o navegador sai; outro processo pega o endereco 7: o net-svc nao pode mandar nada para ele
        ipc.unregister(7).unwrap();
        ipc.claim(7).unwrap();
        assert!(!ipc.may_reply(4, 7));
        assert_eq!(ipc.send_authorized(reply, net_mask), Err(IpcError::PermissionDenied));
    }

    fn ida(from: TaskId, to: TaskId, kind: u16) -> Message { Message::new(from, to, kind, &[kind as u8]).unwrap() }
    fn pedido(from: TaskId, to: TaskId, kind: u16) -> Message { ida(from, to, kind).on_lane(P_QUER_RESPOSTA as u8) }
    fn resposta(from: TaskId, to: TaskId, kind: u16) -> Message { ida(from, to, kind).on_lane((P_VOLTA | P_RESPOSTA) as u8) }
    fn evento(from: TaskId, to: TaskId, kind: u16) -> Message { ida(from, to, kind).on_lane(P_VOLTA as u8) }

    /// C27: o caso do engarrafamento. Antes, uma fila só: a rede enchia a fila da interface de eventos e a resposta do
    /// USB achava a fila cheia (o serviço tentava de novo a cada 1 ms, até 50 vezes, parado). Agora a interface (2) pede
    /// ao USB (5) e reserva o lugar; a rede (4) enche a volta de eventos; a resposta do USB entra mesmo assim, na hora.
    #[test]
    fn c27_evento_em_massa_nao_engarrafa_a_resposta() {
        let ipc = Ipc::new();
        for id in [2, 4, 5] { ipc.register(id).unwrap(); }
        ipc.send(pedido(2, 5, 1)).unwrap();
        assert_eq!(ipc.lanes(2), Ok((0, 0, 1)), "um lugar da volta da interface guardado para o USB");
        let mut aceitos = 0;
        while ipc.send(evento(4, 2, 9)).is_ok() { aceitos += 1; }
        assert_eq!(aceitos, VOLTA_CAPACITY - 1, "os eventos param antes do lugar reservado");
        assert_eq!(ipc.send(evento(4, 2, 9)), Err(IpcError::QueueFull), "evento a mais: recusado na hora, sem esperar");
        // o serviço lê o pedido pela ida e responde pela volta: entra
        let p = ipc.receive_lanes(5, R_IDA).unwrap().unwrap();
        assert_eq!((p.from, p.lane as u64), (2, P_QUER_RESPOSTA));
        assert_eq!(ipc.send_authorized(resposta(5, 2, 1), 0), Ok(()), "resposta devida: sem bit na máscara e com a volta 'cheia'");
        assert_eq!(ipc.lanes(2), Ok((0, VOLTA_CAPACITY, 0)));
        assert_eq!(ipc.stats().replies, 1);
        // a ida da interface continua livre: a volta cheia não trava quem manda comando para ela
        assert_eq!(ipc.send(ida(4, 2, 3)), Ok(()));
        // a volta sai primeiro (eventos e a resposta), depois a ida
        let mut n = 0;
        let mut achou_resposta = false;
        while let Some(m) = ipc.receive(2).unwrap() {
            n += 1;
            if m.lane as u64 == P_VOLTA | P_RESPOSTA { achou_resposta = true; assert_eq!(m.from, 5); }
            if n <= VOLTA_CAPACITY { assert!(m.is_volta(), "a volta primeiro"); } else { assert_eq!(m.kind, 3); }
        }
        assert!(achou_resposta);
        assert_eq!(n, VOLTA_CAPACITY + 1);
    }

    /// C27: a resposta não devida (ninguém pediu) é um evento: sem lugar livre, recusada; e não consome reserva alheia.
    #[test]
    fn c27_resposta_sem_pedido_vale_como_evento_e_nao_rouba_reserva() {
        let ipc = Ipc::new();
        for id in [2, 4, 5] { ipc.register(id).unwrap(); }
        ipc.send(pedido(2, 5, 1)).unwrap();
        // a rede "responde" sem ter recebido pedido: não pode usar a reserva do USB
        assert_eq!(ipc.send_authorized(resposta(4, 2, 1), 0), Err(IpcError::PermissionDenied), "sem máscara nem contato");
        ipc.send(resposta(4, 2, 1)).unwrap();
        assert_eq!(ipc.lanes(2), Ok((0, 1, 1)), "entrou como evento; a reserva do USB continua");
        assert_eq!(ipc.stats().replies, 0);
    }

    /// C27: pedidos demais em andamento são recusados na hora (quem pede sabe que precisa esperar respostas), por
    /// destino e no total; os eventos têm sempre lugar.
    #[test]
    fn c27_reservas_tem_limite_por_destino_e_no_total() {
        let ipc = Ipc::new();
        for id in 1..=8 { ipc.register(id).unwrap(); }
        for _ in 0..MAX_PEDIDOS_POR_DESTINO { ipc.send(pedido(2, 5, 1)).unwrap(); }
        assert_eq!(ipc.send(pedido(2, 5, 1)), Err(IpcError::QueueFull), "um serviço travado não come a volta inteira");
        assert_eq!(ipc.send(ida(2, 5, 1)).is_ok(), true, "comando sem resposta ainda passa (cabe na ida)");
        for _ in 0..MAX_PEDIDOS_POR_DESTINO { ipc.send(pedido(2, 6, 1)).unwrap(); }
        let resto = MAX_RESERVAS - 2 * MAX_PEDIDOS_POR_DESTINO;
        for _ in 0..resto { ipc.send(pedido(2, 7, 1)).unwrap(); }
        assert_eq!(ipc.send(pedido(2, 8, 1)), Err(IpcError::QueueFull), "teto de reservas");
        assert_eq!(ipc.lanes(2).unwrap().2, MAX_RESERVAS);
        let livres = VOLTA_CAPACITY - MAX_RESERVAS as usize;
        for _ in 0..livres { ipc.send(evento(3, 2, 9)).unwrap(); }
        assert_eq!(ipc.send(evento(3, 2, 9)), Err(IpcError::QueueFull));
        assert!(ipc.stats().requests_refused >= 2 && ipc.stats().events_refused == 1);
    }

    /// C27: o serviço caiu devendo respostas: as reservas voltam a quem pediu (senão a volta ia encolhendo para sempre).
    #[test]
    fn c27_servico_que_cai_devolve_as_reservas() {
        let ipc = Ipc::new();
        for id in [2, 5] { ipc.register(id).unwrap(); }
        for _ in 0..3 { ipc.send(pedido(2, 5, 1)).unwrap(); }
        assert_eq!(ipc.lanes(2).unwrap().2, 3);
        ipc.unregister(5).unwrap();
        assert_eq!(ipc.lanes(2).unwrap().2, 0);
        assert_eq!(ipc.stats().reservations_freed, 3);
        // o substituto no mesmo número não herda dívida nenhuma
        ipc.claim(5).unwrap();
        ipc.send(resposta(5, 2, 1)).unwrap();
        assert_eq!(ipc.stats().replies, 0, "virou evento: não havia pedido para ele");
    }

    /// C27: a pista vai no byte 7 da mensagem recebida (antes sempre 0; o `SYS_SEND` de sempre continua 0).
    #[test]
    fn c27_a_pista_vai_no_byte_7() {
        assert_eq!(ida(1, 2, 3).to_wire()[7], 0);
        assert_eq!(resposta(1, 2, 3).to_wire()[7], (P_VOLTA | P_RESPOSTA) as u8);
        assert_eq!(pedido(1, 2, 3).to_wire()[7], P_QUER_RESPOSTA as u8);
    }

    /// C27: propriedade. Muitas operações misturadas ao acaso (pedidos, respostas, eventos, leituras, quedas de
    /// serviço): a resposta devida NUNCA é recusada, a volta nunca passa da capacidade e as reservas batem com as
    /// dívidas.
    #[test]
    fn c27_invariantes_das_pistas_sob_carga_aleatoria() {
        let ipc = Ipc::new();
        for id in 1..=6 { ipc.register(id).unwrap(); }
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = |n: u64| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed % n };
        let mut devidas_recusadas = 0;
        for _ in 0..200_000 {
            let a = 1 + rnd(6) as u32;
            let b = 1 + rnd(6) as u32;
            if a == b { continue; }
            match rnd(6) {
                0 => { let _ = ipc.send(pedido(a, b, 1)); }
                1 => {
                    let devia = ipc.owes_reply(a, b);
                    let r = ipc.send(resposta(a, b, 2));
                    if devia && r.is_err() { devidas_recusadas += 1; }
                }
                2 => { let _ = ipc.send(evento(a, b, 3)); }
                3 => { let _ = ipc.receive_lanes(a, if rnd(2) == 0 { R_IDA } else { R_VOLTA }); }
                4 => { let _ = ipc.receive(a); }
                _ => if rnd(500) == 0 { ipc.unregister(a).unwrap(); ipc.claim(a).unwrap(); },
            }
            if rnd(1000) == 0 {
                ipc.with_state(|s| for e in s.endpoints.iter().filter(|e| e.active) {
                    assert!(e.volta.count + e.reserved as usize <= VOLTA_CAPACITY);
                    assert_eq!(e.reserved as u32, e.owed.iter().map(|&o| o as u32).sum::<u32>());
                    assert!(e.ida.count <= IDA_CAPACITY && e.reserved <= MAX_RESERVAS);
                });
            }
        }
        assert_eq!(devidas_recusadas, 0, "resposta devida sempre entra");
        assert!(ipc.stats().replies > 1000, "o teste exercitou respostas: {:?}", ipc.stats());
    }
}
