//! WMI-TLV do QCA6174 (firmware WLAN.RM.4.4.1, `wmi_op_version` 4 = TLV): comandos que o driver manda e eventos que ele entende.
//! Traducao de `ath10k/wmi-tlv.c` (`ath10k_wmi_tlv_op_gen_*`, `_op_pull_*`, `ath10k_wmi_tlv_iter`) e `wmi.c`
//! (`ath10k_wmi_put_wmi_channel`, `ath10k_wmi_start_scan_init`) do Linux 6.12.
//!
//! Cada mensagem WMI = cabecalho de 4 bytes (`wmi_cmd_hdr`: id nos 24 bits baixos) + sequencia de TLVs
//! (`struct wmi_tlv`: len u16, tag u16, valor). Os layouts foram conferidos byte a byte contra `golden_wmi.rs`, gerado em C com as
//! structs reais do kernel (`tools/golden-tests/wmi/`).
use crate::wmi_ids::*;
use alloc::vec::Vec;

pub const HDR: usize = 4;
pub const CMD_ID_MASK: u32 = 0x00FF_FFFF;

// versao do ABI TLV (wmi-tlv.c)
pub const ABI_VER0: u32 = 1 << 24;
pub const ABI_VER1: u32 = 53;
pub const ABI_NS0: u32 = 0x5F41_4351;
pub const ABI_NS1: u32 = 0x0000_4C4D;

// valores de wmi.h usados pelo driver
pub const VDEV_TYPE_STA: u32 = 2;
pub const PEER_TYPE_DEFAULT: u32 = 0;
pub const MODE_11A: u32 = 0;
pub const MODE_11G: u32 = 1;
pub const MODE_11NA_HT20: u32 = 4;
pub const MODE_11NG_HT20: u32 = 5;
pub const CHAN_FLAG_HT40_PLUS: u32 = 1 << 6;
pub const CHAN_FLAG_PASSIVE: u32 = 1 << 7;
pub const CHAN_FLAG_ADHOC_ALLOWED: u32 = 1 << 8;
pub const CHAN_FLAG_DFS: u32 = 1 << 10;
pub const CHAN_FLAG_ALLOW_HT: u32 = 1 << 11;
pub const CHAN_FLAG_ALLOW_VHT: u32 = 1 << 12;
pub const SCAN_FLAG_PASSIVE: u32 = 0x1;
pub const SCAN_CHAN_STAT_EVENT: u32 = 0x10;
pub const SCAN_FILTER_PROBE_REQ: u32 = 0x20;
pub const SCAN_PRIORITY_LOW: u32 = 1;
pub const SCAN_EVENT_STARTED: u32 = 1 << 0;
pub const SCAN_EVENT_COMPLETED: u32 = 1 << 1;
pub const SCAN_EVENT_BSS_CHANNEL: u32 = 1 << 2;
pub const SCAN_EVENT_FOREIGN_CHANNEL: u32 = 1 << 3;
pub const SCAN_EVENT_DEQUEUED: u32 = 1 << 4;
pub const SCAN_EVENT_START_FAILED: u32 = 1 << 6;
pub const SCAN_EVENT_FOREIGN_CHANNEL_EXIT: u32 = 1 << 8;
pub const HOST_SCAN_REQ_ID_PREFIX: u32 = 0xA000;
pub const HOST_SCAN_REQUESTOR_ID_PREFIX: u32 = 0xA000;
pub const SCAN_STOP_ONE: u32 = 0;
pub const KEY_PAIRWISE: u32 = 0x00;
pub const KEY_GROUP: u32 = 0x01;
pub const KEY_TX_USAGE: u32 = 0x02;
pub const CIPHER_NONE: u32 = 0;
pub const CIPHER_AES_CCM: u32 = 4;
pub const RC_DS_FLAG: u32 = 0x01;
pub const RC_SGI_FLAG: u32 = 0x04;
pub const RC_HT_FLAG: u32 = 0x08;
pub const RC_TX_STBC_FLAG: u32 = 0x20;
pub const RC_RX_STBC_FLAG_S: u32 = 6;
pub const RC_TS_FLAG: u32 = 0x200;
pub const STA_PS_PARAM_RX_WAKE_POLICY: u32 = 0;
pub const STA_PS_RX_WAKE_POLICY_WAKE: u32 = 0;
/// C25: os outros parâmetros de economia da estação (`enum wmi_sta_powersave_param`, Linux `wmi.h`).
pub const STA_PS_PARAM_TX_WAKE_THRESHOLD: u32 = 1;
pub const STA_PS_PARAM_PSPOLL_COUNT: u32 = 2;
pub const STA_PS_PARAM_INACTIVITY_TIME: u32 = 3;
pub const STA_PS_TX_WAKE_THRESHOLD_ALWAYS: u32 = 0;
pub const STA_PS_PSPOLL_COUNT_NO_MAX: u32 = 0;
pub const STA_PS_MODE_DISABLED: u32 = 0;
pub const STA_PS_MODE_ENABLED: u32 = 1;
pub const NUM_UNITS_IS_NUM_VDEVS: u32 = 1 << 0;
pub const NUM_UNITS_IS_NUM_PEERS: u32 = 1 << 1;
pub const NUM_UNITS_IS_NUM_ACTIVE_PEERS: u32 = 1 << 2;
/// `WMI_TLV_FLAG_MGMT_BUNDLE_TX_COMPL`.
pub const FLAG_MGMT_BUNDLE_TX_COMPL: u32 = 1 << 9;
/// `TARGET_TLV_NUM_VDEVS` / `_PEERS` / `_MSDU_DESC` / `_WOW_PATTERNS` (hw.h).
pub const NUM_VDEVS: u32 = 4;
pub const NUM_PEERS: u32 = 33;
pub const NUM_MSDU_DESC: u32 = 1024 + 32;
pub const NUM_WOW_PATTERNS: u32 = 22;
/// `ATH10K_DEFAULT_NOISE_FLOOR`: RSSI = SNR + ruido.
pub const NOISE_FLOOR: i32 = -95;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WmiError {
    /// TLV cortado ou menor que o minimo da struct (`ath10k_wmi_tlv_iter`).
    Malformed,
    /// Falta um TLV obrigatorio.
    Missing(u32),
    /// O firmware fala outra versao do ABI TLV.
    Abi,
}

