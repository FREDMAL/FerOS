//! IPC de mensagens com filas limitadas por endpoint.
//! Implementado apenas com `core`, para poder ser compartilhado por host e bare-metal.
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
pub const QUEUE_CAPACITY: usize = 32;
pub const MAX_PAYLOAD: usize = 64;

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
    pub payload: [u8; MAX_PAYLOAD],
}

impl Message {
    pub const fn empty() -> Self {
        Self { from: 0, to: 0, kind: 0, len: 0, payload: [0; MAX_PAYLOAD] }
    }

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

    /// Layout ABI (little-endian): `from:u32 @0`, `kind:u16 @4`, `len:u8 @6`, pad @7,
    /// `payload[64] @8` (completado com zeros; nada alem de `len` carrega dados).
    pub fn to_wire(&self) -> [u8; Self::WIRE_SIZE] {
        let mut w = [0u8; Self::WIRE_SIZE];
        w[0..4].copy_from_slice(&self.from.to_le_bytes());
        w[4..6].copy_from_slice(&self.kind.to_le_bytes());
        w[6] = self.len;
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

#[derive(Clone, Copy)]
struct Endpoint {
    active: bool,
    id: TaskId,
    /// C3.193: enderecos que ja mandaram mensagem para este (bit `n` = o endpoint `n`). O dono deste endpoint pode
    /// RESPONDER a eles mesmo sem o bit na mascara de destinos. Quem puxou a conversa ja tinha permissao para falar com
    /// ele. Sem isso o `net-svc` (que so alcanca a interface) nao respondia ao navegador em processo proprio, e a pagina
    /// ficava para sempre em "Conectando a rede".
    contacted_by: u32,
    head: usize,
    tail: usize,
    count: usize,
    queue: [Message; QUEUE_CAPACITY],
}

impl Endpoint {
    const fn empty() -> Self {
        Self { active: false, id: 0, contacted_by: 0, head: 0, tail: 0, count: 0,
            queue: [Message::empty(); QUEUE_CAPACITY] }
    }
}

struct State { endpoints: [Endpoint; MAX_ENDPOINTS] }
impl State { const fn new() -> Self { Self { endpoints: [Endpoint::empty(); MAX_ENDPOINTS] } } }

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
            *slot = Endpoint::empty(); slot.active = true; slot.id = id; Ok(())
        })
    }

    /// Como `register`, mas EXCLUSIVO: falha se o endpoint ja existe (usado para alocar enderecos
    /// de filhos sem jamais compartilhar uma fila entre dois processos).
    pub fn claim(&self, id: TaskId) -> Result<(), IpcError> {
        if id == 0 { return Err(IpcError::InvalidTaskId); }
        self.with_state(|s| {
            if s.endpoints.iter().any(|e| e.active && e.id == id) { return Err(IpcError::EndpointExists); }
            let slot = s.endpoints.iter_mut().find(|e| !e.active).ok_or(IpcError::EndpointTableFull)?;
            *slot = Endpoint::empty(); slot.active = true; slot.id = id; Ok(())
        })
    }

    pub fn unregister(&self, id: TaskId) -> Result<(), IpcError> {
        self.with_state(|s| {
            let e = s.endpoints.iter_mut().find(|e| e.active && e.id == id).ok_or(IpcError::EndpointNotFound)?;
            *e = Endpoint::empty();
            // C3.193: ninguem mais pode "responder" a um endereco que sumiu (um processo novo no mesmo numero nao herda)
            for o in s.endpoints.iter_mut() { o.contacted_by &= !send_bit(id); }
            Ok(())
        })
    }

    /// C3.193: `from` pode responder a `to` porque `to` ja mandou mensagem para ele.
    pub fn may_reply(&self, from: TaskId, to: TaskId) -> bool {
        self.with_state(|s| s.endpoints.iter().any(|e| e.active && e.id == from && e.contacted_by & send_bit(to) != 0))
    }

    /// Envia somente quando a politica do processo autoriza o endpoint de destino, ou quando e uma resposta a quem
    /// puxou a conversa (C3.193). A verificacao no broker e uma segunda barreira: nao depende apenas da syscall.
    pub fn send_authorized(&self, msg: Message, send_mask: u32) -> Result<(), IpcError> {
        if !may_send(send_mask, msg.to) && !self.may_reply(msg.from, msg.to) { return Err(IpcError::PermissionDenied); }
        self.send(msg)
    }

    pub(crate) fn send(&self, msg: Message) -> Result<(), IpcError> {
        if msg.from == 0 || msg.to == 0 { return Err(IpcError::InvalidTaskId); }
        if msg.from == msg.to { return Err(IpcError::SelfSend); }
        if msg.len as usize > MAX_PAYLOAD { return Err(IpcError::PayloadTooLarge); }
        self.with_state(|s| {
            if !s.endpoints.iter().any(|e| e.active && e.id == msg.from) { return Err(IpcError::EndpointNotFound); }
            let e = s.endpoints.iter_mut().find(|e| e.active && e.id == msg.to).ok_or(IpcError::EndpointNotFound)?;
            if e.count == QUEUE_CAPACITY { return Err(IpcError::QueueFull); }
            e.contacted_by |= send_bit(msg.from);
            e.queue[e.tail] = msg;
            e.tail = (e.tail + 1) % QUEUE_CAPACITY;
            e.count += 1;
            Ok(())
        })
    }

    pub fn receive(&self, id: TaskId) -> Result<Option<Message>, IpcError> {
        self.with_state(|s| {
            let e = s.endpoints.iter_mut().find(|e| e.active && e.id == id).ok_or(IpcError::EndpointNotFound)?;
            if e.count == 0 { return Ok(None); }
            let msg = e.queue[e.head];
            e.queue[e.head] = Message::empty();
            e.head = (e.head + 1) % QUEUE_CAPACITY;
            e.count -= 1;
            Ok(Some(msg))
        })
    }

    pub fn pending(&self, id: TaskId) -> Result<usize, IpcError> {
        self.with_state(|s| s.endpoints.iter().find(|e| e.active && e.id == id)
            .map(|e| e.count).ok_or(IpcError::EndpointNotFound))
    }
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
}
