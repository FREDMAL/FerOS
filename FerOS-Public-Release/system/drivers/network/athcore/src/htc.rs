//! HTC (Host-Target Communication): o envelope de 8 bytes que carrega WMI e HTT sobre os copy engines, com controle de fluxo por
//! creditos. Traducao de `ath10k/htc.h`/`htc.c` do Linux 6.12 (`ath10k_htc_wait_target`, `_connect_service`, `_start`,
//! `_prepare_tx_skb`, `_rx_completion_handler`, `_process_trailer`). Logica pura: quem move os bytes e o `driver`.
//!
//! Cabecalho (`struct ath10k_htc_hdr`): eid u8 · flags u8 · len u16 (carga, sem o cabecalho) · trailer_len u8 (rx) ·
//! seq_no u8 (tx) · 2 bytes de preenchimento.
use alloc::vec::Vec;

pub const HDR: usize = 8;
pub const EP_COUNT: usize = 9;
pub const FLAG_NEED_CREDIT_UPDATE: u8 = 0x01;
pub const FLAG_TRAILER_PRESENT: u8 = 0x02;
pub const MSG_READY: u16 = 1;
pub const MSG_CONNECT_SERVICE: u16 = 2;
pub const MSG_CONNECT_SERVICE_RESP: u16 = 3;
pub const MSG_SETUP_COMPLETE_EX: u16 = 5;
pub const CONN_FLAGS_DISABLE_CREDIT_FLOW_CTRL: u16 = 1 << 3;
pub const CONN_FLAGS_RECV_ALLOC_LSB: u16 = 8;
pub const RECORD_CREDITS: u8 = 1;
/// `ATH10K_HTC_MAX_CTRL_MSG_LEN`.
pub const MAX_CTRL_MSG_LEN: u16 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HtcError {
    /// Faltam creditos no endpoint (o alvo ainda nao devolveu).
    NoCredits,
    /// Endpoint nao conectado.
    NoEndpoint,
    /// Mensagem maior que o alvo aceita neste endpoint.
    TooBig,
    /// Resposta fora do formato.
    Protocol,
    /// O alvo recusou o servico (codigo `ath10k_htc_conn_svc_status`).
    Refused(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ep {
    pub service: u16,
    pub credits: u32,
    /// So o WMI de controle usa creditos ("Only enable credit flow control for WMI ctrl service").
    pub flow: bool,
    pub seq: u8,
    pub max_msg: u16,
}

#[derive(Clone, Debug, Default)]
pub struct Htc {
    pub eps: [Option<Ep>; EP_COUNT],
    pub total_credits: u16,
    pub credit_size: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ready { pub credit_count: u16, pub credit_size: u16, pub max_endpoints: u8 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnResp { pub service: u16, pub status: u8, pub eid: u8, pub max_msg: u16 }

fn u16_at(b: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?)) }

impl Htc {
    /// Estado inicial: so o endpoint 0 (pseudo-servico de controle, sem creditos).
    pub fn new() -> Htc {
        let mut h = Htc::default();
        h.eps[0] = Some(Ep { service: crate::hw::SVC_RSVD_CTRL, credits: 0, flow: false, seq: 0, max_msg: MAX_CTRL_MSG_LEN });
        h
    }

    /// `ATH10K_HTC_MSG_READY_ID`: guarda os creditos totais e o tamanho de um credito.
    pub fn on_ready(&mut self, payload: &[u8]) -> Result<Ready, HtcError> {
        if u16_at(payload, 0) != Some(MSG_READY) || payload.len() < 8 { return Err(HtcError::Protocol); }
        let r = Ready { credit_count: u16_at(payload, 2).unwrap(), credit_size: u16_at(payload, 4).unwrap(), max_endpoints: payload[6] };
        if r.credit_count == 0 || r.credit_size == 0 { return Err(HtcError::Protocol); }
        self.total_credits = r.credit_count;
        self.credit_size = r.credit_size;
        Ok(r)
    }

    /// Mensagem `CONNECT_SERVICE` para `service` (carga HTC do endpoint 0). O WMI de controle leva todos os creditos.
    pub fn connect_request(&self, service: u16) -> Vec<u8> {
        let wmi = service == crate::hw::SVC_WMI_CONTROL;
        let alloc = if wmi { self.total_credits.min(255) } else { 0 };
        let mut flags = alloc << CONN_FLAGS_RECV_ALLOC_LSB;
        if !wmi { flags |= CONN_FLAGS_DISABLE_CREDIT_FLOW_CTRL; }
        let mut v = Vec::with_capacity(8);
        v.extend_from_slice(&MSG_CONNECT_SERVICE.to_le_bytes());
        v.extend_from_slice(&service.to_le_bytes());
        v.extend_from_slice(&flags.to_le_bytes());
        v.extend_from_slice(&[0, 0]);
        v
    }

    /// `CONNECT_SERVICE_RESP`: registra o endpoint que o alvo atribuiu.
    pub fn on_connect_response(&mut self, payload: &[u8]) -> Result<ConnResp, HtcError> {
        if u16_at(payload, 0) != Some(MSG_CONNECT_SERVICE_RESP) || payload.len() < 8 { return Err(HtcError::Protocol); }
        let r = ConnResp { service: u16_at(payload, 2).unwrap(), status: payload[4], eid: payload[5], max_msg: u16_at(payload, 6).unwrap() };
        if r.status != 0 { return Err(HtcError::Refused(r.status)); }
        if r.eid as usize >= EP_COUNT || r.max_msg == 0 || self.eps[r.eid as usize].is_some() { return Err(HtcError::Protocol); }
        let wmi = r.service == crate::hw::SVC_WMI_CONTROL;
        self.eps[r.eid as usize] = Some(Ep { service: r.service, credits: if wmi { self.total_credits.min(255) as u32 } else { 0 }, flow: wmi, seq: 0, max_msg: r.max_msg });
        Ok(r)
    }

    /// `SETUP_COMPLETE_EX` (sem agrupamento de recepcao: isso e so do SDIO).
    pub fn setup_complete() -> Vec<u8> {
        let mut v = alloc::vec![0u8; 12];
        v[..2].copy_from_slice(&MSG_SETUP_COMPLETE_EX.to_le_bytes());
        v
    }

    pub fn eid_of(&self, service: u16) -> Option<u8> { self.eps.iter().position(|e| e.is_some_and(|e| e.service == service)).map(|i| i as u8) }

    /// Creditos que uma mensagem de `len` bytes (com o cabecalho HTC) consome.
    pub fn credits_for(&self, len: usize) -> u32 { if self.credit_size == 0 { 1 } else { len.div_ceil(self.credit_size as usize) as u32 } }

    /// Ha creditos para mandar `payload_len` bytes de carga por `eid`?
    pub fn can_send(&self, eid: u8, payload_len: usize) -> bool {
        match self.eps.get(eid as usize).copied().flatten() { Some(e) => !e.flow || e.credits >= self.credits_for(HDR + payload_len), None => false }
    }

    /// Monta cabecalho + carga e debita os creditos (`ath10k_htc_send` + `_prepare_tx_skb`).
    pub fn frame(&mut self, eid: u8, payload: &[u8]) -> Result<Vec<u8>, HtcError> {
        let need = self.credits_for(HDR + payload.len());
        let ep = self.eps.get_mut(eid as usize).and_then(|e| e.as_mut()).ok_or(HtcError::NoEndpoint)?;
        if payload.len() > 0xFFFF { return Err(HtcError::TooBig); }
        if ep.flow {
            if ep.credits < need { return Err(HtcError::NoCredits); }
            ep.credits -= need;
        }
        let mut v = Vec::with_capacity(HDR + payload.len());
        v.push(eid);
        v.push(if ep.flow { FLAG_NEED_CREDIT_UPDATE } else { 0 });
        v.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        v.push(0);
        v.push(ep.seq);
        v.extend_from_slice(&[0, 0]);
        ep.seq = ep.seq.wrapping_add(1);
        v.extend_from_slice(payload);
        Ok(v)
    }

    /// Uma mensagem recebida do alvo: confere o cabecalho, aplica os creditos do trailer e devolve `(endpoint, carga)`.
    /// `None` = descartar (endpoint desconhecido, tamanho incoerente ou so trailer).
    pub fn on_rx<'a>(&mut self, buf: &'a [u8]) -> Option<(u8, &'a [u8])> {
        if buf.len() < HDR { return None; }
        let (eid, flags, len, trailer_len) = (buf[0], buf[1], u16_at(buf, 2)? as usize, buf[4] as usize);
        if eid as usize >= EP_COUNT || self.eps[eid as usize].is_none() { return None; }
        let payload = buf.get(HDR..HDR + len)?;
        let mut body = payload;
        if flags & FLAG_TRAILER_PRESENT != 0 {
            if trailer_len < 4 || trailer_len > len { return None; }
            let (b, trailer) = payload.split_at(len - trailer_len);
            self.process_trailer(trailer);
            body = b;
        }
        if body.is_empty() { None } else { Some((eid, body)) }
    }

    /// `ath10k_htc_process_trailer`: registros `(id u8, len u8, 2 de preenchimento, dados)`; so os de credito interessam aqui.
    fn process_trailer(&mut self, mut t: &[u8]) {
        while t.len() >= 4 {
            let (id, len) = (t[0], t[1] as usize);
            if 4 + len > t.len() { break; }
            if id == RECORD_CREDITS {
                for r in t[4..4 + len].chunks_exact(4) {
                    if let Some(Some(ep)) = self.eps.get_mut(r[0] as usize) { ep.credits += r[1] as u32; }
                }
            }
            t = &t[4 + len..];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::{SVC_HTT_DATA_MSG, SVC_WMI_CONTROL};

    fn ready(credits: u16, size: u16) -> Vec<u8> {
        let mut v = alloc::vec![1, 0];
        v.extend_from_slice(&credits.to_le_bytes());
        v.extend_from_slice(&size.to_le_bytes());
        v.extend_from_slice(&[3, 0]);
        v
    }

    #[test]
    fn ready_then_connect_gives_all_credits_to_wmi_and_none_to_htt() {
        let mut h = Htc::new();
        assert_eq!(h.on_ready(&ready(40, 1792)).unwrap(), Ready { credit_count: 40, credit_size: 1792, max_endpoints: 3 });
        assert_eq!(h.on_ready(&ready(0, 1792)), Err(HtcError::Protocol));
        // pedido do HTT: sem alocacao e com o controle de fluxo desligado
        assert_eq!(h.connect_request(SVC_HTT_DATA_MSG), [2, 0, 0x00, 0x03, 0x08, 0x00, 0, 0]);
        // pedido do WMI: 40 creditos no byte alto dos flags
        assert_eq!(h.connect_request(SVC_WMI_CONTROL), [2, 0, 0x00, 0x01, 0x00, 40, 0, 0]);
        let r = h.on_connect_response(&[3, 0, 0x00, 0x03, 0, 1, 0x00, 0x06]).unwrap();
        assert_eq!((r.eid, r.max_msg), (1, 1536));
        h.on_connect_response(&[3, 0, 0x00, 0x01, 0, 2, 0x00, 0x08]).unwrap();
        assert_eq!(h.eid_of(SVC_WMI_CONTROL), Some(2));
        assert_eq!(h.eid_of(SVC_HTT_DATA_MSG), Some(1));
        assert_eq!(h.on_connect_response(&[3, 0, 0x00, 0x01, 2, 3, 0, 8]), Err(HtcError::Refused(2)));
        assert_eq!(h.on_connect_response(&[3, 0, 0x00, 0x01, 0, 2, 0, 8]), Err(HtcError::Protocol), "endpoint ja em uso");
    }

    #[test]
    fn frames_carry_sequence_numbers_and_consume_credits_only_on_wmi() {
        let mut h = Htc::new();
        h.on_ready(&ready(2, 100)).unwrap();
        h.on_connect_response(&[3, 0, 0x00, 0x01, 0, 2, 0x00, 0x08]).unwrap();
        let f = h.frame(2, &[0xAA; 92]).unwrap();
        assert_eq!(&f[..8], &[2, FLAG_NEED_CREDIT_UPDATE, 92, 0, 0, 0, 0, 0]);
        assert_eq!(h.eps[2].unwrap().credits, 1, "8 + 92 = 100 bytes = 1 credito");
        assert!(!h.can_send(2, 93), "101 bytes pedem 2 creditos, so ha 1");
        assert_eq!(h.frame(2, &[0; 93]), Err(HtcError::NoCredits));
        let f = h.frame(2, &[1]).unwrap();
        assert_eq!(f[5], 1, "sequencia");
        assert_eq!(h.frame(2, &[1]), Err(HtcError::NoCredits));
        // o endpoint 0 nao usa creditos
        assert_eq!(&h.frame(0, &Htc::setup_complete()).unwrap()[..4], &[0, 0, 12, 0]);
        assert_eq!(h.frame(7, &[1]), Err(HtcError::NoEndpoint));
    }

    #[test]
    fn rx_strips_the_trailer_and_returns_credits() {
        let mut h = Htc::new();
        h.on_ready(&ready(1, 100)).unwrap();
        h.on_connect_response(&[3, 0, 0x00, 0x01, 0, 2, 0x00, 0x08]).unwrap();
        h.frame(2, &[0; 4]).unwrap();
        assert_eq!(h.eps[2].unwrap().credits, 0);
        // carga "abc" + trailer de 8 bytes: registro de creditos (id 1, len 4) -> endpoint 2 ganha 1
        let mut m = alloc::vec![2, FLAG_TRAILER_PRESENT, 11, 0, 8, 0, 0, 0];
        m.extend_from_slice(b"abc");
        m.extend_from_slice(&[RECORD_CREDITS, 4, 0, 0, 2, 1, 0, 0]);
        assert_eq!(h.on_rx(&m), Some((2, &b"abc"[..])));
        assert_eq!(h.eps[2].unwrap().credits, 1);
        // so trailer: nada a entregar, mas os creditos contam
        let t = [2, FLAG_TRAILER_PRESENT, 8, 0, 8, 0, 0, 0, RECORD_CREDITS, 4, 0, 0, 2, 3, 0, 0];
        assert_eq!(h.on_rx(&t), None);
        assert_eq!(h.eps[2].unwrap().credits, 4);
        // cortada, endpoint desconhecido, trailer maior que a carga
        assert_eq!(h.on_rx(&m[..9]), None);
        assert_eq!(h.on_rx(&[5, 0, 1, 0, 0, 0, 0, 0, 9]), None);
        assert_eq!(h.on_rx(&[2, FLAG_TRAILER_PRESENT, 2, 0, 8, 0, 0, 0, 1, 2]), None);
    }
}