// ───────────── escrita ─────────────

#[derive(Default)]
struct W(Vec<u8>);
impl W {
    fn u32(&mut self, v: u32) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    /// `struct wmi_mac_addr`: 6 bytes + 2 de preenchimento.
    fn mac(&mut self, m: &[u8; 6]) -> &mut Self { self.0.extend_from_slice(m); self.0.extend_from_slice(&[0, 0]); self }
    fn zeros(&mut self, n: usize) -> &mut Self { self.0.resize(self.0.len() + n, 0); self }
    fn bytes(&mut self, b: &[u8]) -> &mut Self { self.0.extend_from_slice(b); self }
}

fn tlv(out: &mut Vec<u8>, tag: u32, body: &[u8]) {
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend_from_slice(&(tag as u16).to_le_bytes());
    out.extend_from_slice(body);
}
fn one(tag: u32, body: &W) -> Vec<u8> { let mut v = Vec::new(); tlv(&mut v, tag, &body.0); v }
fn pad4(b: &[u8]) -> Vec<u8> { let mut v = b.to_vec(); while v.len() % 4 != 0 { v.push(0); } v }

/// Mensagem completa: cabecalho `wmi_cmd_hdr` + corpo TLV.
pub fn frame(cmd_id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(HDR + body.len());
    v.extend_from_slice(&(cmd_id & CMD_ID_MASK).to_le_bytes());
    v.extend_from_slice(body);
    v
}

/// Um bloco de memoria do host entregue ao firmware no INIT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemChunk { pub req_id: u32, pub paddr: u32, pub len: u32 }

/// `ath10k_wmi_tlv_op_gen_init` (decap nativa do 802.11, como o padrao do ath10k).
pub fn init(chunks: &[MemChunk], rx_full_reorder: bool) -> Vec<u8> {
    let mut cmd = W::default();
    cmd.u32(ABI_VER0).u32(ABI_VER1).u32(ABI_NS0).u32(ABI_NS1).u32(0).u32(0).u32(chunks.len() as u32);
    let offload = if rx_full_reorder { NUM_VDEVS } else { 0 };
    let mut c = W::default();
    c.u32(NUM_VDEVS).u32(NUM_PEERS).u32(offload).u32(offload).u32(2).u32(NUM_PEERS * 2).u32(0x10).u32(7).u32(7)
        .u32(0x64).u32(0x64).u32(0x64).u32(0x28) // rx_timeout_pri[4]
        .u32(crate::htt::TXRX_NATIVE_WIFI) // rx_decap_mode
        .u32(4).u32(NUM_VDEVS).u32(NUM_VDEVS).u32(8) // scan_max_pending, bmiss/roam offload, roam profiles
        .u32(0).u32(0).u32(0).u32(0x400).u32(0x20) // mcast..., tx_dbg_log_size, num_wds_entries
        .u32(0).u32(0).u32(0).u32(0).u32(2).u32(NUM_MSDU_DESC).u32(2).u32(1).u32(0x20).u32(2).u32(5).u32(NUM_WOW_PATTERNS)
        .u32(6).u32(0).u32(1).u32(1).u32(0).u32(0).u32(0).u32(0).u32(FLAG_MGMT_BUNDLE_TX_COMPL);
    let mut arr = Vec::new();
    for m in chunks {
        let mut ch = W::default();
        ch.u32(m.req_id).u32(m.paddr).u32(m.len).u32(0); // ptr_high: so com WMI_SERVICE_SUPPORT_EXTEND_ADDRESS (paddr < 4 GiB aqui)
        tlv(&mut arr, WMI_TLV_TAG_STRUCT_WLAN_HOST_MEMORY_CHUNK, &ch.0);
    }
    let mut v = one(WMI_TLV_TAG_STRUCT_INIT_CMD, &cmd);
    tlv(&mut v, WMI_TLV_TAG_STRUCT_RESOURCE_CONFIG, &c.0);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_STRUCT, &arr);
    v
}

/// Canal para `SCAN_CHAN_LIST` e `VDEV_START` (`struct wmi_channel_arg`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel { pub freq: u16, pub mode: u32, pub passive: bool, pub radar: bool, pub max_power: u8, pub reg_power: u8 }

