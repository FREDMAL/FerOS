//! HTT (Host-Target Transport): o caminho de DADOS do QCA6174. Traducao de `ath10k/htt.h`, `htt_tx.c` (`ath10k_htt_tx_32`,
//! `ath10k_htt_send_rx_ring_cfg_32`, `ath10k_htt_h2t_ver_req_msg`) e `htt_rx.c` (`__ath10k_htt_rx_ring_fill_n`,
//! `ath10k_htt_rx_amsdu_pop`, `_pop_paddr32_list`, `_proc_rx_ind_ll`, `_tx_compl_ind`) do Linux 6.12, firmware HTT "TLV" (op 3).
//!
//! * Envio: o quadro fica num buffer da arena; o comando `TX_FRM` (pelo CE4) leva o endereco do descritor de fragmentos e os
//!   primeiros bytes ("prefetch"). O buffer so pode ser reutilizado depois do `TX_COMPL_IND` com o mesmo `msdu_id`.
//! * Recepcao: o host mantem um ANEL de enderecos fisicos de buffers vazios na RAM + um indice compartilhado (`alloc_idx`); o
//!   firmware enche os buffers (descritor de 300 bytes + quadro) e avisa por `RX_IND` (em ordem) ou `RX_IN_ORD_PADDR_IND`.
use alloc::vec::Vec;

// ───────────── constantes (htt.h, hw.h, rx_desc.h) ─────────────
pub const H2T_VERSION_REQ: u8 = 0;
pub const H2T_TX_FRM: u8 = 1;
pub const H2T_RX_RING_CFG: u8 = 2;
// enum htt_tlv_t2h_msg_type
pub const T2H_VERSION_CONF: u8 = 0x0;
pub const T2H_RX_IND: u8 = 0x1;
pub const T2H_RX_FLUSH: u8 = 0x2;
pub const T2H_PEER_MAP: u8 = 0x3;
pub const T2H_PEER_UNMAP: u8 = 0x4;
pub const T2H_TX_COMPL_IND: u8 = 0x7;
pub const T2H_MGMT_TX_COMPL_IND: u8 = 0xe;
pub const T2H_TX_CREDIT_UPDATE_IND: u8 = 0xf;
pub const T2H_RX_IN_ORD_PADDR_IND: u8 = 0x12;
// enum ath10k_hw_txrx_mode
pub const TXRX_RAW: u32 = 0;
pub const TXRX_NATIVE_WIFI: u32 = 1;
pub const TXRX_ETHERNET: u32 = 2;
pub const TXRX_MGMT: u32 = 3;
pub const TX_FLAGS0_MAC_HDR_PRESENT: u8 = 1 << 0;
pub const TX_FLAGS0_NO_ENCRYPT: u8 = 1 << 2;
pub const TX_FLAGS0_PKT_TYPE_LSB: u8 = 5;
pub const TX_FLAGS1_VDEV_ID_MASK: u16 = 0x003F;
pub const TX_FLAGS1_EXT_TID_LSB: u16 = 6;
pub const TX_FLAGS1_POSTPONED: u16 = 1 << 11;
pub const EXT_TID_NON_QOS_MCAST_BCAST: u16 = 16;
pub const EXT_TID_MGMT: u16 = 17;
pub const INVALID_PEERID: u16 = 0xFFFF;
pub const TX_STATUS_OK: u8 = 0;
pub const TX_STATUS_DISCARD: u8 = 1;
pub const TX_STATUS_NO_ACK: u8 = 2;
/// `htt->prefetch_len`: 802.11 + qos + ht (36) + 802.1q (4) + llc snap (8) + dscp (2).
pub const PREFETCH_LEN: usize = 36 + 4 + 8 + 2;
/// `HTT_RX_BUF_SIZE`.
pub const RX_BUF_SIZE: usize = 2048;
/// `sizeof(struct htt_rx_desc_v1)` (QCA6174 usa `qca988x_rx_desc_ops`), medido com o cabecalho real: o quadro comeca aqui.
pub const RX_DESC_SIZE: usize = 300;
// offsets (bytes) dentro do buffer de recepcao, medidos com `rx_desc.h`
pub const RXD_ATTENTION: usize = 4;
pub const RXD_FRAG_RING2_MORE: usize = 10;
pub const RXD_MSDU_START_INFO0: usize = 24;
pub const RXD_MSDU_END_INFO0: usize = 56;
pub const RX_ATTN_MSDU_LENGTH_ERR: u32 = 1 << 17;
pub const RX_ATTN_MPDU_LENGTH_ERR: u32 = 1 << 27;
pub const RX_ATTN_TKIP_MIC_ERR: u32 = 1 << 28;
pub const RX_ATTN_DECRYPT_ERR: u32 = 1 << 29;
pub const RX_ATTN_FCS_ERR: u32 = 1 << 30;
pub const RX_ATTN_MSDU_DONE: u32 = 1 << 31;
pub const RX_MSDU_END_LAST_MSDU: u32 = 1 << 15;
pub const RX_IN_ORD_OFFLOAD: u8 = 0x20;
/// Offset do `htt_rx_indication_prefix` numa mensagem `RX_IND` (1 + sizeof(hdr) 7 + sizeof(ppdu) 36), medido com o `htt.h`.
pub const RX_IND_PREFIX: usize = 44;
/// Bits do `RX_RING_CFG` que o ath10k liga (todos os 16).
pub const RX_RING_FLAGS_ALL: u16 = 0xFFFF;

