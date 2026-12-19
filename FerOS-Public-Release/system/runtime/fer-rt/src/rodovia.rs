//! C27: **camada 2 — o roteador das duas rodovias** (veja `fer_abi::rodovia` e `docs/STATUS-C27.md`).
//!
//! ```text
//!  app / interface ── mandar(), pedir() ──────────► [ IDA ]   ──► serviço: receber(R_IDA) → atende
//!                  ◄─ esperar() / receber(R_VOLTA) ◄ [ VOLTA ] ◄── responder() (lugar garantido), avisar() (evento)
//! ```
//!
//! - `mandar`: comando na ida, sem resposta. `pedir`: pedido na ida que reserva um lugar na nossa volta para a resposta.
//!   Os dois NUNCA esperam: sem lugar, `-EAGAIN` na hora (quem manda decide: tentar na próxima volta, avisar a pessoa).
//! - `responder`: a resposta vai pela volta de quem pediu e sempre cabe (usa a reserva). `avisar`: evento pela volta;
//!   sem lugar, recusado na hora (o serviço nunca para esperando a interface esvaziar a fila).
//! - `esperar`: dorme até chegar mensagem em QUALQUER pista ou vencer o prazo (como um epoll). Um serviço parado não
//!   acorda à toa para olhar uma fila vazia: o comando o acorda na hora.
//! - O número do pedido (o id de correlação) vai nos dados (o `seq` do `svc_protocol`); `Pendentes` casa a resposta.
pub use fer_abi::rodovia::*;

/// Uma mensagem recebida (os 72 bytes do kernel), já separada.
#[derive(Clone, Copy)]
pub struct Carta { pub raw: [u8; 72] }

impl Carta {
    pub const fn new(raw: [u8; 72]) -> Carta { Carta { raw } }
    /// Remetente (carimbado pelo kernel).
    pub fn from(&self) -> u32 { u32::from_le_bytes([self.raw[0], self.raw[1], self.raw[2], self.raw[3]]) }
    pub fn kind(&self) -> u16 { u16::from_le_bytes([self.raw[4], self.raw[5]]) }
    pub fn payload(&self) -> &[u8] { &self.raw[8..8 + (self.raw[6] as usize).min(64)] }
    /// Pista e papel (`P_*`): o byte 7.
    pub fn pista(&self) -> u8 { self.raw[7] }
    pub fn volta(&self) -> bool { e_volta(self.raw[7]) }
    pub fn resposta(&self) -> bool { e_resposta(self.raw[7]) }
    pub fn quer_resposta(&self) -> bool { quer_resposta(self.raw[7]) }
}

/// Quantos pedidos esperando resposta cabem em `Pendentes`.
pub const MAX_PENDENTES: usize = 16;

/// Distribuidor da volta: os pedidos em andamento (número → prazo). A resposta que chega casa pelo número; a que chega
/// depois do prazo (o pedido já foi dado como perdido) é descartada, e nunca é confundida com a de um pedido novo.
#[derive(Clone, Copy, Debug)]
pub struct Pendentes { seq: [u32; MAX_PENDENTES], prazo: [u64; MAX_PENDENTES], usados: u16, pub atrasadas: u32, pub vencidos: u32 }

impl Default for Pendentes { fn default() -> Self { Self::new() } }

impl Pendentes {
    pub const fn new() -> Pendentes { Pendentes { seq: [0; MAX_PENDENTES], prazo: [0; MAX_PENDENTES], usados: 0, atrasadas: 0, vencidos: 0 } }
    /// Guarda o pedido `seq` até `prazo` (ms). `false` = cheio (pedidos demais em andamento).
    pub fn guarda(&mut self, seq: u32, prazo: u64) -> bool {
        match (0..MAX_PENDENTES).find(|&i| self.usados & (1 << i) == 0) {
            Some(i) => { self.seq[i] = seq; self.prazo[i] = prazo; self.usados |= 1 << i; true }
            None => false,
        }
    }
    /// Chegou a resposta `seq`: era de um pedido em andamento? (Tira da lista.)
    pub fn chegou(&mut self, seq: u32) -> bool {
        match (0..MAX_PENDENTES).find(|&i| self.usados & (1 << i) != 0 && self.seq[i] == seq) {
            Some(i) => { self.usados &= !(1 << i); true }
            None => { self.atrasadas += 1; false }
        }
    }
    /// Pedidos cujo prazo venceu em `agora` (tirados da lista); `f` recebe cada número.
    pub fn vencidos(&mut self, agora: u64, mut f: impl FnMut(u32)) {
        for i in 0..MAX_PENDENTES {
            if self.usados & (1 << i) != 0 && agora >= self.prazo[i] {
                self.usados &= !(1 << i);
                self.vencidos += 1;
                f(self.seq[i]);
            }
        }
    }
    pub fn esperando(&self, seq: u32) -> bool { (0..MAX_PENDENTES).any(|i| self.usados & (1 << i) != 0 && self.seq[i] == seq) }
    pub fn quantos(&self) -> u32 { self.usados.count_ones() }
}