/// `ath10k_wmi_put_wmi_channel` com as escolhas do `ath10k_update_channel_list` (HT/VHT permitidos, HT40+ se nao proibido).
fn put_channel(w: &mut W, c: &Channel, for_scan: bool) {
    let mut flags = 0;
    if for_scan {
        if c.passive || c.radar { flags |= CHAN_FLAG_PASSIVE; } else { flags |= CHAN_FLAG_ADHOC_ALLOWED; }
        flags |= CHAN_FLAG_ALLOW_HT | CHAN_FLAG_ALLOW_VHT | CHAN_FLAG_HT40_PLUS;
        if c.radar { flags |= CHAN_FLAG_DFS; }
    }
    let reginfo0 = c.max_power as u32 * 0x100 | (c.reg_power as u32) << 16; // min 0, max, reg, classe 0
    let reginfo1 = (c.max_power as u32) << 8; // antena 0, max_tx_power
    w.u32(c.freq as u32).u32(c.freq as u32).u32(0).u32((c.mode & 0xFF) | flags).u32(reginfo0).u32(reginfo1);
}

/// `ath10k_wmi_tlv_op_gen_scan_chan_list`.
pub fn scan_chan_list(chans: &[Channel]) -> Vec<u8> {
    let mut cmd = W::default();
    cmd.u32(chans.len() as u32);
    let mut arr = Vec::new();
    for c in chans { let mut w = W::default(); put_channel(&mut w, c, true); tlv(&mut arr, WMI_TLV_TAG_STRUCT_CHANNEL, &w.0); }
    let mut v = one(WMI_TLV_TAG_STRUCT_SCAN_CHAN_LIST_CMD, &cmd);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_STRUCT, &arr);
    v
}

/// `ath10k_wmi_tlv_op_gen_start_scan` com os valores de `ath10k_wmi_start_scan_init`/`ath10k_hw_scan`: `ssid` = `Some(b"")` e o
/// SSID curinga (varredura ativa, como o wpa_supplicant), `None` = so escutar. `ie` = elementos extras da Probe Request.
pub fn start_scan(vdev: u32, scan_id: u32, freqs: &[u16], ssid: Option<&[u8]>, ie: &[u8]) -> Vec<u8> {
    let mut flags = SCAN_CHAN_STAT_EVENT;
    if ssid.is_none() { flags |= SCAN_FLAG_PASSIVE; }
    flags ^= SCAN_FILTER_PROBE_REQ; // "WMI-TLV inverts the logic behind the following flag"
    let events = SCAN_EVENT_STARTED | SCAN_EVENT_COMPLETED | SCAN_EVENT_BSS_CHANNEL | SCAN_EVENT_FOREIGN_CHANNEL | SCAN_EVENT_FOREIGN_CHANNEL_EXIT | SCAN_EVENT_DEQUEUED;
    let n_ssids = ssid.is_some() as u32;
    let mut cmd = W::default();
    cmd.u32(HOST_SCAN_REQ_ID_PREFIX | scan_id).u32(HOST_SCAN_REQUESTOR_ID_PREFIX | 1).u32(vdev).u32(SCAN_PRIORITY_LOW).u32(events)
        .u32(50).u32(150).u32(50).u32(500).u32(0).u32(0).u32(0).u32(20000).u32(5).u32(flags) // common
        .u32(0).u32(freqs.len() as u32).u32(1).u32(n_ssids).u32(ie.len() as u32).u32(3).zeros(8).zeros(8);
    let mut v = one(WMI_TLV_TAG_STRUCT_START_SCAN_CMD, &cmd);
    let mut ch = W::default();
    for f in freqs { ch.u32(*f as u32); }
    tlv(&mut v, WMI_TLV_TAG_ARRAY_UINT32, &ch.0);
    let mut ss = W::default();
    if let Some(s) = ssid { let s = &s[..s.len().min(32)]; ss.u32(s.len() as u32).bytes(s).zeros(32 - s.len()); }
    tlv(&mut v, WMI_TLV_TAG_ARRAY_FIXED_STRUCT, &ss.0);
    let mut bs = W::default();
    bs.mac(&[0xFF; 6]);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_FIXED_STRUCT, &bs.0);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_BYTE, &pad4(ie));
    v
}

/// `ath10k_wmi_tlv_op_gen_stop_scan` (WMI_SCAN_STOP_ONE).
pub fn stop_scan(vdev: u32, scan_id: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(HOST_SCAN_REQUESTOR_ID_PREFIX | 1).u32(HOST_SCAN_REQ_ID_PREFIX | scan_id).u32(SCAN_STOP_ONE).u32(vdev);
    one(WMI_TLV_TAG_STRUCT_STOP_SCAN_CMD, &w)
}

pub fn vdev_create(vdev: u32, kind: u32, mac: &[u8; 6]) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).u32(kind).u32(WMI_TLV_VDEV_SUBTYPE_NONE).mac(mac);
    one(WMI_TLV_TAG_STRUCT_VDEV_CREATE_CMD, &w)
}
fn vdev_only(tag: u32, vdev: u32) -> Vec<u8> { let mut w = W::default(); w.u32(vdev); one(tag, &w) }
pub fn vdev_delete(vdev: u32) -> Vec<u8> { vdev_only(WMI_TLV_TAG_STRUCT_VDEV_DELETE_CMD, vdev) }
pub fn vdev_down(vdev: u32) -> Vec<u8> { vdev_only(WMI_TLV_TAG_STRUCT_VDEV_DOWN_CMD, vdev) }
pub fn vdev_stop(vdev: u32) -> Vec<u8> { vdev_only(WMI_TLV_TAG_STRUCT_VDEV_STOP_CMD, vdev) }