/// `struct htt_rx_ring_rx_desc_offsets` (unidades de 4 bytes): hdr_status, payload, ppdu_start, ppdu_end, mpdu_start, mpdu_end,
/// msdu_start, msdu_end, attention, frag_info (offsets de `struct htt_rx_desc_v1`: 236, 300, 84, 124, 12, 80, 24, 40, 4, 8).
pub const RX_DESC_OFFSETS: [u16; 10] = [236 / 4, 300 / 4, 84 / 4, 124 / 4, 12 / 4, 80 / 4, 24 / 4, 40 / 4, 4 / 4, 8 / 4];

pub fn version_req() -> [u8; 4] { [H2T_VERSION_REQ, 0, 0, 0] }

/// `ath10k_htt_send_rx_ring_cfg_32`: 1 anel. `ring_len` em entradas (o comentario do kernel diz "in 4-byte words", mas o valor
/// enviado e `htt->rx_ring.size`, o numero de entradas).
pub fn rx_ring_cfg(idx_paddr: u32, ring_paddr: u32, ring_len: u16, fw_idx_init: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(40);
    v.push(H2T_RX_RING_CFG);
    v.push(1); // num_rings
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(&idx_paddr.to_le_bytes());
    v.extend_from_slice(&ring_paddr.to_le_bytes());
    v.extend_from_slice(&ring_len.to_le_bytes());
    v.extend_from_slice(&(RX_BUF_SIZE as u16).to_le_bytes());
    v.extend_from_slice(&RX_RING_FLAGS_ALL.to_le_bytes());
    v.extend_from_slice(&fw_idx_init.to_le_bytes());
    for o in RX_DESC_OFFSETS { v.extend_from_slice(&o.to_le_bytes()); }
    v
}

/// Comando `TX_FRM` completo como sai pelo CE4: cabecalho HTC (preenchido a mao, o endpoint HTT nao usa creditos) +
/// `htt_cmd_hdr` + `htt_data_tx_desc` (15 bytes empacotados) + prefetch (os primeiros bytes do quadro, arredondados a 4).
/// No Linux sao dois itens "gather" do CE (cabecalho e prefetch); aqui vao copiados num unico buffer, o que da os mesmos bytes ao alvo.
pub struct TxFrm<'a> { pub eid: u8, pub mode: u32, pub vdev: u8, pub tid: u16, pub msdu_id: u16, pub frags_paddr: u32, pub no_encrypt: bool, pub frame: &'a [u8] }
pub fn tx_frm(t: &TxFrm) -> Vec<u8> {
    let prefetch = (PREFETCH_LEN.min(t.frame.len()) + 3) & !3;
    let mut flags0 = (t.mode as u8) << TX_FLAGS0_PKT_TYPE_LSB;
    if t.mode != TXRX_ETHERNET { flags0 |= TX_FLAGS0_MAC_HDR_PRESENT; }
    if t.no_encrypt { flags0 |= TX_FLAGS0_NO_ENCRYPT; }
    let flags1 = (t.vdev as u16 & TX_FLAGS1_VDEV_ID_MASK) | (t.tid << TX_FLAGS1_EXT_TID_LSB) | TX_FLAGS1_POSTPONED;
    let mut v = Vec::with_capacity(8 + 16 + prefetch);
    v.push(t.eid);
    v.push(0);
    v.extend_from_slice(&((16 + prefetch) as u16).to_le_bytes());
    v.extend_from_slice(&[0, 0, 0, 0]);
    v.push(H2T_TX_FRM);
    v.push(flags0);
    v.extend_from_slice(&flags1.to_le_bytes());
    v.extend_from_slice(&(t.frame.len() as u16).to_le_bytes());
    v.extend_from_slice(&t.msdu_id.to_le_bytes());
    v.extend_from_slice(&t.frags_paddr.to_le_bytes());
    v.extend_from_slice(&(INVALID_PEERID as u32).to_le_bytes()); // peerid (ou offchan_tx {peerid, freq 0}: mesmos bytes)
    let n = prefetch.min(t.frame.len());
    v.extend_from_slice(&t.frame[..n]);
    v.resize(8 + 16 + prefetch, 0);
    v
}

