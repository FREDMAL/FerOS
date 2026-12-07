//! Firmware do ISH **simulado** (só nos testes): o lado do ISH do IPC, do ISHTP e do cliente HID, com um sensor de luz
//! (sem acelerômetro) e um acelerômetro 3D cujo descritor passa de 124 bytes (vai em partes). Ele confere a disciplina
//! do host: campainha esvaziada, créditos respeitados, reset respondido com o número certo.
use crate::hidc;
use crate::ish::*;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

pub const HID_ADDR: u8 = 5;
pub const OTHER_ADDR: u8 = 3;
pub const RESET_ID: u32 = 0x1234;
pub const DEV_LIGHT: u8 = 2;
pub const DEV_ACCEL: u8 = 7;

/// Descritor do acelerômetro 3D no formato dos sensores HID do Windows (relatório 1).
pub fn accel_desc() -> Vec<u8> {
    let mut d = alloc::vec![
        0x05, 0x20, 0x09, 0x01, 0xA1, 0x01, // Sensor, coleção de aplicação
        0x09, 0x73, 0xA1, 0x00, // Acelerômetro 3D, coleção física
        0x85, 0x01,
        // propriedade: estado de energia (seletor D0..D4 com "indefinido" na frente)
        0x0A, 0x19, 0x03, 0x15, 0x00, 0x25, 0x05, 0x75, 0x08, 0x95, 0x01,
        0xA1, 0x02, 0x0A, 0x50, 0x08, 0x0A, 0x51, 0x08, 0x0A, 0x52, 0x08, 0x0A, 0x53, 0x08, 0x0A, 0x54, 0x08, 0x0A, 0x55, 0x08, 0xB1, 0x00, 0xC0,
        // propriedade: estado de relato
        0x0A, 0x16, 0x03, 0x15, 0x00, 0x25, 0x05, 0x75, 0x08, 0x95, 0x01,
        0xA1, 0x02, 0x0A, 0x40, 0x08, 0x0A, 0x41, 0x08, 0x0A, 0x42, 0x08, 0x0A, 0x43, 0x08, 0x0A, 0x44, 0x08, 0x0A, 0x45, 0x08, 0xB1, 0x00, 0xC0,
        // propriedade: intervalo (ms, 32 bits)
        0x0A, 0x0E, 0x03, 0x15, 0x00, 0x27, 0xFF, 0xFF, 0xFF, 0xFF, 0x75, 0x20, 0x95, 0x01, 0x55, 0x00, 0xB1, 0x02,
        // propriedade: sensibilidade (16 bits, expoente -2)
        0x0A, 0x52, 0x14, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x01, 0x55, 0x0E, 0xB1, 0x02,
        // entrada: estado do sensor e evento (seletores de 8 bits)
        0x0A, 0x01, 0x02, 0x15, 0x00, 0x25, 0x06, 0x75, 0x08, 0x95, 0x01,
        0xA1, 0x02, 0x0A, 0x00, 0x08, 0x0A, 0x01, 0x08, 0x0A, 0x02, 0x08, 0x0A, 0x03, 0x08, 0x0A, 0x04, 0x08, 0x0A, 0x05, 0x08, 0x0A, 0x06, 0x08, 0x81, 0x00, 0xC0,
        0x0A, 0x02, 0x02, 0x15, 0x00, 0x25, 0x05, 0x75, 0x08, 0x95, 0x01,
        0xA1, 0x02, 0x0A, 0x10, 0x08, 0x0A, 0x11, 0x08, 0x0A, 0x12, 0x08, 0x0A, 0x13, 0x08, 0x0A, 0x14, 0x08, 0x0A, 0x15, 0x08, 0x81, 0x00, 0xC0,
        // entrada: X, Y, Z (16 bits com sinal, expoente -2: centésimos de g)
        0x0A, 0x53, 0x04, 0x0A, 0x54, 0x04, 0x0A, 0x55, 0x04, 0x16, 0x01, 0x80, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x03, 0x55, 0x0E, 0x81, 0x02,
        0xC0, 0xC0,
    ];
    d.shrink_to_fit();
    d
}
/// Sensor de luz (outro dispositivo, sem acelerômetro).
pub fn light_desc() -> Vec<u8> {
    alloc::vec![0x05, 0x20, 0x09, 0x01, 0xA1, 0x01, 0x09, 0x41, 0xA1, 0x00, 0x85, 0x02, 0x0A, 0xD1, 0x04, 0x15, 0x00, 0x27, 0xFF, 0xFF, 0xFF, 0xFF, 0x75, 0x20, 0x95, 0x01, 0x81, 0x02, 0xC0, 0xC0]
}