/// `ath10k_wmi_tlv_op_gen_vdev_start` para estacao (sem SSID: so AP/IBSS mandam), sem NoA.
pub fn vdev_start(vdev: u32, bcn_intval: u32, dtim: u32, ch: &Channel) -> Vec<u8> {
    let mut cmd = W::default();
    cmd.u32(vdev).u32(0).u32(bcn_intval).u32(dtim).u32(0).zeros(36).u32(0).u32(0).u32(0).u32(0);
    let mut c = W::default();
    put_channel(&mut c, ch, false);
    let mut v = one(WMI_TLV_TAG_STRUCT_VDEV_START_REQUEST_CMD, &cmd);
    tlv(&mut v, WMI_TLV_TAG_STRUCT_CHANNEL, &c.0);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_STRUCT, &[]);
    v
}

pub fn vdev_up(vdev: u32, aid: u32, bssid: &[u8; 6]) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).u32(aid).mac(bssid);
    one(WMI_TLV_TAG_STRUCT_VDEV_UP_CMD, &w)
}

pub fn vdev_set_param(vdev: u32, param: u32, value: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).u32(param).u32(value);
    one(WMI_TLV_TAG_STRUCT_VDEV_SET_PARAM_CMD, &w)
}

/// `ath10k_wmi_tlv_op_gen_vdev_install_key` (contadores zerados, como o ath10k).
pub fn install_key(vdev: u32, peer: &[u8; 6], idx: u32, flags: u32, cipher: u32, key: &[u8]) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).mac(peer).u32(idx).u32(flags).u32(cipher).zeros(24 + 32).u32(key.len() as u32).u32(0).u32(0);
    let mut v = one(WMI_TLV_TAG_STRUCT_VDEV_INSTALL_KEY_CMD, &w);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_BYTE, &pad4(key));
    v
}

pub fn peer_create(vdev: u32, peer: &[u8; 6]) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).mac(peer).u32(PEER_TYPE_DEFAULT);
    one(WMI_TLV_TAG_STRUCT_PEER_CREATE_CMD, &w)
}
pub fn peer_delete(vdev: u32, peer: &[u8; 6]) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).mac(peer);
    one(WMI_TLV_TAG_STRUCT_PEER_DELETE_CMD, &w)
}
pub fn peer_set_param(vdev: u32, peer: &[u8; 6], param: u32, value: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).mac(peer).u32(param).u32(value);
    one(WMI_TLV_TAG_STRUCT_PEER_SET_PARAM_CMD, &w)
}

/// Argumentos de `PEER_ASSOC` (`struct wmi_peer_assoc_complete_arg`, sem VHT).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerAssoc {
    pub addr: [u8; 6],
    pub vdev: u32,
    pub aid: u32,
    pub flags: u32,
    pub caps: u32,
    pub listen_intval: u32,
    pub ht_caps: u32,
    pub max_mpdu: u32,
    pub mpdu_density: u32,
    pub rate_caps: u32,
    pub nss: u32,
    pub phymode: u32,
    pub legacy_rates: Vec<u8>,
    pub ht_rates: Vec<u8>,
}

/// `ath10k_wmi_tlv_op_gen_peer_assoc`.
pub fn peer_assoc(a: &PeerAssoc) -> Vec<u8> {
    let mut w = W::default();
    w.mac(&a.addr).u32(a.vdev).u32(1).u32(a.aid).u32(a.flags).u32(a.caps).u32(a.listen_intval).u32(a.ht_caps).u32(a.max_mpdu)
        .u32(a.mpdu_density).u32(a.rate_caps).u32(a.nss).u32(0).u32(a.phymode).zeros(8).u32(a.legacy_rates.len() as u32).u32(a.ht_rates.len() as u32);
    let mut v = one(WMI_TLV_TAG_STRUCT_PEER_ASSOC_COMPLETE_CMD, &w);
    tlv(&mut v, WMI_TLV_TAG_ARRAY_BYTE, &pad4(&a.legacy_rates));
    tlv(&mut v, WMI_TLV_TAG_ARRAY_BYTE, &pad4(&a.ht_rates));
    tlv(&mut v, WMI_TLV_TAG_STRUCT_VHT_RATE_SET, &[0u8; 16]);
    v
}

pub fn pdev_set_param(param: u32, value: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(0).u32(param).u32(value);
    one(WMI_TLV_TAG_STRUCT_PDEV_SET_PARAM_CMD, &w)
}

/// C25: `wmi_tlv_sta_powersave_mode_cmd` (`ath10k_wmi_set_psmode`): liga ou desliga a economia da estação.
pub fn sta_ps_mode(vdev: u32, mode: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).u32(mode);
    one(WMI_TLV_TAG_STRUCT_STA_POWERSAVE_MODE_CMD, &w)
}

pub fn sta_ps_param(vdev: u32, param: u32, value: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(vdev).u32(param).u32(value);
    one(WMI_TLV_TAG_STRUCT_STA_POWERSAVE_PARAM_CMD, &w)
}

/// `ath10k_wmi_tlv_op_gen_echo`: o firmware responde `ECHO_EVENT` com o mesmo valor (barreira: tudo antes ja foi processado).
pub fn echo(value: u32) -> Vec<u8> {
    let mut w = W::default();
    w.u32(value);
    one(WMI_TLV_TAG_STRUCT_ECHO_CMD, &w)
}