/// Descritor de fragmentos (`struct htt_data_tx_desc_frag` x 2, `dword_addr`): {endereco, tamanho}, {0, 0}.
pub fn frag_desc(paddr: u32, len: u32) -> [u8; 16] {
    let mut d = [0u8; 16];
    d[0..4].copy_from_slice(&paddr.to_le_bytes());
    d[4..8].copy_from_slice(&len.to_le_bytes());
    d
}

/// Mensagem do alvo ja decodificada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum T2h {
    Version { major: u8, minor: u8 },
    /// `RX_IND`: quantas MPDUs tirar do anel, em ordem.
    RxInd { mpdus: u32 },
    /// `RX_IN_ORD_PADDR_IND`: lista `(endereco fisico, tamanho)` de MSDUs (offload = sem descritor, so cabecalho curto).
    RxInOrd { offload: bool, msdus: Vec<(u32, u16)> },
    TxCompl { status: u8, ids: Vec<u16> },
    MgmtTxCompl { id: u32, status: u32 },
    PeerMap { vdev: u8, peer_id: u16, mac: [u8; 6] },
    PeerUnmap { peer_id: u16 },
    Other(u8),
}

fn le16(b: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?)) }
fn le32(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }

/// Decodifica uma mensagem do endpoint HTT (`ath10k_htt_t2h_msg_handler`). `None` = curta/incoerente.
pub fn decode(m: &[u8]) -> Option<T2h> {
    let ty = *m.first()?;
    Some(match ty {
        T2H_VERSION_CONF => T2h::Version { minor: *m.get(1)?, major: *m.get(2)? },
        T2H_RX_IND => {
            // htt_resp_hdr(1) + hdr {info0 u8, peer_id u16, info1 u32}(7) + ppdu(36) + prefix {fw_rx_desc_bytes u16, 2}(4)
            // (tamanhos medidos compilando as structs do htt.h; a C3.97 usava 28 para o ppdu e descartava todo RX_IND)
            let info1 = le32(m, 4)?;
            let n_ranges = (info1 >> 24) as usize;
            let fw_bytes = le16(m, RX_IND_PREFIX)? as usize;
            let off = RX_IND_PREFIX + 4 + ((fw_bytes + 3) & !3);
            let mut mpdus = 0u32;
            for i in 0..n_ranges { mpdus += *m.get(off + i * 4)? as u32; }
            T2h::RxInd { mpdus }
        }
        T2H_RX_IN_ORD_PADDR_IND => {
            // hdr(1) + {info u8, peer_id u16, vdev u8, rsvd u8, msdu_count u16} + msdu_descs32 {paddr u32, len u16, fw_desc u8, rsvd}
            let info = *m.get(1)?;
            let count = le16(m, 6)? as usize;
            let mut msdus = Vec::with_capacity(count);
            for i in 0..count { let o = 8 + i * 8; msdus.push((le32(m, o)?, le16(m, o + 4)?)); }
            T2h::RxInOrd { offload: info & RX_IN_ORD_OFFLOAD != 0, msdus }
        }
        T2H_TX_COMPL_IND => {
            let (flags, n) = (*m.get(1)?, *m.get(2)? as usize);
            let mut ids = Vec::with_capacity(n);
            for i in 0..n { ids.push(le16(m, 4 + i * 2)?); }
            T2h::TxCompl { status: flags & 7, ids }
        }
        T2H_MGMT_TX_COMPL_IND => T2h::MgmtTxCompl { id: le32(m, 4)?, status: le32(m, 8)? },
        T2H_PEER_MAP => {
            // htt_rx_peer_map: vdev_id u8, peer_id le16, addr[6], rsvd[2]
            let mut mac = [0u8; 6];
            mac.copy_from_slice(m.get(4..10)?);
            T2h::PeerMap { vdev: *m.get(1)?, peer_id: le16(m, 2)?, mac }
        }
        T2H_PEER_UNMAP => T2h::PeerUnmap { peer_id: le16(m, 2)? },
        other => T2h::Other(other),
    })
}

