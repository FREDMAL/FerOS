//! Quadros IEEE 802.11 que o driver monta e interpreta (o mac80211 faz isso no Linux): beacons/probe responses da varredura,
//! autenticacao aberta, pedido/resposta de associacao, deautenticacao, e a conversao Ethernet <-> "native wifi" (formato que o
//! firmware do QCA6174 usa no caminho de dados: cabecalho 802.11 de 3 enderecos SEM QoS + LLC/SNAP).
use alloc::{string::String, vec::Vec};

pub const FC_MGMT_ASSOC_REQ: u16 = 0x0000;
pub const FC_MGMT_ASSOC_RESP: u16 = 0x0010;
pub const FC_MGMT_REASSOC_RESP: u16 = 0x0030;
pub const FC_MGMT_PROBE_REQ: u16 = 0x0040;
pub const FC_MGMT_PROBE_RESP: u16 = 0x0050;
pub const FC_MGMT_BEACON: u16 = 0x0080;
pub const FC_MGMT_DISASSOC: u16 = 0x00A0;
pub const FC_MGMT_AUTH: u16 = 0x00B0;
pub const FC_MGMT_DEAUTH: u16 = 0x00C0;
pub const FC_TYPE_DATA: u16 = 0x0008;
pub const FC_TO_DS: u16 = 0x0100;
pub const FC_FROM_DS: u16 = 0x0200;
pub const FC_PROTECTED: u16 = 0x4000;
pub const CAP_ESS: u16 = 1 << 0;
pub const CAP_PRIVACY: u16 = 1 << 4;
pub const CAP_SHORT_PREAMBLE: u16 = 1 << 5;
pub const CAP_SHORT_SLOT: u16 = 1 << 10;
pub const EID_SSID: u8 = 0;
pub const EID_RATES: u8 = 1;
pub const EID_DS: u8 = 3;
pub const EID_HT_CAP: u8 = 45;
pub const EID_RSN: u8 = 48;
pub const EID_EXT_RATES: u8 = 50;
pub const EID_HT_OP: u8 = 61;
pub const EID_VENDOR: u8 = 221;
pub const ETH_P_EAPOL: u16 = 0x888E;
/// Selos de cifra/AKM do RSN (00-0F-AC:x).
pub const OUI_IEEE: [u8; 3] = [0x00, 0x0F, 0xAC];
pub const SUITE_TKIP: u8 = 2;
pub const SUITE_CCMP: u8 = 4;
pub const AKM_PSK: u8 = 2;
pub const AKM_PSK_SHA256: u8 = 6;
pub const AKM_SAE: u8 = 8;
/// Nosso HT: SM power save desligado (bits 2-3 = 11) + GI curto em 20 MHz; A-MPDU de 64 KiB com espacamento de 8 us
/// (`ath10k_get_ht_cap`: `IEEE80211_HT_MAX_AMPDU_64K`, `IEEE80211_HT_MPDU_DENSITY_8`); MCS 0..15 (2 cadeias).
pub const OUR_HT_CAP_INFO: u16 = 0x000C | 0x0020;
pub const OUR_AMPDU_PARAM: u8 = 3 | (6 << 2);

pub fn fc(f: &[u8]) -> u16 { if f.len() < 2 { 0 } else { u16::from_le_bytes([f[0], f[1]]) } }
fn mac(f: &[u8], o: usize) -> [u8; 6] { let mut m = [0u8; 6]; if let Some(s) = f.get(o..o + 6) { m.copy_from_slice(s); } m }
pub fn addr1(f: &[u8]) -> [u8; 6] { mac(f, 4) }
pub fn addr2(f: &[u8]) -> [u8; 6] { mac(f, 10) }
pub fn addr3(f: &[u8]) -> [u8; 6] { mac(f, 16) }
/// Tipo+subtipo (mascara 0x00FC).
pub fn stype(f: &[u8]) -> u16 { fc(f) & 0x00FC }

/// Tamanho do cabecalho (`ieee80211_hdrlen`): 24, +6 com 4 enderecos, +2 com QoS, +4 com HT control (ordem + QoS).
pub fn hdrlen(fc: u16) -> usize {
    if fc & 0x000C != FC_TYPE_DATA { return 24; }
    let mut n = 24;
    if fc & (FC_TO_DS | FC_FROM_DS) == FC_TO_DS | FC_FROM_DS { n += 6; }
    if fc & 0x0080 != 0 { n += 2; if fc & 0x8000 != 0 { n += 4; } }
    n
}

