//! **Cliente HID do ISH** ("HID sobre ISH"): o protocolo que corre por cima da conexão ISHTP com o cliente HID.
//!
//! Cada mensagem começa com um cabeçalho de 6 bytes: comando (bit 7 = resposta), número do dispositivo, status,
//! flags e tamanho do conteúdo (u16). Uma mensagem do firmware pode trazer várias destas em sequência.
//!
//! Sequência (a do Linux): lista os dispositivos (comando 33: um byte com a quantidade e 9 bytes por dispositivo:
//! número u32, classe, PID, VID), e para cada um pede o descritor HID (0) e o descritor de relatório (1). O
//! dispositivo cujo descritor tem o acelerômetro 3D é o escolhido: o driver lê a propriedade dele (2), liga o sensor e
//! o intervalo e escreve de volta (3, sem resposta). Daí em diante o firmware publica relatórios de entrada (5, ou a
//! lista 6). Se nada chegar, o driver pede o relatório (4) a cada 250 ms.
use crate::sensor::{Accel, Desc};
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const HDR: usize = 6;
pub const IS_RESPONSE: u8 = 0x80;
pub const GET_HID_DESCRIPTOR: u8 = 0;
pub const GET_REPORT_DESCRIPTOR: u8 = 1;
pub const GET_FEATURE_REPORT: u8 = 2;
pub const SET_FEATURE_REPORT: u8 = 3;
pub const GET_INPUT_REPORT: u8 = 4;
pub const PUBLISH_INPUT_REPORT: u8 = 5;
pub const PUBLISH_INPUT_REPORT_LIST: u8 = 6;
pub const DM_ENUM_DEVICES: u8 = 33;

/// Intervalo pedido ao acelerômetro (ms).
pub const INTERVAL_MS: u32 = 100;
const T_REQ_MS: u64 = 3_000;
const ENUM_TRIES: u32 = 10;
const NO_INPUT_MS: u64 = 1_500;
const POLL_MS: u64 = 250;
const LOG_MAX: usize = 160;

pub fn note(log: &mut Vec<String>, now: u64, s: String) {
    if log.len() >= LOG_MAX { log.drain(..LOG_MAX / 4); }
    log.push(format!("{} ms: {}", now, s));
}