// ───────────── leitura ─────────────

fn le32(b: &[u8], o: usize) -> u32 { b.get(o..o + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])) }

/// Tamanho minimo de cada struct de evento (`wmi_tlv_policies`).
fn min_len(tag: u32) -> usize {
    match tag {
        WMI_TLV_TAG_STRUCT_SCAN_EVENT => 24,
        WMI_TLV_TAG_STRUCT_MGMT_RX_HDR => 40,
        WMI_TLV_TAG_STRUCT_VDEV_START_RESPONSE_EVENT => 16,
        WMI_TLV_TAG_STRUCT_PEER_STA_KICKOUT_EVENT => 8,
        WMI_TLV_TAG_STRUCT_SERVICE_READY_EVENT => 104,
        WMI_TLV_TAG_STRUCT_HAL_REG_CAPABILITIES => 36,
        WMI_TLV_TAG_STRUCT_WLAN_HOST_MEM_REQ => 16,
        WMI_TLV_TAG_STRUCT_READY_EVENT => 36,
        WMI_TLV_TAG_STRUCT_ROAM_EVENT => 12,
        _ => 0,
    }
}

/// `ath10k_wmi_tlv_iter`: lista `(tag, valor)`.
pub fn tlvs(mut b: &[u8]) -> Result<Vec<(u32, &[u8])>, WmiError> {
    let mut out = Vec::new();
    while !b.is_empty() {
        if b.len() < 4 { return Err(WmiError::Malformed); }
        let len = u16::from_le_bytes([b[0], b[1]]) as usize;
        let tag = u16::from_le_bytes([b[2], b[3]]) as u32;
        let v = b.get(4..4 + len).ok_or(WmiError::Malformed)?;
        if len < min_len(tag) { return Err(WmiError::Malformed); }
        out.push((tag, v));
        b = &b[4 + len..];
    }
    Ok(out)
}
fn find<'a>(t: &[(u32, &'a [u8])], tag: u32) -> Result<&'a [u8], WmiError> { t.iter().find(|e| e.0 == tag).map(|e| e.1).ok_or(WmiError::Missing(tag)) }

