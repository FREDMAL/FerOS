//! Simulador do QCA6174 + firmware + ponto de acesso, SO PARA TESTES no host. Ele implementa `Hw` com um arquivo de registradores
//! e uma arena de DMA de verdade (um `Vec`), e roda os copy engines como o hardware: le os descritores que o driver escreveu na
//! arena, entrega as mensagens a um "firmware" de mentira e devolve as respostas escrevendo nos buffers que o driver postou.
//! Assim o MESMO codigo que roda no Surface Go (aneis, BMI, HTC, WMI, HTT, 802.11, WPA2) e exercitado de ponta a ponta.
//! O "AP" usa as funcoes de autenticador escritas aqui (PTK/MIC/key wrap), e as primitivas foram conferidas contra Python.
#![cfg(test)]
use crate::crypto::{aes_wrap, wpa_psk};
use crate::htt;
use crate::hw::*;
use crate::ieee80211 as w;
use crate::wmi_ids::*;
use crate::wpa;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::{string::String, vec::Vec};
use std::println;

pub const PHYS: u32 = 0x2000_0000;
pub const MAC: [u8; 6] = [0x00, 0x0e, 0x8e, 0x12, 0x34, 0x56];

#[derive(Clone, Debug)]
pub struct Ap {
    pub ssid: Vec<u8>,
    pub bssid: [u8; 6],
    pub channel: u8,
    pub pass: Option<Vec<u8>>,
    pub snr: u32,
}

#[derive(Default, Debug)]
pub struct ApState {
    pub joined: Option<usize>,
    pub anonce: [u8; 32],
    pub ptk: Option<[u8; 48]>,
    pub handshake_done: bool,
    pub replay: u64,
    pub eapol_unencrypted: u32,
    pub eapol_encrypted: u32,
    pub data_rx: Vec<(Vec<u8>, bool)>,
}

pub struct Sim {
    regs: BTreeMap<usize, u32>,
    pub arena: Vec<u8>,
    pub now: u64,
    tmem: BTreeMap<u32, u8>,
    src_hw: [u32; 8],
    dst_hw: [u32; 8],
    out: VecDeque<(usize, Vec<u8>)>,
    running: bool,
    pub fw_bytes: usize,
    // estado do firmware
    pub vdevs: Vec<u32>,
    pub peers: Vec<[u8; 6]>,
    pub keys: Vec<(u32, u32, u32, Vec<u8>)>,
    pub authorized: bool,
    pub peer_assoc_flags: u32,
    pub chan_list: usize,
    rx_ring: Option<(u32, u32, u32)>,
    fw_rd: u32,
    scan_queue: VecDeque<Vec<u8>>,
    pub aps: Vec<Ap>,
    pub ap: ApState,
    pub wmi_log: Vec<u32>,
    pub log: Vec<String>,
    pub drop_auth: bool,
    /// Segura a 4/4 do WPA2 (sem confirmar nem mandar ao AP) ate a PTK ser instalada, como o firmware real pareceu fazer.
    pub hold_m4_until_ptk: bool,
    held: Vec<(u16, Vec<u8>, bool)>,
    /// O AP sumiu do ar (fora de alcance/desligado): nada chega a ele e nenhum envio e confirmado (NO_ACK).
    pub ap_gone: bool,
    /// Probe requests dirigidos recebidos pelo AP.
    pub probes_rx: u32,
}

fn le32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn le16(b: &[u8], o: usize) -> u16 { u16::from_le_bytes(b[o..o + 2].try_into().unwrap()) }
fn tlv(v: &mut Vec<u8>, tag: u32, body: &[u8]) { v.extend_from_slice(&(body.len() as u16).to_le_bytes()); v.extend_from_slice(&(tag as u16).to_le_bytes()); v.extend_from_slice(body); }
fn u32s(xs: &[u32]) -> Vec<u8> { xs.iter().flat_map(|x| x.to_le_bytes()).collect() }

impl Sim {
    pub fn new(aps: Vec<Ap>) -> Sim {
        let mut s = Sim {
            regs: BTreeMap::new(), arena: alloc::vec![0; 4 << 20], now: 1000, tmem: BTreeMap::new(), src_hw: [0; 8], dst_hw: [0; 8], out: VecDeque::new(),
            running: false, fw_bytes: 0, vdevs: Vec::new(), peers: Vec::new(), keys: Vec::new(), authorized: false, peer_assoc_flags: 0,
            chan_list: 0, rx_ring: None, fw_rd: 0, scan_queue: VecDeque::new(), aps, ap: ApState::default(), wmi_log: Vec::new(), log: Vec::new(), drop_auth: false, hold_m4_until_ptk: true, held: Vec::new(), ap_gone: false, probes_rx: 0,
        };
        // area "host interest": pcie_state em 0x401000 -> pipe_cfg 0x402000, svc_map 0x403000, config_flags = 1
        s.tw32(hi(HI_INTERCONNECT_STATE), 0x0040_1000);
        s.tw32(0x0040_1000 + PCIE_STATE_PIPE_CFG, 0x0040_2000);
        s.tw32(0x0040_1000 + PCIE_STATE_SVC_MAP, 0x0040_3000);
        s.tw32(0x0040_1000 + PCIE_STATE_CONFIG_FLAGS, PCIE_CONFIG_FLAG_ENABLE_L1);
        s.tw32(hi(HI_BOARD_DATA), 0x0042_0000);
        s
    }
    fn tw32(&mut self, a: u32, v: u32) { for (i, b) in v.to_le_bytes().iter().enumerate() { self.tmem.insert(a + i as u32, *b); } }
    pub fn tr32(&self, a: u32) -> u32 { u32::from_le_bytes([0, 1, 2, 3].map(|i| *self.tmem.get(&(a + i)).unwrap_or(&0))) }
    fn reg(&self, o: usize) -> u32 { *self.regs.get(&o).unwrap_or(&0) }
    fn a(&self, paddr: u32) -> usize { (paddr - PHYS) as usize }
    fn in_arena(&self, paddr: u32) -> bool { paddr >= PHYS && ((paddr - PHYS) as usize) < self.arena.len() }
    /// Endereco do espaco do CE -> endereco do alvo (inverso de `targ_cpu_to_ce_addr` com CORE_CTRL = 0).
    fn ce_to_target(ce: u32) -> u32 { if ce & 0x10_0000 != 0 { 0x40_0000 | (ce & 0xF_FFFF) } else { ce } }