/// Cabeçalho + conteúdo.
pub fn msg(cmd: u8, dev: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = alloc::vec![cmd, dev, 0, 0, 0, 0];
    m.extend_from_slice(payload);
    m
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevInfo { pub id: u32, pub class: u8, pub pid: u16, pub vid: u16 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample { pub x: f32, pub y: f32, pub z: f32, pub at: u64 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State { Idle, Enum, HidDesc(usize), ReportDesc(usize), GetFeature, Running, NoSensor }

pub struct HidClient {
    pub state: State,
    pub devices: Vec<DevInfo>,
    sent_at: u64,
    tries: u32,
    out: VecDeque<Vec<u8>>,
    pub accel: Option<Accel>,
    /// Dispositivo (número do firmware) que tem o acelerômetro.
    pub accel_dev: Option<u8>,
    pub sample: Option<Sample>,
    pub samples: u32,
    pub reports_other: u32,
    pub bad: u32,
    running_since: u64,
    last_poll: u64,
    pub polling: bool,
    /// Descritores de relatório recebidos (dispositivo, tamanho) e o descritor do acelerômetro (diagnóstico).
    pub descs: Vec<(u8, usize)>,
    pub accel_desc: Vec<u8>,
}

impl Default for HidClient { fn default() -> Self { HidClient::new() } }

impl HidClient {
    pub fn new() -> HidClient {
        HidClient { state: State::Idle, devices: Vec::new(), sent_at: 0, tries: 0, out: VecDeque::new(), accel: None, accel_dev: None, sample: None, samples: 0, reports_other: 0, bad: 0, running_since: 0, last_poll: 0, polling: false, descs: Vec::new(), accel_desc: Vec::new() }
    }
    pub fn take_out(&mut self) -> Option<Vec<u8>> { self.out.pop_front() }
    fn send(&mut self, m: Vec<u8>, now: u64) { self.out.push_back(m); self.sent_at = now; }

    /// A conexão ISHTP abriu: começa pela lista de dispositivos.
    pub fn connected(&mut self, now: u64, log: &mut Vec<String>) {
        self.state = State::Enum;
        self.tries = 1;
        self.send(msg(DM_ENUM_DEVICES, 0, &[]), now);
        note(log, now, "HID: pedindo a lista de dispositivos".into());
    }

    pub fn tick(&mut self, now: u64, log: &mut Vec<String>) {
        let late = now.saturating_sub(self.sent_at) > T_REQ_MS && self.out.is_empty();
        match self.state.clone() {
            State::Enum if late => {
                if self.tries >= ENUM_TRIES { note(log, now, "HID: o firmware não respondeu à lista de dispositivos".into()); self.state = State::NoSensor; return; }
                self.tries += 1;
                self.send(msg(DM_ENUM_DEVICES, 0, &[]), now);
            }
            State::HidDesc(i) | State::ReportDesc(i) if late => {
                note(log, now, format!("HID: dispositivo {} não respondeu ao descritor; pulando", i));
                self.next_device(i + 1, now, log);
            }
            State::GetFeature if late => {
                // sem resposta: monta a propriedade do zero
                note(log, now, "HID: propriedade do acelerômetro não veio; ligando com os valores padrão".into());
                self.set_feature(&[], now, log);
            }
            State::Running => {
                let quiet = now.saturating_sub(self.sample.map_or(self.running_since, |s| s.at)) > NO_INPUT_MS;
                if quiet && !self.polling { self.polling = true; note(log, now, "HID: o acelerômetro não publica sozinho; pedindo o relatório a cada 250 ms".into()); }
                if self.polling && now.saturating_sub(self.last_poll) >= POLL_MS && self.out.is_empty() {
                    if let (Some(a), Some(dev)) = (self.accel.as_ref(), self.accel_dev) {
                        let id = a.report_id;
                        self.last_poll = now;
                        self.send(msg(GET_INPUT_REPORT, dev, &[id]), now);
                    }
                }
            }
            _ => {}
        }
    }

    fn next_device(&mut self, i: usize, now: u64, log: &mut Vec<String>) {
        if self.accel.is_some() { return; }
        match self.devices.get(i) {
            Some(d) => { let id = d.id as u8; self.state = State::HidDesc(i); self.send(msg(GET_HID_DESCRIPTOR, id, &[]), now); }
            None => { note(log, now, format!("HID: nenhum dos {} dispositivo(s) tem acelerômetro", self.devices.len())); self.state = State::NoSensor; }
        }
    }

    fn set_feature(&mut self, current: &[u8], now: u64, log: &mut Vec<String>) {
        let (Some(a), Some(dev)) = (self.accel.as_ref(), self.accel_dev) else { return };
        let rep = a.configure(current, INTERVAL_MS);
        note(log, now, format!("HID: ligando o acelerômetro (energia {}, relato {}, intervalo {}): propriedade {:02x?}",
            if a.power.is_some() { "D0" } else { "-" }, if a.reporting.is_some() { "todos" } else { "-" }, if a.interval.is_some() { "100 ms" } else { "-" }, rep));
        self.send(msg(SET_FEATURE_REPORT, dev, &rep), now);
        self.state = State::Running;
        self.running_since = now;
    }

    /// Uma mensagem completa do firmware (pode ter várias mensagens HID em sequência).
    pub fn on_message(&mut self, m: &[u8], now: u64, log: &mut Vec<String>) {
        let mut pos = 0;
        while pos + HDR <= m.len() {
            let (cmd, dev, status) = (m[pos], m[pos + 1], m[pos + 2]);
            let size = u16::from_le_bytes([m[pos + 4], m[pos + 5]]) as usize;
            let end = (pos + HDR + size).min(m.len());
            if pos + HDR + size > m.len() { self.bad += 1; }
            let p = &m[pos + HDR..end];
            self.on_one(cmd, dev, status, p, now, log);
            pos = pos + HDR + size;
        }
    }

    fn on_one(&mut self, cmd: u8, dev: u8, status: u8, p: &[u8], now: u64, log: &mut Vec<String>) {
        let resp = cmd & IS_RESPONSE != 0;
        match (cmd & 0x7F, self.state.clone()) {
            (DM_ENUM_DEVICES, State::Enum) if resp => {
                let n = p.first().copied().unwrap_or(0) as usize;
                self.devices = p[1.min(p.len())..].chunks_exact(9).take(n).map(|c| DevInfo { id: u32::from_le_bytes([c[0], c[1], c[2], c[3]]), class: c[4], pid: u16::from_le_bytes([c[5], c[6]]), vid: u16::from_le_bytes([c[7], c[8]]) }).collect();
                let list: Vec<String> = self.devices.iter().map(|d| format!("#{} {:04X}:{:04X} classe {}", d.id, d.vid, d.pid, d.class)).collect();
                note(log, now, format!("HID: {} dispositivo(s): {}{}", self.devices.len(), list.join(", "), if status != 0 { format!(" (status {})", status) } else { String::new() }));
                self.next_device(0, now, log);
            }
            (GET_HID_DESCRIPTOR, State::HidDesc(i)) if resp => {
                let id = self.devices.get(i).map_or(dev, |d| d.id as u8);
                self.state = State::ReportDesc(i);
                self.send(msg(GET_REPORT_DESCRIPTOR, id, &[]), now);
            }
            (GET_REPORT_DESCRIPTOR, State::ReportDesc(i)) if resp => {
                let id = self.devices.get(i).map_or(dev, |d| d.id as u8);
                self.descs.push((id, p.len()));
                let d = Desc::parse(p);
                match Accel::find(&d) {
                    Some(a) => {
                        note(log, now, format!("HID: dispositivo #{}: descritor de {} bytes com o ACELERÔMETRO 3D (relatório {}, entrada {} bytes, propriedade {} de {} bytes; X {} bits exp {})",
                            id, p.len(), a.report_id, a.input_len, a.feature_id, a.feature_len, a.x.size, a.x.exp));
                        let fid = a.feature_id;
                        self.accel = Some(a);
                        self.accel_dev = Some(id);
                        self.accel_desc = p.to_vec();
                        self.state = State::GetFeature;
                        self.send(msg(GET_FEATURE_REPORT, id, &[fid]), now);
                    }
                    None => {
                        note(log, now, format!("HID: dispositivo #{}: descritor de {} bytes ({} campos), sem acelerômetro", id, p.len(), d.fields.len()));
                        self.next_device(i + 1, now, log);
                    }
                }
            }
            (GET_FEATURE_REPORT, State::GetFeature) if resp && Some(dev) == self.accel_dev => {
                note(log, now, format!("HID: propriedade atual do acelerômetro: {:02x?}", p));
                self.set_feature(p, now, log);
            }
            (PUBLISH_INPUT_REPORT, _) | (GET_INPUT_REPORT, _) => self.input(dev, p, now),
            (PUBLISH_INPUT_REPORT_LIST, _) if p.len() >= 4 => {
                // total u16, quantidade, flags; depois cada um: tamanho u16 + cabeçalho HID + relatório
                let n = p[2] as usize;
                let mut q = 4;
                for _ in 0..n {
                    if q + 2 > p.len() { break; }
                    let len = u16::from_le_bytes([p[q], p[q + 1]]) as usize;
                    let e = (q + 2 + len).min(p.len());
                    if len >= HDR && q + 2 + HDR <= e { let d2 = p[q + 3]; let r = &p[q + 2 + HDR..e]; self.input(d2, r, now); }
                    q += 2 + len;
                }
            }
            _ => {}
        }
    }

    fn input(&mut self, dev: u8, report: &[u8], now: u64) {
        if Some(dev) != self.accel_dev { self.reports_other += 1; return; }
        match self.accel.as_ref().and_then(|a| a.read(report)) {
            Some((x, y, z)) => { self.sample = Some(Sample { x, y, z, at: now }); self.samples += 1; }
            None => self.reports_other += 1,
        }
    }
}