/// Elementos de informacao: `(id, dados)`.
pub fn ies(mut b: &[u8]) -> Vec<(u8, &[u8])> {
    let mut v = Vec::new();
    while b.len() >= 2 {
        let (id, n) = (b[0], b[1] as usize);
        let Some(d) = b.get(2..2 + n) else { break };
        v.push((id, d));
        b = &b[2 + n..];
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    /// WPA2-Pessoal (PSK) com par CCMP. `group_tkip` = rede mista WPA/WPA2 (chave de grupo TKIP).
    Wpa2Psk { group_tkip: bool },
    /// Algo que este driver nao sabe conectar (WEP, WPA1 so-TKIP, WPA3 so-SAE, Empresarial 802.1X).
    Unsupported(&'static str),
}

/// RSN IE (id 48): versao, cifra de grupo, cifras de par, AKMs.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Rsn { pub group: u8, pub pairwise: Vec<u8>, pub akms: Vec<u8>, pub caps: u16 }
pub fn parse_rsn(d: &[u8]) -> Option<Rsn> {
    if d.len() < 8 || u16::from_le_bytes([d[0], d[1]]) != 1 { return None; }
    let suite = |o: usize| -> Option<u8> { let s = d.get(o..o + 4)?; Some(if s[..3] == OUI_IEEE { s[3] } else { 0xFF }) };
    let group = if d[2..5] == OUI_IEEE { d[5] } else { 0xFF };
    let mut o = 6;
    let list = |o: &mut usize| -> Option<Vec<u8>> {
        let n = u16::from_le_bytes([*d.get(*o)?, *d.get(*o + 1)?]) as usize;
        *o += 2;
        let mut v = Vec::new();
        for _ in 0..n { v.push(suite(*o)?); *o += 4; }
        Some(v)
    };
    let pairwise = list(&mut o).unwrap_or_default();
    let akms = list(&mut o).unwrap_or_default();
    let caps = d.get(o..o + 2).map_or(0, |c| u16::from_le_bytes([c[0], c[1]]));
    Some(Rsn { group, pairwise, akms, caps })
}

/// Uma rede achada na varredura.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bss {
    pub bssid: [u8; 6],
    pub ssid: Vec<u8>,
    pub channel: u8,
    pub freq: u16,
    pub rssi: i32,
    pub capability: u16,
    pub beacon_int: u16,
    pub rates: Vec<u8>,
    pub security: Security,
    pub rsn: Option<Rsn>,
    /// HT capabilities (cap info, parametros A-MPDU, mascara MCS de recepcao) se o AP anuncia 802.11n.
    pub ht: Option<(u16, u8, [u8; 2])>,
    pub wmm: bool,
}
impl Bss {
    pub fn ssid_text(&self) -> String { String::from_utf8_lossy(&self.ssid).into_owned() }
    /// Associar em HT20 (precisa de WMM/QoS: uma estacao HT e sempre QoS).
    pub fn use_ht(&self) -> bool { self.ht.is_some() && self.wmm }
}

pub fn freq_of_channel(ch: u8) -> u16 {
    match ch { 1..=13 => 2407 + 5 * ch as u16, 14 => 2484, 36..=177 => 5000 + 5 * ch as u16, _ => 0 }
}
pub fn channel_of_freq(f: u16) -> u8 {
    match f { 2412..=2472 => ((f - 2407) / 5) as u8, 2484 => 14, 5180..=5885 => ((f - 5000) / 5) as u8, _ => 0 }
}

fn classify(cap: u16, rsn: &Option<Rsn>, wpa1: bool) -> Security {
    if let Some(r) = rsn {
        if r.akms.iter().any(|a| *a == AKM_PSK || *a == AKM_PSK_SHA256) {
            if !r.pairwise.contains(&SUITE_CCMP) { return Security::Unsupported("WPA2 sem CCMP"); }
            return match r.group { SUITE_CCMP => Security::Wpa2Psk { group_tkip: false }, SUITE_TKIP => Security::Wpa2Psk { group_tkip: true }, _ => Security::Unsupported("cifra de grupo desconhecida") };
        }
        if r.akms.contains(&AKM_SAE) { return Security::Unsupported("WPA3 (SAE)"); }
        return Security::Unsupported("WPA2-Empresarial");
    }
    if wpa1 { return Security::Unsupported("WPA (TKIP)"); }
    if cap & CAP_PRIVACY != 0 { return Security::Unsupported("WEP"); }
    Security::Open
}

/// Interpreta um beacon/probe response recebido (`frame` completo, a partir do cabecalho). `chan` = canal do evento do firmware.
pub fn parse_bss(frame: &[u8], chan: u32, rssi: i32) -> Option<Bss> {
    let t = stype(frame);
    if (t != FC_MGMT_BEACON && t != FC_MGMT_PROBE_RESP) || frame.len() < 36 { return None; }
    let beacon_int = u16::from_le_bytes([frame[32], frame[33]]);
    let capability = u16::from_le_bytes([frame[34], frame[35]]);
    let (mut ssid, mut rates, mut channel, mut rsn, mut wpa1, mut ht, mut wmm) = (None, Vec::new(), 0u8, None, false, None, false);
    for (id, d) in ies(&frame[36..]) {
        match id {
            EID_SSID => if ssid.is_none() { ssid = Some(d.to_vec()); },
            EID_RATES | EID_EXT_RATES => rates.extend_from_slice(d),
            EID_DS => channel = d.first().copied().unwrap_or(0),
            EID_RSN => rsn = parse_rsn(d),
            EID_HT_CAP if d.len() >= 26 => ht = Some((u16::from_le_bytes([d[0], d[1]]), d[2], [d[3], d[4]])),
            EID_VENDOR if d.len() >= 4 && d[..3] == [0x00, 0x50, 0xF2] => match d[3] { 1 => wpa1 = true, 2 => wmm = true, _ => {} },
            _ => {}
        }
    }
    if channel == 0 { channel = chan as u8; }
    let security = classify(capability, &rsn, wpa1);
    Some(Bss { bssid: addr3(frame), ssid: ssid?, channel, freq: freq_of_channel(channel), rssi, capability, beacon_int, rates, security, rsn, ht, wmm })
}

fn mgmt_hdr(v: &mut Vec<u8>, stype: u16, da: &[u8; 6], sa: &[u8; 6], bssid: &[u8; 6]) {
    v.extend_from_slice(&stype.to_le_bytes());
    v.extend_from_slice(&[0, 0]); // duracao: o firmware preenche
    v.extend_from_slice(da);
    v.extend_from_slice(sa);
    v.extend_from_slice(bssid);
    v.extend_from_slice(&[0, 0]); // sequencia: o firmware preenche
}

/// Autenticacao "Open System", passo 1.
pub fn auth_open(bssid: &[u8; 6], me: &[u8; 6]) -> Vec<u8> {
    let mut v = Vec::with_capacity(30);
    mgmt_hdr(&mut v, FC_MGMT_AUTH, bssid, me, bssid);
    v.extend_from_slice(&[0, 0, 1, 0, 0, 0]); // algoritmo 0, sequencia 1, status 0
    v
}

/// `(algoritmo, sequencia, status)` de uma resposta de autenticacao.
pub fn parse_auth(f: &[u8]) -> Option<(u16, u16, u16)> {
    if stype(f) != FC_MGMT_AUTH || f.len() < 30 { return None; }
    let w = |o: usize| u16::from_le_bytes([f[o], f[o + 1]]);
    Some((w(24), w(26), w(28)))
}

/// RSN IE que mandamos: versao 1, grupo do AP, par CCMP, AKM PSK, capacidades 0 (sem PMF).
pub fn our_rsn_ie(group: u8) -> Vec<u8> {
    let mut v = alloc::vec![EID_RSN, 20, 1, 0];
    v.extend_from_slice(&OUI_IEEE); v.push(group);
    v.extend_from_slice(&[1, 0]); v.extend_from_slice(&OUI_IEEE); v.push(SUITE_CCMP);
    v.extend_from_slice(&[1, 0]); v.extend_from_slice(&OUI_IEEE); v.push(AKM_PSK);
    v.extend_from_slice(&[0, 0]);
    v
}

/// Taxas basicas da banda que oferecemos (unidades de 500 kb/s).
pub fn our_rates(freq: u16) -> &'static [u8] {
    if freq < 3000 { &[2, 4, 11, 22, 12, 18, 24, 36, 48, 72, 96, 108] } else { &[12, 18, 24, 36, 48, 72, 96, 108] }
}