/// Pedido de memoria do firmware (`struct wlan_host_mem_req`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemReq { pub req_id: u32, pub unit_size: u32, pub num_unit_info: u32, pub num_units: u32 }
impl MemReq {
    /// Bytes a reservar (`ath10k_wmi_event_service_ready_work` + `ath10k_wmi_alloc_chunk`, com `max_num_peers`/`vdevs` do TLV).
    pub fn bytes(&self) -> u32 {
        let units = if self.num_unit_info & (NUM_UNITS_IS_NUM_ACTIVE_PEERS | NUM_UNITS_IS_NUM_PEERS) != 0 { NUM_PEERS + 1 }
            else if self.num_unit_info & NUM_UNITS_IS_NUM_VDEVS != 0 { NUM_VDEVS + 1 } else { self.num_units };
        units.saturating_mul((self.unit_size + 3) & !3)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceReady {
    pub fw_build: u32,
    pub phy_capability: u32,
    pub num_rf_chains: u32,
    pub ht_cap_info: u32,
    pub vht_cap_info: u32,
    pub eeprom_rd: u32,
    pub services: Vec<u32>,
    pub mem_reqs: Vec<MemReq>,
}
impl ServiceReady {
    /// Bit do mapa de servicos WMI-TLV (so os 128 primeiros vem neste evento).
    pub fn has(&self, svc: u32) -> bool { self.services.get((svc / 32) as usize).is_some_and(|w| w & (1 << (svc % 32)) != 0) }
}

/// `ath10k_wmi_tlv_op_pull_svc_rdy_ev` (inclui a checagem do ABI).
pub fn service_ready(body: &[u8]) -> Result<ServiceReady, WmiError> {
    let t = tlvs(body)?;
    let ev = find(&t, WMI_TLV_TAG_STRUCT_SERVICE_READY_EVENT)?;
    let reg = find(&t, WMI_TLV_TAG_STRUCT_HAL_REG_CAPABILITIES)?;
    let bmap = find(&t, WMI_TLV_TAG_ARRAY_UINT32)?; // o PRIMEIRO array de u32 e o mapa de servicos
    let reqs = find(&t, WMI_TLV_TAG_ARRAY_STRUCT)?;
    if le32(ev, 4) != ABI_VER0 || le32(ev, 12) != ABI_NS0 || le32(ev, 16) != ABI_NS1 || le32(ev, 20) != 0 || le32(ev, 24) != 0 { return Err(WmiError::Abi); }
    let mut mem_reqs = Vec::new();
    for (tag, r) in tlvs(reqs)? {
        if tag != WMI_TLV_TAG_STRUCT_WLAN_HOST_MEM_REQ { return Err(WmiError::Malformed); }
        mem_reqs.push(MemReq { req_id: le32(r, 0), unit_size: le32(r, 4), num_unit_info: le32(r, 8), num_units: le32(r, 12) });
    }
    if mem_reqs.len() > 16 { return Err(WmiError::Malformed); } // WMI_MAX_MEM_REQS
    Ok(ServiceReady {
        fw_build: le32(ev, 0), phy_capability: le32(ev, 28), num_rf_chains: le32(ev, 36), ht_cap_info: le32(ev, 40), vht_cap_info: le32(ev, 44),
        eeprom_rd: le32(reg, 0), services: bmap.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(), mem_reqs,
    })
}

/// Evento WMI ja decodificado (so os que o driver usa).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    ServiceReady(ServiceReady),
    /// `READY`: MAC do cartao e status.
    Ready { mac: [u8; 6], status: u32 },
    Scan { kind: u32, reason: u32, freq: u32, vdev: u32 },
    /// Quadro de gerenciamento recebido (beacon, probe response, auth, assoc response, deauth...).
    MgmtRx { channel: u32, snr: u32, status: u32, frame: &'a [u8] },
    VdevStart { vdev: u32, status: u32 },
    VdevStopped { vdev: u32 },
    PeerKickout { mac: [u8; 6] },
    /// `ROAM` (motivo 1 = perda de beacons).
    Roam { vdev: u32, reason: u32 },
    Echo { value: u32 },
    Other(u32),
}

fn mac_at(b: &[u8], o: usize) -> [u8; 6] { let mut m = [0u8; 6]; if let Some(s) = b.get(o..o + 6) { m.copy_from_slice(s); } m }

/// Separa o cabecalho e decodifica. `msg` = carga HTC do endpoint WMI.
pub fn decode(msg: &[u8]) -> Result<Event<'_>, WmiError> {
    if msg.len() < HDR { return Err(WmiError::Malformed); }
    let id = le32(msg, 0) & CMD_ID_MASK;
    let body = &msg[HDR..];
    Ok(match id {
        WMI_TLV_SERVICE_READY_EVENTID => Event::ServiceReady(service_ready(body)?),
        WMI_TLV_READY_EVENTID => {
            let t = tlvs(body)?;
            let ev = find(&t, WMI_TLV_TAG_STRUCT_READY_EVENT)?;
            Event::Ready { mac: mac_at(ev, 24), status: le32(ev, 32) }
        }
        WMI_TLV_SCAN_EVENTID => {
            let t = tlvs(body)?;
            let ev = find(&t, WMI_TLV_TAG_STRUCT_SCAN_EVENT)?;
            Event::Scan { kind: le32(ev, 0), reason: le32(ev, 4), freq: le32(ev, 8), vdev: le32(ev, 20) }
        }
        WMI_TLV_MGMT_RX_EVENTID => {
            let t = tlvs(body)?;
            let ev = find(&t, WMI_TLV_TAG_STRUCT_MGMT_RX_HDR)?;
            let fr = find(&t, WMI_TLV_TAG_ARRAY_BYTE)?;
            let n = le32(ev, 16) as usize;
            Event::MgmtRx { channel: le32(ev, 0), snr: le32(ev, 4), status: le32(ev, 20), frame: fr.get(..n).ok_or(WmiError::Malformed)? }
        }
        WMI_TLV_VDEV_START_RESP_EVENTID => {
            let t = tlvs(body)?;
            let ev = find(&t, WMI_TLV_TAG_STRUCT_VDEV_START_RESPONSE_EVENT)?;
            Event::VdevStart { vdev: le32(ev, 0), status: le32(ev, 12) }
        }
        WMI_TLV_VDEV_STOPPED_EVENTID => Event::VdevStopped { vdev: tlvs(body)?.first().map_or(0, |e| le32(e.1, 0)) },
        WMI_TLV_PEER_STA_KICKOUT_EVENTID => {
            let t = tlvs(body)?;
            Event::PeerKickout { mac: mac_at(find(&t, WMI_TLV_TAG_STRUCT_PEER_STA_KICKOUT_EVENT)?, 0) }
        }
        WMI_TLV_ROAM_EVENTID => {
            let t = tlvs(body)?;
            let ev = find(&t, WMI_TLV_TAG_STRUCT_ROAM_EVENT)?;
            Event::Roam { vdev: le32(ev, 0), reason: le32(ev, 4) }
        }
        WMI_TLV_ECHO_EVENTID => Event::Echo { value: tlvs(body)?.first().map_or(0, |e| le32(e.1, 0)) },
        other => Event::Other(other),
    })
}

/// SNR do firmware -> dBm aproximado.
pub fn rssi_dbm(snr: u32) -> i32 { snr as i32 + NOISE_FLOOR }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::golden_wmi as g;
    const MAC: [u8; 6] = [0x00, 0x0e, 0x8e, 0x12, 0x34, 0x56];
    const BSS: [u8; 6] = [0xa0, 0xb1, 0xc2, 0xd3, 0xe4, 0xf5];

