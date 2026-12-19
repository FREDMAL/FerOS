//! C27: **duas rodovias** do IPC.
//!
//! Cada endereço tem duas filas independentes no kernel:
//! - **ida** (`IDA_CAP` lugares): comandos e pedidos que chegam para quem atende;
//! - **volta** (`VOLTA_CAP` lugares): respostas aos pedidos que ele fez e eventos que os outros mandam.
//!
//! Um engarrafamento numa pista não para a outra. E a resposta nunca acha a volta cheia: quem PEDE com `P_QUER_RESPOSTA`
//! reserva na hora um lugar na própria volta (`-EAGAIN` se já tem pedidos demais em andamento), e a resposta
//! (`P_VOLTA | P_RESPOSTA`) usa essa reserva. Assim o serviço responde e segue, sem esperar ninguém esvaziar fila.
//!
//! O número do pedido (o "id de correlação") vai nos dados da mensagem, como o `seq` do `svc_protocol`; o kernel só
//! conta as reservas. O kernel carimba o remetente (ninguém se passa por outro) e o byte 7 da mensagem recebida traz a
//! pista em que ela veio.

/// Pista de ida, sem resposta esperada (o padrão de `SYS_SEND`).
pub const P_IDA: u64 = 0;
/// Pista de volta: evento (sem pedido antes). Usa só os lugares não reservados da volta do destino.
pub const P_VOLTA: u64 = 1;
/// Resposta a um pedido (sempre na volta). Se o destino reservou lugar para nós, entra sempre; se não, vale como evento.
pub const P_RESPOSTA: u64 = 2;
/// Pedido na ida que espera resposta: reserva um lugar na volta de quem pede.
pub const P_QUER_RESPOSTA: u64 = 4;
/// Bandeiras válidas no envio.
pub const P_VALID: u64 = P_VOLTA | P_RESPOSTA | P_QUER_RESPOSTA;

/// Normaliza as bandeiras do envio (`P_RESPOSTA` implica volta). `None` = combinação inválida.
pub const fn normaliza(p: u64) -> Option<u8> {
    if p & !P_VALID != 0 { return None; }
    let p = if p & P_RESPOSTA != 0 { p | P_VOLTA } else { p };
    if p & P_VOLTA != 0 && p & P_QUER_RESPOSTA != 0 { return None; } // pedido só vai pela ida
    Some(p as u8)
}
/// A mensagem (byte 7) veio pela volta.
pub const fn e_volta(b7: u8) -> bool { b7 as u64 & P_VOLTA != 0 }
/// A mensagem (byte 7) é resposta a um pedido nosso.
pub const fn e_resposta(b7: u8) -> bool { b7 as u64 & P_RESPOSTA != 0 }
/// A mensagem (byte 7) é um pedido que espera resposta.
pub const fn quer_resposta(b7: u8) -> bool { b7 as u64 & P_QUER_RESPOSTA != 0 }

/// `SYS_RODOVIA_RECEBER`: não espera (fila vazia = `-EAGAIN`).
pub const R_NOWAIT: u64 = 1;
/// Só a pista de ida.
pub const R_IDA: u64 = 2;
/// Só a pista de volta.
pub const R_VOLTA: u64 = 4;
pub const R_VALID: u64 = R_NOWAIT | R_IDA | R_VOLTA;

/// Lugares da ida e da volta de cada endereço.
pub const IDA_CAP: usize = 32;
pub const VOLTA_CAP: usize = 64;
/// Pedidos em andamento de um endereço para um mesmo destino (um serviço travado não come a volta inteira).
pub const MAX_PEDIDOS_POR_DESTINO: u8 = 16;
/// Reservas somadas de um endereço: sobram sempre `VOLTA_CAP - MAX_RESERVAS` lugares para eventos.
pub const MAX_RESERVAS: u8 = 40;
/// `-ETIMEDOUT`: o prazo da espera venceu sem mensagem.
pub const ETIMEDOUT: i64 = -110;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c27_bandeiras_das_pistas() {
        assert_eq!(normaliza(P_IDA), Some(0));
        assert_eq!(normaliza(P_QUER_RESPOSTA), Some(4));
        assert_eq!(normaliza(P_VOLTA), Some(1));
        assert_eq!(normaliza(P_RESPOSTA), Some(3), "resposta vai sempre pela volta");
        assert_eq!(normaliza(P_VOLTA | P_QUER_RESPOSTA), None, "pedido nunca vai pela volta");
        assert_eq!(normaliza(8), None);
        assert!(e_volta(3) && e_resposta(3) && !e_volta(4) && quer_resposta(4));
        assert!(MAX_RESERVAS as usize + 16 <= VOLTA_CAP, "sobram lugares para eventos");
    }
}