    // ───────────── copy engines ─────────────
    fn process_src(&mut self, ce: usize) {
        let b = ce_base(ce);
        let (ring, n, wr) = (self.a(self.reg(b + CE_SR_BA)), self.reg(b + CE_SR_SIZE), self.reg(b + CE_SR_WR_INDEX));
        while n > 0 && self.src_hw[ce] != wr {
            let d = ring + self.src_hw[ce] as usize * 8;
            let (addr, nbytes) = (le32(&self.arena, d), le16(&self.arena, d + 4) as usize);
            self.src_hw[ce] = (self.src_hw[ce] + 1) % n;
            if ce == DIAG_CE { self.diag(addr, nbytes); continue; }
            let data = self.arena[self.a(addr)..self.a(addr) + nbytes].to_vec();
            if !self.running && ce == 0 { self.bmi(&data); } else { self.htc_in(ce, &data); }
        }
        self.deliver();
    }
    fn dst_slot(&mut self, ce: usize) -> Option<usize> {
        let b = ce_base(ce);
        let (n, posted) = (self.reg(b + CE_DR_SIZE), self.reg(b + CE_DST_WR_INDEX));
        if n == 0 || self.dst_hw[ce] == posted { return None; }
        let d = self.a(self.reg(b + CE_DR_BA)) + self.dst_hw[ce] as usize * 8;
        self.dst_hw[ce] = (self.dst_hw[ce] + 1) % n;
        Some(d)
    }
    fn diag(&mut self, src: u32, n: usize) {
        let d = self.dst_slot(DIAG_CE).expect("CE7 sem buffer de destino");
        let dst = le32(&self.arena, d);
        if self.in_arena(src) {
            let data = self.arena[self.a(src)..self.a(src) + n].to_vec();
            let t = Self::ce_to_target(dst);
            for (i, b) in data.iter().enumerate() { self.tmem.insert(t + i as u32, *b); }
        } else {
            let t = Self::ce_to_target(src);
            let o = self.a(dst);
            for i in 0..n { self.arena[o + i] = *self.tmem.get(&(t + i as u32)).unwrap_or(&0); }
        }
        self.arena[d + 4..d + 6].copy_from_slice(&(n as u16).to_le_bytes());
    }
    fn deliver(&mut self) {
        while let Some((ce, _)) = self.out.front() {
            let ce = *ce;
            let Some(d) = self.dst_slot(ce) else { break };
            let (_, m) = self.out.pop_front().unwrap();
            let o = self.a(le32(&self.arena, d));
            self.arena[o..o + m.len()].copy_from_slice(&m);
            self.arena[d + 4..d + 6].copy_from_slice(&(m.len() as u16).to_le_bytes());
        }
    }
    fn send(&mut self, ce: usize, eid: u8, payload: &[u8]) {
        let mut v = alloc::vec![eid, 0];
        v.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(payload);
        self.out.push_back((ce, v));
    }
    pub fn wmi_ev(&mut self, id: u32, body: &[u8]) { let mut m = id.to_le_bytes().to_vec(); m.extend_from_slice(body); self.send(2, 2, &m); }
    fn htt_ev(&mut self, m: &[u8]) { self.send(1, 1, m); }

    // ───────────── BMI ─────────────
    fn bmi(&mut self, c: &[u8]) {
        match le32(c, 0) {
            8 => self.out.push_back((1, u32s(&[12, 0x0503_0000, 2]))),
            2 => { let (a, n) = (le32(c, 4), le32(c, 8)); let v: Vec<u8> = (0..n).map(|i| *self.tmem.get(&(a + i)).unwrap_or(&0)).collect(); self.out.push_back((1, v)); }
            3 => { let (a, n) = (le32(c, 4), le32(c, 8) as usize); for i in 0..n { self.tmem.insert(a + i as u32, c[12 + i]); } }
            4 => self.out.push_back((1, u32s(&[0]))),
            13 => {}
            14 => self.fw_bytes += le32(c, 4) as usize,
            1 => {
                self.running = true;
                // HTC READY: 4 creditos de 1792 bytes (poucos de proposito: exercita o controle de fluxo do WMI)
                self.send(1, 0, &[1, 0, 4, 0, 0, 7, 3, 0]);
            }
            x => panic!("BMI desconhecido {}", x),
        }
    }

    // ───────────── HTC / WMI / HTT ─────────────
    fn htc_in(&mut self, ce: usize, m: &[u8]) {
        let (eid, len) = (m[0], le16(m, 2) as usize);
        let p = m[8..8 + len].to_vec();
        match (ce, eid) {
            (0, 0) => match le16(&p, 0) {
                2 => { let svc = le16(&p, 2); let e = if svc == SVC_HTT_DATA_MSG { 1 } else { 2 }; let mut r = alloc::vec![3, 0]; r.extend_from_slice(&svc.to_le_bytes()); r.extend_from_slice(&[0, e, 0, 6]); self.send(1, 0, &r); }
                5 => self.service_ready(),
                x => panic!("controle HTC {}", x),
            },
            (3, 2) => self.wmi_in(&p),
            (4, 1) => self.htt_in(m),
            _ => panic!("mensagem inesperada CE{} eid {}", ce, eid),
        }
    }

    fn credit(&mut self) {
        // devolve 1 credito por comando num trailer so de creditos no endpoint 0
        self.send(1, 0, &[]);
        let last = self.out.back_mut().unwrap();
        last.1[1] = 0x02; // FLAG_TRAILER_PRESENT
        last.1[2] = 8; last.1[4] = 8;
        last.1.extend_from_slice(&[1, 4, 0, 0, 2, 1, 0, 0]);
    }