pub struct Fake {
    pub host_comm: u32,
    pub rmp2: u32,
    pub fwsts: u32,
    h2i_drbl: u32,
    h2i_busy_reads: u32,
    h2i_msg: [u32; 32],
    i2h_drbl: u32,
    i2h_msg: [u32; 32],
    out: VecDeque<(u32, Vec<u8>)>,
    // ISHTP
    pub connected: bool,
    host_credits: u32,
    pending: VecDeque<Vec<u8>>,
    frag: Vec<u8>,
    host_has_credit: bool,
    // HID
    pub feature: Vec<u8>,
    pub gravity: (f32, f32, f32),
    next_pub: u64,
    pub now: u64,
    // opções e conferências
    pub fw_initiates_reset: bool,
    pub publish: bool,
    pub violations: Vec<&'static str>,
    pub got_ack_id: Option<u32>,
    pub sets: u32,
    pub polls: u32,
}

impl Fake {
    pub fn new() -> Fake {
        Fake { host_comm: 0, rmp2: 0, fwsts: FWSTS_ILUP, h2i_drbl: 0, h2i_busy_reads: 0, h2i_msg: [0; 32], i2h_drbl: 0, i2h_msg: [0; 32], out: VecDeque::new(),
            connected: false, host_credits: 0, pending: VecDeque::new(), frag: Vec::new(), host_has_credit: false,
            feature: alloc::vec![1, 5, 0, 0, 0, 0, 0, 100, 0], gravity: (0.0, -1.0, 0.0), next_pub: 0, now: 0,
            fw_initiates_reset: true, publish: true, violations: Vec::new(), got_ack_id: None, sets: 0, polls: 0 }
    }
    fn queue_mng(&mut self, cmd: u32, payload: &[u8]) { self.out.push_back((drbl_mng(cmd, payload.len()), payload.to_vec())); }
    fn queue_ishtp(&mut self, fw: u8, host: u8, p: &[u8], last: bool) {
        let mut m = ishtp_hdr(fw, host, p.len(), last).to_le_bytes().to_vec();
        m.extend_from_slice(p);
        self.out.push_back((drbl(m.len(), PROTO_ISHTP), m));
    }
    fn hbm(&mut self, p: &[u8]) { self.queue_ishtp(0, 0, p, true); }
    /// O firmware avisa um reset (como depois de acordar, ou de repente no meio do uso).
    pub fn fw_reset(&mut self) {
        self.fwsts = FWSTS_ILUP;
        self.connected = false;
        self.host_credits = 0;
        self.host_has_credit = false;
        self.pending.clear();
        self.queue_mng(MNG_RESET_NOTIFY, &RESET_ID.to_le_bytes());
    }
    fn active(&self) -> bool { self.feature.get(1) == Some(&1) && self.feature.get(2) == Some(&1) }
    fn interval(&self) -> u64 { u32::from_le_bytes([self.feature[3], self.feature[4], self.feature[5], self.feature[6]]).max(10) as u64 }
    fn input_report(&self) -> Vec<u8> {
        let raw = |g: f32| ((g * 100.0) as i16).to_le_bytes();
        let (x, y, z) = (raw(self.gravity.0), raw(self.gravity.1), raw(self.gravity.2));
        alloc::vec![1, 1, 1, x[0], x[1], y[0], y[1], z[0], z[1]]
    }
    /// O tempo anda: relatórios publicados e mensagens que esperavam crédito.
    pub fn advance(&mut self, now: u64) {
        self.now = now;
        if self.connected && self.publish && self.active() && now >= self.next_pub {
            self.next_pub = now + self.interval();
            let r = self.input_report();
            self.hid_send(hidc::PUBLISH_INPUT_REPORT, DEV_ACCEL, &r);
        }
        self.try_send();
    }
    fn hid_send(&mut self, cmd: u8, dev: u8, payload: &[u8]) {
        let mut m = alloc::vec![cmd, dev, 0, 0];
        m.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        m.extend_from_slice(payload);
        self.pending.push_back(m);
        self.try_send();
    }
    /// Uma mensagem do cliente HID para o host por crédito, em partes de 124 bytes.
    fn try_send(&mut self) {
        while self.host_credits > 0 {
            let Some(m) = self.pending.pop_front() else { return };
            self.host_credits -= 1;
            let n = m.len().div_ceil(FRAG_MAX);
            for (i, c) in m.chunks(FRAG_MAX).enumerate() { self.queue_ishtp(HID_ADDR, HOST_ADDR, c, i + 1 == n); }
        }
    }
    fn on_host(&mut self, d: u32) {
        let len = (d & 0x3FF) as usize;
        let proto = (d >> 10) & 0xF;
        let mut b = [0u8; 128];
        for i in 0..len.div_ceil(4).min(32) { b[i * 4..i * 4 + 4].copy_from_slice(&self.h2i_msg[i].to_le_bytes()); }
        let m = &b[..len.min(128)];
        if len == 0 && proto == 0 {
            // mensagem vazia: acordar
            if self.host_comm & HOSTCOMM_READY == 0 { self.violations.push("acordou o firmware antes de marcar host pronto"); }
            if self.fw_initiates_reset { self.fw_reset(); }
            return;
        }
        match proto {
            PROTO_MNG => match (d >> 16) & 0xF {
                MNG_RESET_NOTIFY_ACK => {
                    let id = u32::from_le_bytes([m[0], m[1], m[2], m[3]]);
                    self.got_ack_id = Some(id);
                    if id != RESET_ID { self.violations.push("reset respondido com outro número"); }
                    self.fwsts = FWSTS_ILUP | FWSTS_ISHTP_UP;
                }
                MNG_RESET_NOTIFY => { self.queue_mng(MNG_RESET_NOTIFY_ACK, &[0; 4]); self.fwsts = FWSTS_ILUP | FWSTS_ISHTP_UP; }
                _ => {}
            },
            PROTO_ISHTP => {
                let h = u32::from_le_bytes([m[0], m[1], m[2], m[3]]);
                let (fw, host, n, last) = (h as u8, (h >> 8) as u8, ((h >> 16) & 0x1FF) as usize, h >> 31 != 0);
                let p = m[4..4 + n].to_vec();
                if fw == 0 && host == 0 { self.on_hbm(&p); } else { self.on_client(fw, host, &p, last); }
            }
            _ => self.violations.push("protocolo desconhecido"),
        }
    }
    fn on_hbm(&mut self, p: &[u8]) {
        if self.fwsts & FWSTS_ISHTP_UP == 0 { self.violations.push("ISHTP antes do firmware ficar pronto"); }
        match p[0] {
            HBM_START_REQ => self.hbm(&[HBM_START_RES, 1, 0, 1]),
            HBM_ENUM_REQ => {
                let mut r = alloc::vec![HBM_ENUM_RES, 0, 0, 0];
                let mut map = [0u8; 32];
                map[0] = 1 << OTHER_ADDR | 1 << HID_ADDR;
                r.extend_from_slice(&map);
                self.hbm(&r);
            }
            HBM_PROPS_REQ => {
                let a = p[1];
                let mut r = alloc::vec![HBM_PROPS_RES, a, 0, 0];
                let guid = if a == HID_ADDR { HID_GUID } else { [0x11; 16] };
                r.extend_from_slice(&guid);
                r.extend_from_slice(&[1, 1, 0, 0]);
                r.extend_from_slice(&4096u32.to_le_bytes());
                r.extend_from_slice(&[0, 0, 0, 0]);
                self.hbm(&r);
            }
            HBM_CONNECT_REQ => {
                if p[1] != HID_ADDR { self.violations.push("conectou ao cliente errado"); }
                self.connected = true;
                self.hbm(&[HBM_CONNECT_RES, p[1], p[2], 0]);
                // crédito para o host mandar a primeira mensagem
                self.hbm(&[HBM_FLOW_CONTROL, HID_ADDR, HOST_ADDR, 0, 0, 0, 0, 0]);
                self.host_has_credit = true;
            }
            HBM_FLOW_CONTROL => {
                if p[1] == HID_ADDR && p[2] == HOST_ADDR { self.host_credits += 1; if self.host_credits > 1 { self.violations.push("crédito duplicado do host"); } }
                self.try_send();
            }
            HBM_DISCONNECT_RES => {}
            _ => self.violations.push("HBM desconhecido"),
        }
    }
    fn on_client(&mut self, fw: u8, host: u8, p: &[u8], last: bool) {
        if fw != HID_ADDR || host != HOST_ADDR || !self.connected { self.violations.push("mensagem de cliente sem conexão"); return; }
        self.frag.extend_from_slice(p);
        if !last { return; }
        if !self.host_has_credit { self.violations.push("host mandou mensagem sem crédito"); }
        self.host_has_credit = false;
        let m = core::mem::take(&mut self.frag);
        let (cmd, dev) = (m[0], m[1]);
        let pl = &m[hidc::HDR..];
        match cmd {
            hidc::DM_ENUM_DEVICES => {
                let mut r = alloc::vec![2u8];
                for (id, pid) in [(DEV_LIGHT as u32, 0x0001u16), (DEV_ACCEL as u32, 0x22D8)] {
                    r.extend_from_slice(&id.to_le_bytes());
                    r.push(0);
                    r.extend_from_slice(&pid.to_le_bytes());
                    r.extend_from_slice(&0x8086u16.to_le_bytes());
                }
                self.hid_send(hidc::DM_ENUM_DEVICES | hidc::IS_RESPONSE, 0, &r);
            }
            hidc::GET_HID_DESCRIPTOR => self.hid_send(hidc::GET_HID_DESCRIPTOR | hidc::IS_RESPONSE, dev, &[0x09; 30]),
            hidc::GET_REPORT_DESCRIPTOR => {
                let d = if dev == DEV_ACCEL { accel_desc() } else { light_desc() };
                self.hid_send(hidc::GET_REPORT_DESCRIPTOR | hidc::IS_RESPONSE, dev, &d);
            }
            hidc::GET_FEATURE_REPORT => { let f = self.feature.clone(); self.hid_send(hidc::GET_FEATURE_REPORT | hidc::IS_RESPONSE, dev, &f); }
            hidc::SET_FEATURE_REPORT => {
                if dev != DEV_ACCEL || pl.first() != Some(&1) { self.violations.push("propriedade para o dispositivo/relatório errado"); }
                self.feature = pl.to_vec();
                self.sets += 1;
            }
            hidc::GET_INPUT_REPORT => { self.polls += 1; let r = self.input_report(); self.hid_send(hidc::GET_INPUT_REPORT | hidc::IS_RESPONSE, dev, &r); }
            _ => self.violations.push("comando HID desconhecido"),
        }
        // mensagem consumida: crédito para a próxima
        self.hbm(&[HBM_FLOW_CONTROL, HID_ADDR, HOST_ADDR, 0, 0, 0, 0, 0]);
        self.host_has_credit = true;
    }
}