// ───────────── anel de recepcao ─────────────

/// Estado do anel de recepcao do HTT. A memoria (anel de enderecos, `alloc_idx`, buffers) fica na arena; aqui so a contabilidade.
/// O Linux mantem o anel no maximo pela METADE (`HTT_RX_RING_FILL_LEVEL`); aqui tambem, com um buffer fixo por vaga ocupada.
#[derive(Clone, Debug)]
pub struct RxRing {
    pub size: u32,
    pub fill_level: u32,
    /// Offsets na arena: anel (u32 por entrada), indice compartilhado (u32), primeiro buffer.
    pub ring_off: usize,
    pub idx_off: usize,
    pub bufs_off: usize,
    pub nbufs: usize,
    /// Buffer em cada entrada do anel (`netbufs_ring`).
    pub slot_buf: Vec<Option<u16>>,
    pub free: Vec<u16>,
    pub sw_rd: u32,
    pub fill_cnt: u32,
}

impl RxRing {
    pub fn new(size: u32, ring_off: usize, idx_off: usize, bufs_off: usize) -> RxRing {
        assert!(size.is_power_of_two() && size >= 4);
        let fill_level = size / 2 - 1;
        let nbufs = fill_level as usize;
        RxRing { size, fill_level, ring_off, idx_off, bufs_off, nbufs, slot_buf: alloc::vec![None; size as usize], free: (0..nbufs as u16).rev().collect(), sw_rd: 0, fill_cnt: 0 }
    }
    pub fn bytes_needed(size: u32) -> usize { (size as usize * 4 + 64 + 63) & !63 }
    pub fn buf_off(&self, b: u16) -> usize { self.bufs_off + b as usize * RX_BUF_SIZE }
    /// Buffer cujo endereco fisico e `paddr` (`ath10k_htt_rx_pop_paddr`).
    pub fn buf_of_paddr(&self, base: u32, paddr: u32) -> Option<u16> {
        let o = paddr.checked_sub(base)? as usize;
        if o < self.bufs_off || (o - self.bufs_off) % RX_BUF_SIZE != 0 { return None; }
        let b = (o - self.bufs_off) / RX_BUF_SIZE;
        (b < self.nbufs).then_some(b as u16)
    }

    /// `__ath10k_htt_rx_ring_fill_n`: devolve as escritas `(offset na arena, bytes)` na ORDEM certa (attention zerado, entrada do anel,
    /// e por ultimo o novo `alloc_idx`, depois de uma barreira). `idx` = valor atual do `alloc_idx` lido da arena.
    pub fn refill(&mut self, base: u32, idx: u32) -> Vec<(usize, Vec<u8>)> {
        let mut w = Vec::new();
        let mut i = idx & (self.size - 1);
        while self.fill_cnt < self.fill_level {
            let Some(b) = self.free.pop() else { break };
            w.push((self.buf_off(b) + RXD_ATTENTION, alloc::vec![0u8; 4]));
            let paddr = base + self.buf_off(b) as u32;
            w.push((self.ring_off + i as usize * 4, paddr.to_le_bytes().to_vec()));
            self.slot_buf[i as usize] = Some(b);
            self.fill_cnt += 1;
            i = (i + 1) & (self.size - 1);
        }
        w.push((self.idx_off, i.to_le_bytes().to_vec()));
        w
    }

    /// `ath10k_htt_rx_netbuf_pop`: proximo buffer em ordem.
    pub fn pop(&mut self) -> Option<u16> {
        if self.fill_cnt == 0 { return None; }
        let b = self.slot_buf[self.sw_rd as usize].take()?;
        self.sw_rd = (self.sw_rd + 1) & (self.size - 1);
        self.fill_cnt -= 1;
        Some(b)
    }
    /// Tira um buffer pelo endereco (modo "in order"): a vaga do anel que o apontava fica livre.
    pub fn pop_paddr(&mut self, base: u32, paddr: u32) -> Option<u16> {
        let b = self.buf_of_paddr(base, paddr)?;
        let slot = self.slot_buf.iter().position(|s| *s == Some(b))?;
        self.slot_buf[slot] = None;
        self.fill_cnt -= 1;
        Some(b)
    }
    pub fn release(&mut self, b: u16) { if !self.free.contains(&b) { self.free.push(b); } }
}