    fn service_ready(&mut self) {
        let mut b = Vec::new();
        let mut ev = alloc::vec![0u8; 104];
        ev[0..4].copy_from_slice(&0x309u32.to_le_bytes());
        for (o, v) in [(4, crate::wmi::ABI_VER0), (8, crate::wmi::ABI_VER1), (12, crate::wmi::ABI_NS0), (16, crate::wmi::ABI_NS1), (36, 2), (40, 0x1ad), (72, 1)] { ev[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
        tlv(&mut b, WMI_TLV_TAG_STRUCT_SERVICE_READY_EVENT, &ev);
        tlv(&mut b, WMI_TLV_TAG_STRUCT_HAL_REG_CAPABILITIES, &[0x6c, 0, 0, 0].iter().copied().chain([0u8; 32]).collect::<Vec<u8>>());
        tlv(&mut b, WMI_TLV_TAG_ARRAY_UINT32, &[0u8; 16]);
        let mut reqs = Vec::new();
        tlv(&mut reqs, WMI_TLV_TAG_STRUCT_WLAN_HOST_MEM_REQ, &u32s(&[3, 256, crate::wmi::NUM_UNITS_IS_NUM_PEERS, 0]));
        tlv(&mut b, WMI_TLV_TAG_ARRAY_STRUCT, &reqs);
        self.wmi_ev(WMI_TLV_SERVICE_READY_EVENTID, &b);
    }

    fn mgmt_rx(&mut self, chan: u32, snr: u32, frame: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        tlv(&mut b, WMI_TLV_TAG_STRUCT_MGMT_RX_HDR, &u32s(&[chan, snr, 0, 0, frame.len() as u32, 0, 0, 0, 0, 0]));
        let mut f = frame.to_vec(); while f.len() % 4 != 0 { f.push(0); }
        tlv(&mut b, WMI_TLV_TAG_ARRAY_BYTE, &f);
        let mut m = WMI_TLV_MGMT_RX_EVENTID.to_le_bytes().to_vec();
        m.extend_from_slice(&b);
        m
    }

    fn scan_ev(kind: u32) -> Vec<u8> { let mut b = Vec::new(); tlv(&mut b, WMI_TLV_TAG_STRUCT_SCAN_EVENT, &u32s(&[kind, 0, 0, 0, 0, 0])); let mut m = WMI_TLV_SCAN_EVENTID.to_le_bytes().to_vec(); m.extend_from_slice(&b); m }

    fn beacon(ap: &Ap) -> Vec<u8> {
        let mut f = alloc::vec![0x80, 0, 0, 0];
        f.extend_from_slice(&[0xff; 6]); f.extend_from_slice(&ap.bssid); f.extend_from_slice(&ap.bssid); f.extend_from_slice(&[0, 0]);
        f.extend_from_slice(&[0; 8]); f.extend_from_slice(&100u16.to_le_bytes());
        f.extend_from_slice(&(w::CAP_ESS | if ap.pass.is_some() { w::CAP_PRIVACY } else { 0 }).to_le_bytes());
        f.push(0); f.push(ap.ssid.len() as u8); f.extend_from_slice(&ap.ssid);
        f.extend_from_slice(&[1, 8, 0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36, 50, 4, 48, 72, 96, 108, 3, 1, ap.channel]);
        if ap.pass.is_some() { f.extend_from_slice(&w::our_rsn_ie(w::SUITE_CCMP)); }
        let mut ht = alloc::vec![45, 26, 0x2c, 0x00, 0x17, 0xff, 0xff]; ht.resize(28, 0); f.extend_from_slice(&ht);
        f.extend_from_slice(&[221, 7, 0, 0x50, 0xf2, 2, 0, 1, 0]);
        f
    }

    fn wmi_in(&mut self, m: &[u8]) {
        let id = le32(m, 0) & 0xFF_FFFF;
        let b = &m[4..];
        self.wmi_log.push(id);
        let v = |o: usize| le32(b, 4 + o);
        match id {
            WMI_TLV_INIT_CMDID => { let mut e = Vec::new(); let mut r = alloc::vec![0u8; 36]; r[24..30].copy_from_slice(&MAC); tlv(&mut e, WMI_TLV_TAG_STRUCT_READY_EVENT, &r); self.wmi_ev(WMI_TLV_READY_EVENTID, &e); }
            WMI_TLV_VDEV_CREATE_CMDID => self.vdevs.push(v(0)),
            WMI_TLV_VDEV_DELETE_CMDID => self.vdevs.retain(|x| *x != v(0)),
            WMI_TLV_ECHO_CMDID => { let mut e = Vec::new(); tlv(&mut e, WMI_TLV_TAG_STRUCT_ECHO_EVENT, &v(0).to_le_bytes()); self.wmi_ev(WMI_TLV_ECHO_EVENTID, &e); }
            WMI_TLV_SCAN_CHAN_LIST_CMDID => self.chan_list = v(0) as usize,
            WMI_TLV_START_SCAN_CMDID => {
                self.scan_queue.push_back(Self::scan_ev(crate::wmi::SCAN_EVENT_STARTED));
                for ap in self.aps.clone() { if self.ap_gone { break; } let f = Self::beacon(&ap); let e = self.mgmt_rx(ap.channel as u32, ap.snr, &f); self.scan_queue.push_back(e); }
                self.scan_queue.push_back(Self::scan_ev(crate::wmi::SCAN_EVENT_COMPLETED));
            }
            WMI_TLV_STOP_SCAN_CMDID => { self.scan_queue.clear(); }
            WMI_TLV_VDEV_START_REQUEST_CMDID => { let mut e = Vec::new(); tlv(&mut e, WMI_TLV_TAG_STRUCT_VDEV_START_RESPONSE_EVENT, &u32s(&[v(0), 0, 0, 0])); self.wmi_ev(WMI_TLV_VDEV_START_RESP_EVENTID, &e); }
            WMI_TLV_PEER_CREATE_CMDID => {
                let mac: [u8; 6] = b[8..14].try_into().unwrap();
                self.peers.push(mac);
                let mut p = alloc::vec![htt::T2H_PEER_MAP, 0, 7, 0]; p.extend_from_slice(&mac); p.extend_from_slice(&[0, 0]);
                self.htt_ev(&p);
            }
            WMI_TLV_PEER_DELETE_CMDID => { let mac: [u8; 6] = b[8..14].try_into().unwrap(); self.peers.retain(|m| *m != mac); }
            WMI_TLV_PEER_ASSOC_CMDID => self.peer_assoc_flags = le32(b, 4 + 8 + 12),
            WMI_TLV_VDEV_UP_CMDID => self.start_handshake(),
            WMI_TLV_VDEV_INSTALL_KEY_CMDID => {
                let (idx, flags, cipher, len) = (v(12), v(16), v(20), v(24 + 24 + 32) as usize);
                let key = b[4 + 92 + 4..4 + 92 + 4 + len].to_vec();
                self.keys.push((idx, flags, cipher, key));
                if flags == crate::wmi::KEY_PAIRWISE {
                    for (id, frame, no_enc) in core::mem::take(&mut self.held) {
                        assert!(no_enc, "a 4/4 continua marcada sem cifra mesmo saindo depois da chave");
                        self.htt_ev(&[htt::T2H_TX_COMPL_IND, 0, 1, 0, id as u8, (id >> 8) as u8]);
                        self.air_tx(&frame, no_enc);
                    }
                }
            }
            WMI_TLV_PEER_SET_PARAM_CMDID => if v(12) == WMI_TLV_PEER_AUTHORIZE { self.authorized = v(16) == 1; },
            _ => {}
        }
        self.credit();
    }

    fn htt_in(&mut self, m: &[u8]) {
        let p = &m[8..];
        match p[0] {
            htt::H2T_VERSION_REQ => self.htt_ev(&[htt::T2H_VERSION_CONF, 4, 3, 0]),
            htt::H2T_RX_RING_CFG => {
                let (idx_paddr, ring, size) = (le32(p, 4), le32(p, 8), le16(p, 12) as u32);
                // `fw_idx_init_val` = o `alloc_idx` atual (o host enche o anel antes, como o ath10k); o firmware le a partir do 0
                assert_eq!(le16(p, 18) as u32, le32(&self.arena, self.a(idx_paddr)), "fw_idx_init_val = alloc_idx do host");
                assert!(le16(p, 18) > 0, "anel cheio antes do RX_RING_CFG");
                self.rx_ring = Some((idx_paddr, ring, size));
                self.fw_rd = 0;
            }
            htt::H2T_TX_FRM => {
                let (flags0, len, id, frags) = (p[1], le16(p, 4) as usize, le16(p, 6), le32(p, 8));
                let mode = (flags0 >> 5) as u32;
                let frame = if mode == htt::TXRX_MGMT { self.arena[self.a(frags)..self.a(frags) + len].to_vec() } else {
                    let (fp, fl) = (le32(&self.arena, self.a(frags)), le32(&self.arena, self.a(frags) + 4) as usize);
                    assert_eq!(fl, len, "descritor de fragmentos coerente com o TX_FRM");
                    self.arena[self.a(fp)..self.a(fp) + fl].to_vec()
                };
                let no_enc = flags0 & htt::TX_FLAGS0_NO_ENCRYPT != 0;
                let is_m4 = mode == htt::TXRX_NATIVE_WIFI && w::nwifi_to_eth_tods(&frame).is_some_and(|e| u16::from_be_bytes([e[12], e[13]]) == w::ETH_P_EAPOL
                    && wpa::parse(&e[14..]).is_some_and(|k| k.info & wpa::KI_SECURE != 0 && k.info & wpa::KI_PAIRWISE != 0));
                if is_m4 && self.hold_m4_until_ptk && !self.keys.iter().any(|k| k.1 == crate::wmi::KEY_PAIRWISE) {
                    self.held.push((id, frame, no_enc));
                    return;
                }
                let st = if self.ap_gone { htt::TX_STATUS_NO_ACK } else { htt::TX_STATUS_OK };
                self.htt_ev(&[htt::T2H_TX_COMPL_IND, st, 1, 0, id as u8, (id >> 8) as u8]);
                if !self.ap_gone { self.air_tx(&frame, no_enc); }
            }
            x => panic!("HTT do host desconhecido {}", x),
        }
    }

    // ───────────── o ponto de acesso ─────────────
    fn ap(&self) -> Option<Ap> { self.ap.joined.map(|i| self.aps[i].clone()) }

    fn air_tx(&mut self, f: &[u8], no_encrypt: bool) {
        let t = w::stype(f);
        let Some(idx) = self.aps.iter().position(|a| a.bssid == w::addr1(f)) else { return };
        let ap = self.aps[idx].clone();
        let resp = |stype: u16, body: &[u8]| { let mut r = Vec::new(); r.extend_from_slice(&stype.to_le_bytes()); r.extend_from_slice(&[0, 0]); r.extend_from_slice(&MAC); r.extend_from_slice(&ap.bssid); r.extend_from_slice(&ap.bssid); r.extend_from_slice(&[0, 0]); r.extend_from_slice(body); r };
        if t == w::FC_MGMT_PROBE_REQ {
            self.probes_rx += 1;
            let mut body = alloc::vec![0u8; 8]; body.extend_from_slice(&100u16.to_le_bytes()); body.extend_from_slice(&w::CAP_ESS.to_le_bytes());
            body.push(0); body.push(ap.ssid.len() as u8); body.extend_from_slice(&ap.ssid);
            let r = resp(w::FC_MGMT_PROBE_RESP, &body);
            let e = self.mgmt_rx(ap.channel as u32, ap.snr, &r);
            self.send(2, 2, &e);
        } else if t == w::FC_MGMT_AUTH {
            if self.drop_auth { return; }
            let r = resp(w::FC_MGMT_AUTH, &[0, 0, 2, 0, 0, 0]);
            let e = self.mgmt_rx(ap.channel as u32, ap.snr, &r);
            self.send(2, 2, &e);
        } else if t == w::FC_MGMT_ASSOC_REQ {
            let ies = w::ies(&f[28..]);
            let has_rsn = ies.iter().any(|e| e.0 == w::EID_RSN);
            let status = if has_rsn == ap.pass.is_some() { 0u16 } else { 40 };
            let mut body = alloc::vec![0x31, 0x04];
            body.extend_from_slice(&status.to_le_bytes());
            body.extend_from_slice(&[0x01, 0xC0, 1, 8, 0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36]);
            let mut ht = alloc::vec![45, 26, 0x2c, 0x00, 0x17, 0xff, 0xff]; ht.resize(28, 0); body.extend_from_slice(&ht);
            body.extend_from_slice(&[221, 24, 0, 0x50, 0xf2, 2, 1, 1, 0, 0]); body.extend_from_slice(&[0; 16]);
            let r = resp(w::FC_MGMT_ASSOC_RESP, &body);
            let e = self.mgmt_rx(ap.channel as u32, ap.snr, &r);
            self.send(2, 2, &e);
            if status == 0 { self.ap.joined = Some(idx); }
        } else if t & 0x000C == w::FC_TYPE_DATA {
            assert_eq!(w::fc(f) & w::FC_TO_DS, w::FC_TO_DS, "dados da estacao vao com ToDS");
            let eth = w::nwifi_to_eth_tods(f).expect("native wifi valido");
            if u16::from_be_bytes([eth[12], eth[13]]) == w::ETH_P_EAPOL {
                if no_encrypt { self.ap.eapol_unencrypted += 1; } else { self.ap.eapol_encrypted += 1; }
                self.eapol_in(&eth[14..]);
            } else { self.ap.data_rx.push((eth, no_encrypt)); }
        }
    }

    fn start_handshake(&mut self) {
        let Some(ap) = self.ap() else { return };
        if ap.pass.is_none() { return; }
        self.ap.anonce = [0x42; 32];
        self.ap.replay = 1;
        let m1 = wpa::build(2, wpa::KI_VER_AES_HMAC_SHA1 | wpa::KI_PAIRWISE | wpa::KI_ACK, 16, 1, &self.ap.anonce, &[], None);
        self.rx_eapol_to_host(&ap, &m1);
    }

    fn eapol_in(&mut self, b: &[u8]) {
        let ap = self.ap().unwrap();
        let pmk = wpa_psk(ap.pass.as_ref().unwrap(), &ap.ssid);
        let m = wpa::parse(b).expect("EAPOL-Key valido");
        if m.info & wpa::KI_SECURE == 0 {
            // mensagem 2
            let ptk = wpa::derive_ptk(&pmk, &ap.bssid, &MAC, &self.ap.anonce, m.nonce);
            if wpa::mic(&ptk[..16], b).as_slice() != m.mic { self.log.push("AP: MIC da mensagem 2 invalido".into()); self.deauth(15); return; }
            assert_eq!(m.data, &w::our_rsn_ie(w::SUITE_CCMP)[..], "RSN IE da mensagem 2 = o do pedido de associacao");
            self.ap.ptk = Some(ptk);
            let mut kd = w::our_rsn_ie(w::SUITE_CCMP);
            kd.extend_from_slice(&[0xdd, 22, 0x00, 0x0f, 0xac, 0x01, 0x01, 0x00]);
            kd.extend_from_slice(&[0x66; 16]);
            while kd.len() % 8 != 0 { kd.push(if kd.len() % 8 == 6 { 0xdd } else { 0 }); }
            let enc = aes_wrap(&ptk[16..32].try_into().unwrap(), &kd);
            self.ap.replay += 1;
            let m3 = wpa::build(2, wpa::KI_VER_AES_HMAC_SHA1 | wpa::KI_PAIRWISE | wpa::KI_INSTALL | wpa::KI_ACK | wpa::KI_MIC | wpa::KI_SECURE | wpa::KI_ENC_DATA, 16, self.ap.replay, &self.ap.anonce, &enc, Some(&ptk[..16]));
            self.rx_eapol_to_host(&ap, &m3);
        } else {
            let ptk = self.ap.ptk.unwrap();
            assert_eq!(wpa::mic(&ptk[..16], b).as_slice(), m.mic, "MIC da mensagem 4");
            self.ap.handshake_done = true;
        }
    }

    /// O firmware avisa perda de beacons (evento ROAM, motivo BMISS).
    pub fn beacon_miss(&mut self) {
        let mut b = Vec::new();
        tlv(&mut b, WMI_TLV_TAG_STRUCT_ROAM_EVENT, &u32s(&[0, 1, 0]));
        self.wmi_ev(WMI_TLV_ROAM_EVENTID, &b);
    }
    /// O AP renova a PTK com a conexao no ar (handshake de 4 vias novo, ANonce novo, mensagens cifradas).
    pub fn rekey_ptk(&mut self) {
        let Some(ap) = self.ap() else { return };
        self.ap.anonce = [0x77; 32];
        self.ap.replay += 1;
        self.ap.handshake_done = false;
        let m1 = wpa::build(2, wpa::KI_VER_AES_HMAC_SHA1 | wpa::KI_PAIRWISE | wpa::KI_ACK, 16, self.ap.replay, &self.ap.anonce, &[], None);
        self.rx_eapol_to_host(&ap, &m1);
    }

    pub fn deauth(&mut self, reason: u16) {
        let Some(ap) = self.ap() else { return };
        let mut r = alloc::vec![0xC0, 0, 0, 0];
        r.extend_from_slice(&MAC); r.extend_from_slice(&ap.bssid); r.extend_from_slice(&ap.bssid); r.extend_from_slice(&[0, 0]); r.extend_from_slice(&reason.to_le_bytes());
        let e = self.mgmt_rx(ap.channel as u32, ap.snr, &r);
        self.send(2, 2, &e);
        self.ap.joined = None;
    }

    fn rx_eapol_to_host(&mut self, ap: &Ap, body: &[u8]) {
        let mut eth = MAC.to_vec(); eth.extend_from_slice(&ap.bssid); eth.extend_from_slice(&w::ETH_P_EAPOL.to_be_bytes()); eth.extend_from_slice(body);
        self.rx_data(ap, &eth);
    }

    /// O AP manda um quadro Ethernet para a estacao: vira native wifi (FromDS) num buffer do anel HTT + RX_IND.
    pub fn rx_data(&mut self, ap: &Ap, eth: &[u8]) {
        let (idx_paddr, ring_paddr, size) = self.rx_ring.expect("anel HTT configurado");
        let alloc_idx = le32(&self.arena, self.a(idx_paddr));
        assert_ne!(self.fw_rd, alloc_idx, "o host deixou o anel de recepcao vazio");
        let buf = le32(&self.arena, self.a(ring_paddr) + self.fw_rd as usize * 4);
        self.fw_rd = (self.fw_rd + 1) % size;
        let mut f = alloc::vec![0x08, 0x02, 0, 0];
        f.extend_from_slice(&eth[0..6]); f.extend_from_slice(&ap.bssid); f.extend_from_slice(&eth[6..12]); f.extend_from_slice(&[0, 0]);
        f.extend_from_slice(&[0xAA, 0xAA, 3, 0, 0, 0]); f.extend_from_slice(&eth[12..]);
        let o = self.a(buf);
        let mut desc = alloc::vec![0u8; htt::RX_DESC_SIZE];
        desc[4..8].copy_from_slice(&htt::RX_ATTN_MSDU_DONE.to_le_bytes());
        desc[24..28].copy_from_slice(&(f.len() as u32).to_le_bytes());
        desc[56..60].copy_from_slice(&htt::RX_MSDU_END_LAST_MSDU.to_le_bytes());
        self.arena[o..o + desc.len()].copy_from_slice(&desc);
        self.arena[o + htt::RX_DESC_SIZE..o + htt::RX_DESC_SIZE + f.len()].copy_from_slice(&f);
        // `struct htt_rx_indication` real: hdr(7) + ppdu(36) + prefix(4) + fw_rx_desc (1 byte -> 4) + faixas
        let mut ind = alloc::vec![0u8; 48];
        ind[0] = htt::T2H_RX_IND;
        ind[4..8].copy_from_slice(&(1u32 << 24).to_le_bytes());
        ind[36..40].copy_from_slice(&0x1234_5678u32.to_le_bytes()); // usec_timestamp qualquer
        ind[44..46].copy_from_slice(&1u16.to_le_bytes());
        ind.extend_from_slice(&[0x80, 0, 0, 0]);
        ind.extend_from_slice(&[1, 0, 0, 0]);
        self.htt_ev(&ind);
        self.deliver();
    }
}

impl Hw for Sim {
    fn rd(&mut self, off: usize) -> u32 {
        match off {
            RTC_STATE => 0x3,
            FW_INDICATOR => FW_IND_INITIALIZED,
            SOC_CHIP_ID => 0x0034_0aff,
            _ => {
                if (CE0_BASE..CE0_BASE + CE_COUNT * CE_STRIDE).contains(&off) {
                    let (ce, r) = ((off - CE0_BASE) / CE_STRIDE, (off - CE0_BASE) % CE_STRIDE);
                    if r == CE_CURRENT_SRRI { return self.src_hw[ce]; }
                    if r == CE_CURRENT_DRRI { return self.dst_hw[ce]; }
                }
                self.reg(off)
            }
        }
    }
    fn wr(&mut self, off: usize, v: u32) {
        self.regs.insert(off, v);
        if (CE0_BASE..CE0_BASE + CE_COUNT * CE_STRIDE).contains(&off) {
            let (ce, r) = ((off - CE0_BASE) / CE_STRIDE, (off - CE0_BASE) % CE_STRIDE);
            if r == CE_SR_WR_INDEX { self.process_src(ce); }
            if r == CE_DST_WR_INDEX { self.deliver(); }
        }
    }
    fn sleep_ms(&mut self, ms: u32) {
        self.now += ms.max(1) as u64;
        // a varredura entrega um evento por "tique"
        if let Some(e) = self.scan_queue.pop_front() { self.send(2, 2, &e); }
        self.deliver();
    }
    fn now_ms(&mut self) -> u64 { self.now }
    fn dma_phys(&self) -> u32 { PHYS }
    fn dma_len(&self) -> usize { self.arena.len() }
    fn dma_read(&mut self, off: usize, out: &mut [u8]) { out.copy_from_slice(&self.arena[off..off + out.len()]); }
    fn dma_write(&mut self, off: usize, data: &[u8]) { self.arena[off..off + data.len()].copy_from_slice(data); }
    fn log(&mut self, m: &str) { println!("[sim] {}", m); self.log.push(m.into()); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{Driver, Notice, State};
    use crate::fwload::CardIds;

    const SG: CardIds = CardIds { sub_vendor: 0x168c, sub_device: 0x3370 };
    fn aps() -> Vec<Ap> {
        alloc::vec![
            Ap { ssid: b"Casa".to_vec(), bssid: [0xa0, 0xb1, 0xc2, 0xd3, 0xe4, 0xf5], channel: 6, pass: Some(b"senha-de-teste".to_vec()), snr: 50 },
            Ap { ssid: b"Cafe".to_vec(), bssid: [0x02, 0x11, 0x22, 0x33, 0x44, 0x55], channel: 44, pass: None, snr: 30 },
        ]
    }
    fn up() -> Driver<Sim> {
        let mut d = Driver::new(Sim::new(aps()), SG).unwrap();
        d.start().unwrap();
        d
    }
    fn run_until(d: &mut Driver<Sim>, ms: u64, mut f: impl FnMut(&Notice) -> bool) -> Option<Notice> {
        let t0 = d.hw.now;
        while d.hw.now - t0 < ms {
            d.poll();
            while let Some(n) = d.take_notice() { if f(&n) { return Some(n); } }
            d.hw.sleep_ms(5);
        }
        None
    }
    fn scan(d: &mut Driver<Sim>) {
        d.scan().unwrap();
        assert!(run_until(d, 30_000, |n| matches!(n, Notice::ScanDone(_))).is_some(), "varredura terminou");
    }

    #[test]
    fn boots_the_firmware_and_brings_up_wmi_and_htt() {
        let d = up();
        assert_eq!(d.state, State::Ready);
        assert_eq!(d.hw.fw_bytes, ((681_821 + 3) & !3) + 2 * ((24_429 + 3) & !3), "imagem inteira pelo fluxo LZ + o OTP duas vezes (consulta do ID da placa e execucao)");
        assert_eq!(d.mac, MAC);
        assert_eq!(d.htt_version, (3, 4));
        assert_eq!(d.chip_id, 0x0034_0aff);
        // configuracao dos pipes entregue pela janela de diagnostico + "early alloc" + EARLY_CFG_DONE
        assert_eq!(d.hw.tr32(0x0040_2000 + 5 * 24 + 4), PIPEDIR_OUT, "override do CE5 chegou ao alvo");
        assert_eq!(d.hw.tr32(0x0040_1000 + PCIE_STATE_CONFIG_FLAGS) & PCIE_CONFIG_FLAG_ENABLE_L1, 0, "L1 desligado");
        assert_ne!(d.hw.tr32(hi(HI_OPTION_FLAG2)) & HI_OPTION_EARLY_CFG_DONE, 0);
        assert_eq!(d.hw.tr32(hi(HI_BOARD_DATA_INITIALIZED)), 1, "dados de placa escritos");
        assert_eq!(d.hw.tr32(hi(HI_HCI_UART_PWR_MGMT_PARAMS_EXT)), 0x003E);
        assert_eq!(d.hw.vdevs, [0], "vdev de estacao criado (e o de reset do filtro apagado)");
        assert_eq!(d.hw.chan_list, crate::driver::CHANNELS.len());
        assert_eq!(&d.hw.wmi_log[..1], &[WMI_TLV_INIT_CMDID]);
    }

    #[test]
    fn scans_connects_with_wpa2_moves_data_and_handles_deauth() {
        let mut d = up();
        scan(&mut d);
        let names: Vec<_> = d.results().iter().map(|b| b.ssid_text()).collect();
        assert_eq!(names, ["Casa", "Cafe"], "ordenadas por sinal");
        assert_eq!(d.results()[0].rssi, 50 - 95);
        d.connect(b"Casa", b"senha-de-teste").unwrap();
        let n = run_until(&mut d, 20_000, |n| !matches!(n, Notice::ScanDone(_))).expect("conectou ou falhou");
        assert_eq!(n, Notice::Connected { ssid: "Casa".into(), bssid: aps()[0].bssid }, "log: {:?}", d.hw.log);
        assert!(d.link_up());
        assert!(d.hw.ap.handshake_done, "o AP validou a mensagem 4");
        assert!(d.hw.log.iter().any(|l| l.contains("EAPOL recebido #1") && l.contains("1/4")), "log do handshake");
        assert!(d.hw.log.iter().any(|l| l.contains("confirmado pelo AP")));
        assert_eq!(d.hw.ap.eapol_unencrypted, 2, "mensagens 2 e 4 saem sem cifra (antes da PTK)");
        let ptk = d.hw.ap.ptk.unwrap();
        assert_eq!(d.hw.keys[0], (0, crate::wmi::KEY_PAIRWISE, crate::wmi::CIPHER_AES_CCM, ptk[32..48].to_vec()), "PTK = a do AP");
        assert_eq!(d.hw.keys[1], (1, crate::wmi::KEY_GROUP, crate::wmi::CIPHER_AES_CCM, alloc::vec![0x66; 16]), "GTK do indice 1");
        assert!(d.hw.authorized);
        let f = d.hw.peer_assoc_flags;
        assert_ne!(f & WMI_TLV_PEER_NEED_PTK_4_WAY, 0);
        assert_ne!(f & WMI_TLV_PEER_HT, 0, "AP com HT + WMM: HT20");
        assert_ne!(f & WMI_TLV_PEER_QOS, 0);
        // dados: um ARP sai cifrado pelo firmware (sem NO_ENCRYPT), um quadro IP chega
        let mut arp = alloc::vec![0xff; 6]; arp.extend_from_slice(&MAC); arp.extend_from_slice(&[0x08, 0x06]); arp.extend_from_slice(&[1; 28]);
        assert!(d.tx_eth(&arp));
        d.poll();
        assert_eq!(d.hw.ap.data_rx, alloc::vec![(arp.clone(), false)]);
        let ap = aps()[0].clone();
        let mut ip = MAC.to_vec(); ip.extend_from_slice(&[0x10; 6]); ip.extend_from_slice(&[0x08, 0x00]); ip.extend_from_slice(b"pacote IP");
        for _ in 0..200 { d.hw.rx_data(&ap, &ip); d.poll(); while d.rx_frames.pop_front().is_some_and(|f| f == ip) {} } // 200 > anel: o reabastecimento funciona
        assert!(d.rx_frames.is_empty());
        assert_eq!(d.stats.rx_frames, 200);
        // o AP derruba
        d.hw.deauth(3);
        assert_eq!(run_until(&mut d, 1000, |_| true), Some(Notice::Disconnected("o AP desconectou (motivo 3)".into())));
        assert!(!d.link_up());
        assert!(d.hw.peers.is_empty(), "par apagado no firmware");
        assert!(!d.tx_eth(&arp), "sem enlace nao envia");
    }

    #[test]
    fn wrong_password_fails_cleanly() {
        let mut d = up();
        scan(&mut d);
        d.connect(b"Casa", b"senha-errada").unwrap();
        let n = run_until(&mut d, 20_000, |n| !matches!(n, Notice::ScanDone(_))).unwrap();
        assert!(matches!(&n, Notice::ConnectFailed(m) if m.contains("senha errada")), "{:?}", n);
        assert_eq!(d.state, State::Ready);
        assert!(d.hw.keys.is_empty());
        assert!(!d.hw.ap.handshake_done);
    }

    #[test]
    fn open_network_and_errors_before_connecting() {
        let mut d = up();
        assert!(d.connect(b"Casa", b"x").is_err(), "sem varredura: rede desconhecida");
        scan(&mut d);
        assert!(d.connect(b"Casa", b"curta").unwrap_err().contains("8 a 63"));
        assert!(d.connect(b"Nao existe", b"").is_err());
        d.connect(b"Cafe", b"").unwrap();
        let n = run_until(&mut d, 10_000, |n| !matches!(n, Notice::ScanDone(_))).unwrap();
        assert_eq!(n, Notice::Connected { ssid: "Cafe".into(), bssid: aps()[1].bssid });
        assert!(d.hw.keys.is_empty() && d.hw.authorized);
        assert_eq!(d.hw.peer_assoc_flags & WMI_TLV_PEER_NEED_PTK_4_WAY, 0);
        d.disconnect();
        assert_eq!(d.take_notice(), Some(Notice::Disconnected("desconectado".into())));
    }

    #[test]
    fn silent_ap_times_out_after_three_auth_attempts() {
        let mut d = up();
        scan(&mut d);
        d.hw.drop_auth = true;
        d.connect(b"Cafe", b"").unwrap();
        let n = run_until(&mut d, 10_000, |n| !matches!(n, Notice::ScanDone(_))).unwrap();
        assert_eq!(n, Notice::ConnectFailed("o AP nao respondeu a autenticacao".into()));
    }

    fn connected_casa() -> Driver<Sim> {
        let mut d = up();
        scan(&mut d);
        d.connect(b"Casa", b"senha-de-teste").unwrap();
        let n = run_until(&mut d, 20_000, |n| !matches!(n, Notice::ScanDone(_)));
        assert!(matches!(n, Some(Notice::Connected { .. })), "{n:?}");
        d
    }

    /// C3.105: uma perda de beacons com o AP ainda no ar NAO derruba o Wi-Fi (antes desconectava na hora).
    #[test]
    fn beacon_miss_with_the_ap_still_there_keeps_the_connection() {
        let mut d = connected_casa();
        for _ in 0..3 {
            d.hw.beacon_miss();
            assert_eq!(run_until(&mut d, 8000, |_| true), None, "nenhum aviso: continua conectado; log {:?}", &d.hw.log[d.hw.log.len().saturating_sub(5)..]);
        }
        assert!(d.link_up());
        assert_eq!(d.stats.probes_saved, 3);
        assert!(d.hw.probes_rx >= 3, "perguntou ao AP ({} probes)", d.hw.probes_rx);
        assert!(d.hw.log.iter().any(|l| l.contains("conexao mantida")));
    }

    /// AP fora do ar: depois das perguntas sem resposta, a conexao e dada por perdida (e o net-svc reconecta).
    #[test]
    fn beacon_miss_with_the_ap_gone_disconnects_after_the_probes() {
        let mut d = connected_casa();
        d.hw.ap_gone = true;
        let t0 = d.hw.now;
        d.hw.beacon_miss();
        let n = run_until(&mut d, 20_000, |_| true);
        assert!(matches!(&n, Some(Notice::Disconnected(m)) if m.contains("beacons ausentes") && m.contains("nao respondeu")), "{n:?}");
        let waited = d.hw.now - t0;
        assert!(waited >= 3 * 1200, "esperou as perguntas ({waited} ms)");
        assert!(!d.link_up());
        // kickout do firmware segue o mesmo caminho
        d.hw.ap_gone = false;
        let mut d = connected_casa();
        d.hw.ap_gone = true;
        let mut kick = Vec::new();
        tlv(&mut kick, WMI_TLV_TAG_STRUCT_PEER_STA_KICKOUT_EVENT, &{ let mut b = aps()[0].bssid.to_vec(); b.extend_from_slice(&[0, 0]); b });
        d.hw.wmi_ev(WMI_TLV_PEER_STA_KICKOUT_EVENTID, &kick);
        let n = run_until(&mut d, 20_000, |_| true);
        assert!(matches!(&n, Some(Notice::Disconnected(m)) if m.contains("kickout")), "{n:?}");
    }

    /// O AP renova a PTK com a conexao no ar: as mensagens saem cifradas, a chave NOVA e instalada e a conexao fica.
    #[test]
    fn ptk_rekey_installs_the_new_key_and_keeps_the_connection() {
        let mut d = connected_casa();
        let old = d.hw.ap.ptk.unwrap();
        let enc0 = d.hw.ap.eapol_encrypted;
        d.hw.rekey_ptk();
        assert_eq!(run_until(&mut d, 3000, |_| true), None);
        let new = d.hw.ap.ptk.unwrap();
        assert_ne!(old, new);
        assert!(d.hw.ap.handshake_done, "o AP validou a 4/4 da renovacao");
        assert_eq!(d.hw.ap.eapol_encrypted - enc0, 2, "2/4 e 4/4 da renovacao cifradas com a chave vigente");
        let last_pairwise = d.hw.keys.iter().rev().find(|k| k.1 == crate::wmi::KEY_PAIRWISE).unwrap();
        assert_eq!(last_pairwise.3, new[32..48].to_vec(), "a PTK nova foi instalada");
        assert!(d.link_up());
        assert_eq!(d.stats.rekeys, 1);
    }

    /// C3.105: a conexao cai (AP fora do ar), a reconexao tenta, nao acha a rede, espera mais, o AP volta e ela
    /// reconecta sozinha. Desconectar a pedido nao reconecta; senha errada desiste.
    #[test]
    fn reconnects_by_itself_when_the_ap_comes_back() {
        use crate::reconnect::{Outcome, Reconnect};
        let mut d = up();
        scan(&mut d);
        let mut r = Reconnect::new(b"Casa", b"senha-de-teste");
        d.connect(b"Casa", b"senha-de-teste").unwrap();
        let mut said: Vec<String> = Vec::new();
        // laco do net-svc: avisos passam pela reconexao, e o tick roda a cada volta
        let step = |d: &mut Driver<Sim>, r: &mut Reconnect, ms: u64, said: &mut Vec<String>| -> Vec<Notice> {
            let mut got = Vec::new();
            let t0 = d.hw.now;
            while d.hw.now - t0 < ms {
                d.poll();
                while let Some(n) = d.take_notice() {
                    let now = d.hw.now;
                    match r.on_notice(&n, d, now) { Outcome::Say(m) | Outcome::GiveUp(m) => said.push(m), Outcome::Ignore => {} }
                    got.push(n);
                }
                let now = d.hw.now;
                r.tick(d, now);
                d.hw.sleep_ms(5);
            }
            got
        };
        let n = step(&mut d, &mut r, 15_000, &mut said);
        assert!(n.iter().any(|x| matches!(x, Notice::Connected { .. })) && r.ok);
        // o AP some: perguntas sem resposta -> perdida -> tentativa em 2 s, rede nao aparece -> nova espera de 5 s
        d.hw.ap_gone = true;
        d.hw.beacon_miss();
        let n = step(&mut d, &mut r, 9_000, &mut said);
        assert!(n.iter().any(|x| matches!(x, Notice::Disconnected(_))), "{n:?}");
        assert!(said.iter().any(|m| m.contains("caiu") && m.contains("em 2 s")), "{said:?}");
        assert!(said.iter().any(|m| m.contains("não apareceu") && m.contains("em 5 s")), "{said:?}");
        assert!(!d.link_up());
        // o AP volta: na proxima tentativa reconecta, sem ninguem pedir
        d.hw.ap_gone = false;
        let n = step(&mut d, &mut r, 15_000, &mut said);
        assert!(n.iter().any(|x| matches!(x, Notice::Connected { .. })), "{n:?} {said:?}");
        assert!(d.link_up() && said.last().is_some_and(|m| m.contains("Reconectado")), "{said:?}");
        assert_eq!(r.retries, 0);
        // desconectar a pedido: nao reconecta
        d.disconnect();
        let _ = step(&mut d, &mut r, 10_000, &mut said);
        assert!(!d.link_up() && r.retry_at.is_none());
        // senha errada numa reconexao: desiste em vez de insistir
        let mut r2 = Reconnect::new(b"Casa", b"senha-errada");
        r2.ok = true;
        d.connect(b"Casa", b"senha-errada").unwrap();
        let mut said2 = Vec::new();
        let _ = step(&mut d, &mut r2, 20_000, &mut said2);
        assert!(said2.iter().any(|m| m.starts_with("Falha")), "{said2:?}");
    }
}