    #[test]
    fn ids_and_constants_match_the_kernel_headers() {
        assert_eq!((ABI_VER0 as u64, ABI_VER1 as u64, ABI_NS0 as u64, ABI_NS1 as u64), (g::ABI_VER0, g::ABI_VER1, g::ABI_NS0, g::ABI_NS1));
        for (a, b) in [
            (WMI_TLV_INIT_CMDID, g::CMD_INIT), (WMI_TLV_START_SCAN_CMDID, g::CMD_START_SCAN), (WMI_TLV_STOP_SCAN_CMDID, g::CMD_STOP_SCAN),
            (WMI_TLV_SCAN_CHAN_LIST_CMDID, g::CMD_SCAN_CHAN_LIST), (WMI_TLV_PDEV_SET_PARAM_CMDID, g::CMD_PDEV_SET_PARAM),
            (WMI_TLV_VDEV_CREATE_CMDID, g::CMD_VDEV_CREATE), (WMI_TLV_VDEV_DELETE_CMDID, g::CMD_VDEV_DELETE), (WMI_TLV_VDEV_START_REQUEST_CMDID, g::CMD_VDEV_START),
            (WMI_TLV_VDEV_UP_CMDID, g::CMD_VDEV_UP), (WMI_TLV_VDEV_STOP_CMDID, g::CMD_VDEV_STOP), (WMI_TLV_VDEV_DOWN_CMDID, g::CMD_VDEV_DOWN),
            (WMI_TLV_VDEV_SET_PARAM_CMDID, g::CMD_VDEV_SET_PARAM), (WMI_TLV_VDEV_INSTALL_KEY_CMDID, g::CMD_VDEV_INSTALL_KEY),
            (WMI_TLV_PEER_CREATE_CMDID, g::CMD_PEER_CREATE), (WMI_TLV_PEER_DELETE_CMDID, g::CMD_PEER_DELETE), (WMI_TLV_PEER_SET_PARAM_CMDID, g::CMD_PEER_SET_PARAM),
            (WMI_TLV_PEER_ASSOC_CMDID, g::CMD_PEER_ASSOC), (WMI_TLV_STA_POWERSAVE_PARAM_CMDID, g::CMD_STA_PS_PARAM), (WMI_TLV_ECHO_CMDID, g::CMD_ECHO),
            (WMI_TLV_SERVICE_READY_EVENTID, g::EV_SERVICE_READY), (WMI_TLV_READY_EVENTID, g::EV_READY), (WMI_TLV_SCAN_EVENTID, g::EV_SCAN),
            (WMI_TLV_MGMT_RX_EVENTID, g::EV_MGMT_RX), (WMI_TLV_VDEV_START_RESP_EVENTID, g::EV_VDEV_START_RESP), (WMI_TLV_VDEV_STOPPED_EVENTID, g::EV_VDEV_STOPPED),
            (WMI_TLV_PEER_STA_KICKOUT_EVENTID, g::EV_PEER_KICKOUT), (WMI_TLV_ROAM_EVENTID, g::EV_ROAM), (WMI_TLV_ECHO_EVENTID, g::EV_ECHO),
            (WMI_TLV_PEER_AUTHORIZE, g::PEER_PARAM_AUTHORIZE), (WMI_TLV_PEER_DUMMY_VAR, g::PEER_PARAM_DUMMY_VAR), (WMI_TLV_PEER_AUTH, g::PEER_FLAG_AUTH),
            (WMI_TLV_PEER_QOS, g::PEER_FLAG_QOS), (WMI_TLV_PEER_NEED_PTK_4_WAY, g::PEER_FLAG_NEED_PTK), (WMI_TLV_PEER_HT, g::PEER_FLAG_HT),
            (CIPHER_AES_CCM, g::CIPHER_AES_CCM), (CIPHER_NONE, g::CIPHER_NONE), (WMI_TLV_SERVICE_RX_FULL_REORDER, g::SVC_RX_FULL_REORDER),
            (WMI_TLV_SERVICE_MGMT_TX_WMI, g::SVC_MGMT_TX_WMI), (FLAG_MGMT_BUNDLE_TX_COMPL, g::FLAG_MGMT_BUNDLE_TX_COMPL),
            (WMI_TLV_TAG_STRUCT_SERVICE_READY_EVENT, g::TAG_SVC_RDY), (WMI_TLV_TAG_STRUCT_MGMT_RX_HDR, g::TAG_MGMT_RX_HDR), (WMI_TLV_TAG_ARRAY_BYTE, g::TAG_ARRAY_BYTE),
        ] { assert_eq!(a as u64, b); }
        assert_eq!(g::SZ_RES_CFG, 176);
        assert_eq!(g::SZ_CHANNEL, 24);
    }