/// O que interessa do descritor de um buffer de recepcao.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RxDesc { pub attention: u32, pub msdu_len: usize, pub last_msdu: bool, pub chained: u8 }
pub fn rx_desc(buf: &[u8]) -> RxDesc {
    let a = le32(buf, RXD_ATTENTION).unwrap_or(0);
    let len = (le32(buf, RXD_MSDU_START_INFO0).unwrap_or(0) & 0x3FFF) as usize;
    RxDesc {
        attention: a,
        msdu_len: if a & (RX_ATTN_MPDU_LENGTH_ERR | RX_ATTN_MSDU_LENGTH_ERR) != 0 { 0 } else { len },
        last_msdu: le32(buf, RXD_MSDU_END_INFO0).unwrap_or(0) & RX_MSDU_END_LAST_MSDU != 0,
        chained: buf.get(RXD_FRAG_RING2_MORE).copied().unwrap_or(0),
    }
}
/// Descartar? (`ath10k_htt_rx_h_mpdu`/`_h_filter`: FCS, decifragem, MIC, ainda nao pronto).
pub fn rx_bad(d: &RxDesc) -> bool { d.attention & RX_ATTN_MSDU_DONE == 0 || d.attention & (RX_ATTN_FCS_ERR | RX_ATTN_DECRYPT_ERR | RX_ATTN_TKIP_MIC_ERR) != 0 }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tx_frm_layout_matches_ath10k_htt_tx_32() {
        let frame: Vec<u8> = (0..60u8).collect();
        let m = tx_frm(&TxFrm { eid: 1, mode: TXRX_NATIVE_WIFI, vdev: 0, tid: EXT_TID_NON_QOS_MCAST_BCAST, msdu_id: 7, frags_paddr: 0x1000_0040, no_encrypt: true, frame: &frame });
        // HTC: eid 1, flags 0, len = 16 + 52 (50 arredondado a 4)
        assert_eq!(&m[..8], &[1, 0, 68, 0, 0, 0, 0, 0]);
        // msg_type, flags0 = tipo 1<<5 | MAC_HDR | NO_ENCRYPT, flags1 = tid 16 << 6 | POSTPONED
        assert_eq!(m[8], H2T_TX_FRM);
        assert_eq!(m[9], (1 << 5) | 1 | 4);
        assert_eq!(u16::from_le_bytes([m[10], m[11]]), (16 << 6) | (1 << 11));
        assert_eq!(u16::from_le_bytes([m[12], m[13]]), 60);
        assert_eq!(u16::from_le_bytes([m[14], m[15]]), 7);
        assert_eq!(u32::from_le_bytes([m[16], m[17], m[18], m[19]]), 0x1000_0040);
        assert_eq!(&m[20..24], &[0xFF, 0xFF, 0, 0]);
        assert_eq!(&m[24..], &frame[..52]);
        // quadro curto: prefetch = quadro inteiro arredondado, completado com zeros
        let m = tx_frm(&TxFrm { eid: 1, mode: TXRX_MGMT, vdev: 0, tid: EXT_TID_MGMT, msdu_id: 0, frags_paddr: 0, no_encrypt: false, frame: &[9; 30] });
        assert_eq!(m.len(), 24 + 32);
        assert_eq!(m[9], (3 << 5) | 1);
        assert_eq!(&m[54..], &[0, 0]);
    }
    #[test]
    fn rx_ring_cfg_is_40_bytes_with_the_v1_offsets() {
        let c = rx_ring_cfg(0x2000_0000, 0x2000_0040, 128, 0);
        assert_eq!(c.len(), 4 + 36);
        assert_eq!(&c[..4], &[2, 1, 0, 0]);
        assert_eq!(u16::from_le_bytes([c[12], c[13]]), 128);
        assert_eq!(u16::from_le_bytes([c[14], c[15]]), 2048);
        assert_eq!(u16::from_le_bytes([c[16], c[17]]), 0xFFFF);
        assert_eq!(u16::from_le_bytes([c[22], c[23]]), 75, "msdu_payload_offset = 300/4");
    }
    #[test]
    fn decodes_target_messages() {
        assert_eq!(decode(&[0, 4, 3, 0]), Some(T2h::Version { major: 3, minor: 4 }));
        // RX_IND com 2 faixas (3 + 1 MPDUs), fw_rx_desc_bytes = 1: prefixo em 44, fw_desc (1 -> 4), faixas em 52
        let mut m = alloc::vec![0u8; 48];
        m[0] = T2H_RX_IND;
        m[4..8].copy_from_slice(&(2u32 << 24).to_le_bytes());
        m[44..46].copy_from_slice(&1u16.to_le_bytes());
        m.extend_from_slice(&[0xEE, 0, 0, 0]); // fw_desc
        m.extend_from_slice(&[3, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(decode(&m), Some(T2h::RxInd { mpdus: 4 }));
        assert_eq!(decode(&m[..56]), None, "cortada");
        // um campo do ppdu com valor alto nao pode virar o fw_rx_desc_bytes (o erro da C3.97)
        let mut q = m.clone();
        q[36..40].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert_eq!(decode(&q), Some(T2h::RxInd { mpdus: 4 }));
        assert_eq!(decode(&[7, 0x02, 2, 0, 5, 0, 9, 0]), Some(T2h::TxCompl { status: TX_STATUS_NO_ACK, ids: alloc::vec![5, 9] }));
        let mut o = alloc::vec![0x12, 0, 1, 0, 0, 0, 1, 0];
        o.extend_from_slice(&0x3000_0800u32.to_le_bytes());
        o.extend_from_slice(&[100, 0, 0, 0]);
        assert_eq!(decode(&o), Some(T2h::RxInOrd { offload: false, msdus: alloc::vec![(0x3000_0800, 100)] }));
    }
    #[test]
    fn ring_refill_and_pop_keep_the_ring_half_empty() {
        let mut r = RxRing::new(16, 0, 64, 4096);
        assert_eq!(r.nbufs, 7);
        let w = r.refill(0x8000_0000, 0);
        assert_eq!(r.fill_cnt, 7);
        assert_eq!(w.last().unwrap(), &(64, 7u32.to_le_bytes().to_vec()), "alloc_idx por ultimo");
        assert_eq!(w[1], (0, (0x8000_0000u32 + 4096).to_le_bytes().to_vec()), "entrada 0 -> buffer 0");
        assert_eq!(r.refill(0x8000_0000, 7).len(), 1, "cheio: so reescreve o indice");
        assert_eq!(r.pop(), Some(0));
        assert_eq!(r.pop(), Some(1));
        r.release(0);
        r.release(1);
        let w = r.refill(0x8000_0000, 7);
        assert_eq!(w.last().unwrap().1, 9u32.to_le_bytes().to_vec());
        // modo in-order: tira pelo endereco
        let b3 = r.pop_paddr(0x8000_0000, 0x8000_0000 + 4096 + 3 * 2048).unwrap();
        assert_eq!(b3, 3);
        assert_eq!(r.pop_paddr(0x8000_0000, 0x8000_0000 + 4096 + 3 * 2048), None, "ja tirado");
        assert_eq!(r.buf_of_paddr(0x8000_0000, 0x8000_0001 + 4096), None, "desalinhado");
    }
    #[test]
    fn rx_descriptor_fields() {
        let mut b = alloc::vec![0u8; 400];
        b[4..8].copy_from_slice(&(RX_ATTN_MSDU_DONE).to_le_bytes());
        b[24..28].copy_from_slice(&1500u32.to_le_bytes());
        b[56..60].copy_from_slice(&RX_MSDU_END_LAST_MSDU.to_le_bytes());
        let d = rx_desc(&b);
        assert_eq!((d.msdu_len, d.last_msdu, d.chained), (1500, true, 0));
        assert!(!rx_bad(&d));
        b[4..8].copy_from_slice(&(RX_ATTN_MSDU_DONE | RX_ATTN_FCS_ERR).to_le_bytes());
        assert!(rx_bad(&rx_desc(&b)));
        b[4..8].copy_from_slice(&(RX_ATTN_MSDU_DONE | RX_ATTN_MSDU_LENGTH_ERR).to_le_bytes());
        assert_eq!(rx_desc(&b).msdu_len, 0);
    }
}