/// Elementos da Probe Request da varredura (taxas da banda de 2,4 GHz + estendidas; o firmware poe o SSID).
/// Probe request DIRIGIDO ao AP em que estamos (endereco e SSID dele): o "ainda esta ai?" do monitor de conexao
/// (`ieee80211_mgd_probe_ap` do mac80211 depois de uma perda de beacons).
pub fn probe_req(bssid: &[u8; 6], me: &[u8; 6], ssid: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(64);
    mgmt_hdr(&mut v, FC_MGMT_PROBE_REQ, bssid, me, bssid);
    v.push(0);
    v.push(ssid.len().min(32) as u8);
    v.extend_from_slice(&ssid[..ssid.len().min(32)]);
    v.extend_from_slice(&probe_ies());
    v
}

pub fn probe_ies() -> Vec<u8> {
    let r = our_rates(2412);
    let mut v = alloc::vec![EID_RATES, 8];
    v.extend_from_slice(&r[..8]);
    v.push(EID_EXT_RATES); v.push(4); v.extend_from_slice(&r[8..]);
    v
}

fn ht_cap_ie() -> Vec<u8> {
    let mut v = alloc::vec![EID_HT_CAP, 26];
    v.extend_from_slice(&OUR_HT_CAP_INFO.to_le_bytes());
    v.push(OUR_AMPDU_PARAM);
    let mut mcs = [0u8; 16];
    mcs[0] = 0xFF; mcs[1] = 0xFF; mcs[12] = 0x01; // MCS 0..15, "Tx MCS set defined"
    v.extend_from_slice(&mcs);
    v.extend_from_slice(&[0; 2 + 4 + 1]); // ext cap, TxBF, ASEL
    v
}