// ───── as syscalls (só no runtime do aparelho) ─────

#[cfg(all(feature = "rt", not(test)))]
mod chamadas {
    use super::*;
    use crate::abi::{SYS_RODOVIA_ENVIAR, SYS_RODOVIA_RECEBER};
    use crate::sys::syscall6;

    fn enviar(dest: u32, kind: u16, payload: &[u8], pista: u64) -> i64 {
        unsafe { syscall6(SYS_RODOVIA_ENVIAR, [dest as u64, kind as u64, payload.as_ptr() as u64, payload.len() as u64, pista, 0]) }
    }
    /// Comando pela ida, sem resposta. Nunca espera (`-11` = ida do destino cheia).
    pub fn mandar(dest: u32, kind: u16, payload: &[u8]) -> i64 { enviar(dest, kind, payload, P_IDA) }
    /// Pedido pela ida reservando o lugar da resposta na nossa volta. Nunca espera (`-11` = ida cheia ou pedidos demais
    /// em andamento).
    pub fn pedir(dest: u32, kind: u16, payload: &[u8]) -> i64 { enviar(dest, kind, payload, P_QUER_RESPOSTA) }
    /// Resposta pela volta de quem pediu: com a reserva, sempre cabe.
    pub fn responder(dest: u32, kind: u16, payload: &[u8]) -> i64 { enviar(dest, kind, payload, P_RESPOSTA) }
    /// Evento pela volta. Nunca espera (`-11` = volta do destino cheia: o evento é recusado).
    pub fn avisar(dest: u32, kind: u16, payload: &[u8]) -> i64 { enviar(dest, kind, payload, P_VOLTA) }
    /// Responde se `c` pediu resposta; senão manda pela volta como evento (o serviço não precisa saber como o cliente
    /// mandou).
    pub fn devolver(c: &Carta, kind: u16, payload: &[u8]) -> i64 {
        if c.quer_resposta() { responder(c.from(), kind, payload) } else { avisar(c.from(), kind, payload) }
    }
    /// Próxima mensagem das `pistas` (`R_IDA`, `R_VOLTA`; 0 = as duas, a volta primeiro), sem esperar.
    pub fn receber(msg: &mut [u8; 72], pistas: u64) -> i64 {
        unsafe { syscall6(SYS_RODOVIA_RECEBER, [msg.as_mut_ptr() as u64, R_NOWAIT | pistas, 0, 0, 0, 0]) }
    }
    /// Dorme até chegar mensagem em qualquer pista (e a devolve em `msg`) ou até `prazo_us` (0 = sem prazo; vencido =
    /// `ETIMEDOUT`).
    pub fn esperar(msg: &mut [u8; 72], prazo_us: u64) -> i64 {
        unsafe { syscall6(SYS_RODOVIA_RECEBER, [msg.as_mut_ptr() as u64, 0, prazo_us, 0, 0, 0]) }
    }
    /// Como `esperar`, em ms.
    pub fn esperar_ms(msg: &mut [u8; 72], ms: u64) -> i64 { esperar(msg, ms.max(1).saturating_mul(1000)) }
}
#[cfg(all(feature = "rt", not(test)))]
pub use chamadas::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c27_carta_le_a_pista_do_byte_7() {
        let mut raw = [0u8; 72];
        raw[0] = 5; raw[4] = 0x02; raw[5] = 0xA2; raw[6] = 3; raw[7] = (P_VOLTA | P_RESPOSTA) as u8; raw[8..11].copy_from_slice(b"abc");
        let c = Carta::new(raw);
        assert_eq!((c.from(), c.kind(), c.payload()), (5, 0xA202, &b"abc"[..]));
        assert!(c.volta() && c.resposta() && !c.quer_resposta());
        raw[7] = P_QUER_RESPOSTA as u8;
        assert!(!Carta::new(raw).volta() && Carta::new(raw).quer_resposta());
        raw[6] = 200;
        assert_eq!(Carta::new(raw).payload().len(), 64, "tamanho falso não passa do fim");
    }

    #[test]
    fn c27_pendentes_casam_a_resposta_pelo_numero_e_descartam_a_atrasada() {
        let mut p = Pendentes::new();
        assert!(p.guarda(7, 1000) && p.guarda(8, 3000));
        assert!(p.esperando(7) && p.quantos() == 2);
        assert!(p.chegou(8), "a resposta do 8 chega antes da do 7: casa mesmo assim");
        let mut v = Vec::new();
        p.vencidos(1500, |s| v.push(s));
        assert_eq!(v, [7]);
        assert!(!p.chegou(7), "a resposta do 7 chegou depois do prazo: descartada");
        assert_eq!((p.atrasadas, p.vencidos, p.quantos()), (1, 1, 0));
        for i in 0..MAX_PENDENTES as u32 { assert!(p.guarda(100 + i, 9999)); }
        assert!(!p.guarda(999, 9999), "cheio");
    }
}