impl Regs for Fake {
    fn rd(&mut self, off: u32) -> u32 {
        match off {
            FWSTS => self.fwsts,
            HOST_COMM => self.host_comm,
            HOST2ISH_DRBL => {
                if self.h2i_busy_reads > 0 { self.h2i_busy_reads -= 1; return self.h2i_drbl; }
                self.h2i_drbl & !BUSY
            }
            ISH2HOST_DRBL => {
                if self.i2h_drbl & BUSY == 0 {
                    if let Some((d, m)) = self.out.pop_front() {
                        for (i, w) in m.chunks(4).enumerate() { let mut b = [0u8; 4]; b[..w.len()].copy_from_slice(w); self.i2h_msg[i] = u32::from_le_bytes(b); }
                        self.i2h_drbl = d;
                    }
                }
                self.i2h_drbl
            }
            o if (ISH2HOST_MSG..ISH2HOST_MSG + 128).contains(&o) => self.i2h_msg[((o - ISH2HOST_MSG) / 4) as usize],
            _ => 0,
        }
    }
    fn wr(&mut self, off: u32, v: u32) {
        match off {
            HOST_COMM => self.host_comm = v,
            RMP2 => self.rmp2 = v,
            ISH2HOST_DRBL => { if v != 0 { self.violations.push("campainha do firmware esvaziada com valor != 0"); } self.i2h_drbl = 0; }
            HOST2ISH_DRBL => {
                if self.h2i_busy_reads > 0 { self.violations.push("host escreveu com a campainha ainda ocupada"); }
                self.h2i_drbl = v;
                // o firmware leva "uma leitura" para pegar a mensagem
                self.h2i_busy_reads = 1;
                self.on_host(v);
            }
            o if (HOST2ISH_MSG..HOST2ISH_MSG + 128).contains(&o) => self.h2i_msg[((o - HOST2ISH_MSG) / 4) as usize] = v,
            _ => {}
        }
    }
}