/// IE WMM "information element" (OUI 00:50:F2 tipo 2 subtipo 0, versao 1, QoS info 0).
fn wmm_ie() -> [u8; 9] { [EID_VENDOR, 7, 0x00, 0x50, 0xF2, 0x02, 0x00, 0x01, 0x00] }

/// Pedido de associacao para `bss` (RSN so se for WPA2; HT + WMM se o AP tem os dois).
pub fn assoc_req(bss: &Bss, me: &[u8; 6]) -> Vec<u8> {
    let mut v = Vec::with_capacity(128);
    mgmt_hdr(&mut v, FC_MGMT_ASSOC_REQ, &bss.bssid, me, &bss.bssid);
    let mut cap = CAP_ESS | (bss.capability & CAP_PRIVACY) | CAP_SHORT_PREAMBLE;
    if bss.freq < 3000 { cap |= CAP_SHORT_SLOT; }
    v.extend_from_slice(&cap.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes()); // intervalo de escuta (o ath10k usa 1)
    v.push(EID_SSID); v.push(bss.ssid.len() as u8); v.extend_from_slice(&bss.ssid);
    let r = our_rates(bss.freq);
    let n = r.len().min(8);
    v.push(EID_RATES); v.push(n as u8); v.extend_from_slice(&r[..n]);
    if r.len() > 8 { v.push(EID_EXT_RATES); v.push((r.len() - 8) as u8); v.extend_from_slice(&r[8..]); }
    if let Security::Wpa2Psk { group_tkip } = bss.security { v.extend_from_slice(&our_rsn_ie(if group_tkip { SUITE_TKIP } else { SUITE_CCMP })); }
    if bss.use_ht() { v.extend_from_slice(&ht_cap_ie()); }
    if bss.wmm { v.extend_from_slice(&wmm_ie()); }
    v
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssocResp { pub status: u16, pub aid: u16, pub capability: u16, pub rates: Vec<u8>, pub ht: Option<(u16, u8, [u8; 2])>, pub wmm: bool }
pub fn parse_assoc_resp(f: &[u8]) -> Option<AssocResp> {
    let t = stype(f);
    if (t != FC_MGMT_ASSOC_RESP && t != FC_MGMT_REASSOC_RESP) || f.len() < 30 { return None; }
    let w = |o: usize| u16::from_le_bytes([f[o], f[o + 1]]);
    let (mut rates, mut ht, mut wmm) = (Vec::new(), None, false);
    for (id, d) in ies(&f[30..]) {
        match id {
            EID_RATES | EID_EXT_RATES => rates.extend_from_slice(d),
            EID_HT_CAP if d.len() >= 26 => ht = Some((u16::from_le_bytes([d[0], d[1]]), d[2], [d[3], d[4]])),
            EID_VENDOR if d.len() >= 4 && d[..4] == [0x00, 0x50, 0xF2, 0x02] => wmm = true,
            _ => {}
        }
    }
    Some(AssocResp { capability: w(24), status: w(26), aid: w(28) & 0x3FFF, rates, ht, wmm })
}

/// Codigo de motivo de um deauth/disassoc vindo do AP.
pub fn parse_deauth(f: &[u8]) -> Option<u16> {
    let t = stype(f);
    if (t != FC_MGMT_DEAUTH && t != FC_MGMT_DISASSOC) || f.len() < 26 { return None; }
    Some(u16::from_le_bytes([f[24], f[25]]))
}
pub fn deauth(bssid: &[u8; 6], me: &[u8; 6], reason: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(26);
    mgmt_hdr(&mut v, FC_MGMT_DEAUTH, bssid, me, bssid);
    v.extend_from_slice(&reason.to_le_bytes());
    v
}

/// Taxas legadas para o `PEER_ASSOC` (`ath10k_peer_assoc_h_rates`): so as que existem na banda, em 500 kb/s, bit 7 = CCK.
pub fn legacy_rates_for_peer(ap_rates: &[u8], freq: u16) -> Vec<u8> {
    let band = our_rates(freq);
    let mut v = Vec::new();
    for r in band {
        if ap_rates.iter().any(|a| a & 0x7F == *r) {
            let cck = matches!(r, 2 | 4 | 11 | 22);
            v.push(r | if cck { 0x80 } else { 0 });
        }
    }
    v
}

// ───────────── caminho de dados ─────────────

const RFC1042: [u8; 6] = [0xAA, 0xAA, 0x03, 0x00, 0x00, 0x00];
const BRIDGE_TUNNEL: [u8; 6] = [0xAA, 0xAA, 0x03, 0x00, 0x00, 0xF8];

/// Ethernet (destino, origem, tipo, carga) -> native wifi para o AP (ToDS): addr1 = BSSID, addr2 = nos, addr3 = destino.
pub fn eth_to_nwifi(eth: &[u8], bssid: &[u8; 6]) -> Option<Vec<u8>> {
    if eth.len() < 14 { return None; }
    let mut v = Vec::with_capacity(eth.len() + 24 + 8 - 14);
    v.extend_from_slice(&(FC_TYPE_DATA | FC_TO_DS).to_le_bytes());
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(bssid);
    v.extend_from_slice(&eth[6..12]);
    v.extend_from_slice(&eth[0..6]);
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(&RFC1042);
    v.extend_from_slice(&eth[12..]);
    Some(v)
}

/// Native wifi recebido do AP (FromDS: addr1 = destino, addr3 = origem) -> quadro Ethernet. `None` = nao e dado (null func) ou sem LLC.
pub fn nwifi_to_eth(f: &[u8]) -> Option<Vec<u8>> {
    let c = fc(f);
    if c & 0x000C != FC_TYPE_DATA || c & 0x0040 != 0 { return None; } // tipo dado, sem "no data" (null/QoS null)
    // `ath10k_htt_rx_nwifi_hdrlen`: este firmware nao tem NO_NWIFI_DECAP_4ADDR_PADDING, entao o cabecalho vem arredondado a 4
    let h = (hdrlen(c) + 3) & !3;
    let body = f.get(h..)?;
    if body.len() < 8 || (body[..6] != RFC1042 && body[..6] != BRIDGE_TUNNEL) { return None; }
    let (da, sa) = match c & (FC_TO_DS | FC_FROM_DS) { FC_FROM_DS => (addr1(f), addr3(f)), 0 => (addr1(f), addr2(f)), _ => return None };
    let mut v = Vec::with_capacity(12 + body.len() - 6);
    v.extend_from_slice(&da);
    v.extend_from_slice(&sa);
    v.extend_from_slice(&body[6..]);
    Some(v)
}

/// Native wifi com ToDS (como o AP recebe da estacao): destino = addr3, origem = addr2. Usado pelo simulador dos testes.
pub fn nwifi_to_eth_tods(f: &[u8]) -> Option<Vec<u8>> {
    let c = fc(f);
    if c & 0x000C != FC_TYPE_DATA || c & (FC_TO_DS | FC_FROM_DS) != FC_TO_DS { return None; }
    let body = f.get(hdrlen(c)..)?;
    if body.len() < 8 || body[..6] != RFC1042 { return None; }
    let mut v = addr3(f).to_vec();
    v.extend_from_slice(&addr2(f));
    v.extend_from_slice(&body[6..]);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    const AP: [u8; 6] = [0xa0, 0xb1, 0xc2, 0xd3, 0xe4, 0xf5];
    const ME: [u8; 6] = [0x00, 0x0e, 0x8e, 0x12, 0x34, 0x56];

    pub fn beacon(ssid: &[u8], chan: u8, extra: &[u8], privacy: bool) -> Vec<u8> {
        let mut f = Vec::new();
        mgmt_hdr(&mut f, FC_MGMT_BEACON, &[0xFF; 6], &AP, &AP);
        f.extend_from_slice(&[0; 8]);
        f.extend_from_slice(&100u16.to_le_bytes());
        f.extend_from_slice(&(CAP_ESS | if privacy { CAP_PRIVACY } else { 0 }).to_le_bytes());
        f.push(0); f.push(ssid.len() as u8); f.extend_from_slice(ssid);
        f.extend_from_slice(&[1, 8, 0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36]);
        f.extend_from_slice(&[3, 1, chan]);
        f.extend_from_slice(extra);
        f
    }

    #[test]
    fn classifies_networks_from_real_looking_beacons() {
        let open = parse_bss(&beacon(b"Cafe", 6, &[], false), 6, -50).unwrap();
        assert_eq!((open.ssid_text().as_str(), open.channel, open.freq, open.security), ("Cafe", 6, 2437, Security::Open));
        // RSN do hostapd para WPA2-PSK/CCMP: 30 14 01 00 000fac04 0100 000fac04 0100 000fac02 0000
        let rsn = [48, 20, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 2, 0, 0];
        let w = parse_bss(&beacon(b"Casa", 11, &rsn, true), 11, -60).unwrap();
        assert_eq!(w.security, Security::Wpa2Psk { group_tkip: false });
        assert_eq!(w.rsn.as_ref().unwrap().akms, [AKM_PSK]);
        let mut mixed = rsn; mixed[7] = SUITE_TKIP;
        assert_eq!(parse_bss(&beacon(b"M", 1, &mixed, true), 1, 0).unwrap().security, Security::Wpa2Psk { group_tkip: true });
        let mut sae = rsn; sae[19] = AKM_SAE;
        assert_eq!(parse_bss(&beacon(b"S", 1, &sae, true), 1, 0).unwrap().security, Security::Unsupported("WPA3 (SAE)"));
        let mut transition = alloc::vec![48, 24, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4, 2, 0, 0, 0x0f, 0xac, 8, 0, 0x0f, 0xac, 2, 0, 0];
        assert_eq!(parse_bss(&beacon(b"T", 1, &transition, true), 1, 0).unwrap().security, Security::Wpa2Psk { group_tkip: false }, "WPA2/WPA3 de transicao: entra por PSK");
        transition.truncate(4);
        assert_eq!(parse_bss(&beacon(b"W", 1, &[], true), 1, 0).unwrap().security, Security::Unsupported("WEP"));
        assert!(parse_bss(&auth_open(&AP, &ME), 1, 0).is_none());
    }

    #[test]
    fn auth_and_assoc_frames() {
        let a = auth_open(&AP, &ME);
        assert_eq!(a.len(), 30);
        assert_eq!(&a[..2], &[0xB0, 0]);
        assert_eq!(addr1(&a), AP);
        assert_eq!(parse_auth(&a), Some((0, 1, 0)));
        let rsn = [48, 20, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 2, 0, 0];
        let ht = { let mut h = alloc::vec![45, 26, 0xad, 0x01, 0x17, 0xff, 0xff]; h.resize(28, 0); h };
        let wmm = [221, 7, 0, 0x50, 0xf2, 2, 0, 1, 0];
        let mut extra = rsn.to_vec(); extra.extend_from_slice(&ht); extra.extend_from_slice(&wmm);
        let bss = parse_bss(&beacon(b"Casa", 6, &extra, true), 6, -40).unwrap();
        assert!(bss.use_ht());
        assert_eq!(bss.ht, Some((0x01ad, 0x17, [0xff, 0xff])));
        let req = assoc_req(&bss, &ME);
        let e = ies(&req[28..]);
        assert_eq!(e[0], (EID_SSID, &b"Casa"[..]));
        assert_eq!(e.iter().find(|x| x.0 == EID_RSN).unwrap().1, &our_rsn_ie(SUITE_CCMP)[2..]);
        assert_eq!(&our_rsn_ie(SUITE_CCMP)[..], &rsn[..], "o nosso RSN e o mesmo do hostapd");
        assert!(e.iter().any(|x| x.0 == EID_HT_CAP && x.1.len() == 26));
        assert!(e.iter().any(|x| x.0 == EID_VENDOR && x.1[..4] == [0, 0x50, 0xf2, 2]));
        let cap = u16::from_le_bytes([req[24], req[25]]);
        assert!(cap & CAP_PRIVACY != 0 && cap & CAP_ESS != 0);
        // resposta: status 0, AID 0xC005 -> 5
        let mut r = Vec::new();
        mgmt_hdr(&mut r, FC_MGMT_ASSOC_RESP, &ME, &AP, &AP);
        r.extend_from_slice(&[0x31, 0x04, 0, 0, 0x05, 0xC0, 1, 2, 0x82, 0x84]);
        let ar = parse_assoc_resp(&r).unwrap();
        assert_eq!((ar.status, ar.aid, ar.rates.as_slice()), (0, 5, &[0x82u8, 0x84][..]));
        assert_eq!(parse_deauth(&deauth(&AP, &ME, 3)), Some(3));
    }

    #[test]
    fn peer_rates_follow_ath10k() {
        assert_eq!(legacy_rates_for_peer(&[0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36, 48, 72, 96, 108], 2437), [0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36, 48, 72, 96, 108]);
        assert_eq!(legacy_rates_for_peer(&[0x8c, 0x12, 0x98, 0x24, 0xb0, 0x48, 0x60, 0x6c], 5180), [12, 18, 24, 36, 48, 72, 96, 108]);
        assert_eq!(legacy_rates_for_peer(&[0x82, 0x84], 5180), [0u8; 0], "CCK nao existe em 5 GHz");
    }

    #[test]
    fn ethernet_native_wifi_round_trip() {
        let mut eth = Vec::new();
        eth.extend_from_slice(&[0xff; 6]); eth.extend_from_slice(&ME); eth.extend_from_slice(&[0x08, 0x06]); eth.extend_from_slice(b"arp!");
        let n = eth_to_nwifi(&eth, &AP).unwrap();
        assert_eq!(fc(&n), FC_TYPE_DATA | FC_TO_DS);
        assert_eq!((addr1(&n), addr2(&n), addr3(&n)), (AP, ME, [0xff; 6]));
        assert_eq!(&n[24..32], &[0xAA, 0xAA, 3, 0, 0, 0, 8, 6]);
        // de volta, como viria do AP (FromDS)
        let mut r = n.clone();
        r[0..2].copy_from_slice(&(FC_TYPE_DATA | FC_FROM_DS).to_le_bytes());
        r[4..10].copy_from_slice(&ME); r[10..16].copy_from_slice(&AP); r[16..22].copy_from_slice(&[0x11; 6]);
        let e = nwifi_to_eth(&r).unwrap();
        assert_eq!(&e[..6], &ME); assert_eq!(&e[6..12], &[0x11; 6]); assert_eq!(&e[12..], &[0x08, 0x06, b'a', b'r', b'p', b'!']);
        // QoS data (hdr 26) e null func
        let mut q = alloc::vec![0x88, 0x02]; q.extend_from_slice(&[0; 22]); q.extend_from_slice(&[0, 0, 0, 0]); q.extend_from_slice(&RFC1042); q.extend_from_slice(&[0x88, 0x8e, 1]);
        assert_eq!(&nwifi_to_eth(&q).unwrap()[12..], &[0x88, 0x8e, 1]);
        assert_eq!(nwifi_to_eth(&[0x48, 0x02, 0, 0]), None, "null func");
        assert_eq!(hdrlen(0x0388), 32, "4 enderecos + QoS");
    }
}