    #[test]
    fn commands_are_byte_identical_to_the_kernel_structs() {
        assert_eq!(init(&[MemChunk { req_id: 3, paddr: 0x1234_0000, len: 0x8000 }], false), g::INIT_ONE_CHUNK);
        assert_eq!(start_scan(0, 0, &[2412, 2437, 5180], Some(b""), &[1, 4, 0x02, 0x04, 0x0b, 0x16, 0xdd, 0]), g::START_SCAN_3CH);
        assert_eq!(stop_scan(0, 0), g::STOP_SCAN);
        let c1 = Channel { freq: 2412, mode: MODE_11G, passive: false, radar: false, max_power: 40, reg_power: 40 };
        let c52 = Channel { freq: 5260, mode: MODE_11A, passive: true, radar: true, max_power: 46, reg_power: 46 };
        assert_eq!(scan_chan_list(&[c1, c52]), g::SCAN_CHAN_LIST_2);
        assert_eq!(vdev_create(0, VDEV_TYPE_STA, &MAC), g::VDEV_CREATE_STA);
        assert_eq!(vdev_delete(0), g::VDEV_DELETE);
        let c6 = Channel { freq: 2437, mode: MODE_11NG_HT20, passive: false, radar: false, max_power: 40, reg_power: 40 };
        assert_eq!(vdev_start(0, 100, 1, &c6), g::VDEV_START_CH6_HT20);
        assert_eq!(vdev_up(0, 5, &BSS), g::VDEV_UP);
        assert_eq!(vdev_down(0), g::VDEV_DOWN);
        assert_eq!(vdev_stop(0), g::VDEV_STOP);
        assert_eq!(vdev_set_param(0, 0x1234, 7), g::VDEV_SET_PARAM);
        let key: Vec<u8> = (0x10..0x20).collect();
        assert_eq!(install_key(0, &BSS, 0, KEY_PAIRWISE, CIPHER_AES_CCM, &key), g::INSTALL_KEY_PTK);
        assert_eq!(peer_create(0, &BSS), g::PEER_CREATE);
        assert_eq!(peer_delete(0, &BSS), g::PEER_DELETE);
        assert_eq!(peer_set_param(0, &BSS, WMI_TLV_PEER_AUTHORIZE, 1), g::PEER_AUTHORIZE);
        let pa = PeerAssoc {
            addr: BSS, vdev: 0, aid: 5, flags: WMI_TLV_PEER_AUTH | WMI_TLV_PEER_NEED_PTK_4_WAY | WMI_TLV_PEER_HT, caps: 0x0431, listen_intval: 1,
            ht_caps: 0x01ad, max_mpdu: 65535, mpdu_density: 4, rate_caps: RC_HT_FLAG | RC_DS_FLAG, nss: 2, phymode: MODE_11NG_HT20,
            legacy_rates: alloc::vec![0x82, 0x84, 0x8b, 0x96, 12], ht_rates: (0..16).collect(),
        };
        assert_eq!(peer_assoc(&pa), g::PEER_ASSOC_HT);
        assert_eq!(pdev_set_param(0x55, 1), g::PDEV_SET_PARAM);
        assert_eq!(sta_ps_param(0, STA_PS_PARAM_RX_WAKE_POLICY, STA_PS_RX_WAKE_POLICY_WAKE), g::STA_PS_RX_WAKE);
        // C25: modo de economia: cabeçalho TLV (8 bytes de corpo, tag 0x6c) + vdev + modo
        assert_eq!(sta_ps_mode(0, STA_PS_MODE_ENABLED), [8, 0, 0x6c, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(sta_ps_param(0, STA_PS_PARAM_INACTIVITY_TIME, 200)[4..], [0, 0, 0, 0, 3, 0, 0, 0, 200, 0, 0, 0]);
    }

    fn ev(id: u32, body: &[u8]) -> Vec<u8> { frame(id, body) }

    #[test]
    fn events_decode_like_the_kernel() {
        let s = match decode(&ev(WMI_TLV_SERVICE_READY_EVENTID, g::EV_SVC_RDY_SAMPLE)).unwrap() { Event::ServiceReady(s) => s, e => panic!("{:?}", e) };
        assert_eq!((s.fw_build, s.ht_cap_info, s.num_rf_chains, s.eeprom_rd), (0x309, 0x1ad, 2, 0x6c));
        assert!(s.has(3) && s.has(WMI_TLV_SERVICE_RX_FULL_REORDER) && !s.has(4));
        assert_eq!(s.mem_reqs, [MemReq { req_id: 3, unit_size: 256, num_unit_info: NUM_UNITS_IS_NUM_PEERS, num_units: 0 }]);
        assert_eq!(s.mem_reqs[0].bytes(), 34 * 256, "num_peers + 1 unidades");
        assert_eq!(decode(&ev(WMI_TLV_READY_EVENTID, g::EV_READY_SAMPLE)).unwrap(), Event::Ready { mac: MAC, status: 0 });
        assert_eq!(decode(&ev(WMI_TLV_MGMT_RX_EVENTID, g::EV_MGMT_RX_SAMPLE)).unwrap(),
            Event::MgmtRx { channel: 6, snr: 40, status: 0, frame: &[0x80, 0, 0, 0, 0xff, 0xff] });
        assert_eq!(decode(&ev(WMI_TLV_SCAN_EVENTID, g::EV_SCAN_DONE_SAMPLE)).unwrap(), Event::Scan { kind: SCAN_EVENT_COMPLETED, reason: 0, freq: 2412, vdev: 0 });
        assert_eq!(decode(&ev(WMI_TLV_VDEV_START_RESP_EVENTID, g::EV_VDEV_START_SAMPLE)).unwrap(), Event::VdevStart { vdev: 0, status: 0 });
        assert_eq!(decode(&ev(0x1234, &[])).unwrap(), Event::Other(0x1234));
    }

    #[test]
    fn malformed_events_are_rejected() {
        let mut bad = g::EV_SCAN_DONE_SAMPLE.to_vec();
        bad[0] = 8; // struct de 24 bytes anunciada com 8
        assert_eq!(decode(&ev(WMI_TLV_SCAN_EVENTID, &bad)), Err(WmiError::Malformed));
        assert_eq!(decode(&ev(WMI_TLV_SCAN_EVENTID, &g::EV_SCAN_DONE_SAMPLE[..10])), Err(WmiError::Malformed));
        let mut abi = g::EV_SVC_RDY_SAMPLE.to_vec();
        abi[4 + 12] ^= 1;
        assert_eq!(service_ready(&abi), Err(WmiError::Abi));
        assert!(matches!(decode(&ev(WMI_TLV_READY_EVENTID, &[])), Err(WmiError::Missing(_))));
        assert_eq!(decode(&[1, 0]), Err(WmiError::Malformed));
    }
}
