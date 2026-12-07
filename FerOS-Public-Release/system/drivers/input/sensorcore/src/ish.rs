//! **Intel ISH**: IPC por registradores e transporte ISHTP (lado do host).
//!
//! O ISH é um processador do chipset com firmware próprio. A conversa com ele é feita por dois conjuntos de
//! registradores na BAR0: uma **campainha** de cada lado (bit 31 = ocupado; bits 0..9 = tamanho; 10..13 = protocolo;
//! 16..19 = comando de gerência) e 32 registradores de mensagem (128 bytes). Quem escreve a mensagem toca a campainha;
//! quem lê a esvazia (escreve 0) quando terminou. Este driver não usa interrupção: consulta a campainha a cada volta do
//! laço da GUI (o acelerômetro manda ~10 relatórios por segundo; cada um cabe numa mensagem).
//!
//! Partida (a mesma ordem do driver do Linux): marca "host pronto" (HOST_COMM bit 7), acorda o firmware (RMP2 = 1 e
//! uma mensagem vazia na campainha) e espera o firmware **avisar um reset** (gerência 3, com um número). O host
//! responde com o mesmo número (gerência 4), espera o firmware dizer que está de pé (FWSTS bits 0 e 1) e começa o
//! ISHTP. Se o firmware não avisar em 10 s (ele já pode ter feito isso antes de o FerOS subir), o host pede o reset.
//!
//! ISHTP: cada mensagem IPC de protocolo 1 começa com um cabeçalho de 4 bytes (cliente do firmware, cliente do host,
//! tamanho, "última parte"). Endereços 0/0 são mensagens de barramento (HBM): versão, enumeração dos clientes do
//! firmware, propriedades (o GUID diz o que cada um é), conexão e créditos. Um cliente só manda uma mensagem quando
//! o outro lado lhe deu um crédito (controle de fluxo); mensagens grandes vão em partes de até 124 bytes.
//!
//! Sem DMA: o Linux também não liga o DMA do ISHTP por padrão (`ishtp_use_dma = 0`), e o firmware manda tudo pelos
//! registradores.
use crate::hidc::HidClient;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Acesso aos registradores da BAR0 do ISH (32 bits).
pub trait Regs {
    fn rd(&mut self, off: u32) -> u32;
    fn wr(&mut self, off: u32, v: u32);
}

// ───── registradores (Sunrise Point-LP / "BXT" no Linux) ─────
pub const PIMR: u32 = 0x08;
pub const PISR: u32 = 0x0C;
pub const FWSTS: u32 = 0x34;
pub const HOST_COMM: u32 = 0x38;
pub const HOST2ISH_DRBL: u32 = 0x48;
pub const ISH2HOST_DRBL: u32 = 0x54;
pub const ISH2HOST_MSG: u32 = 0x60;
pub const HOST2ISH_MSG: u32 = 0xE0;
pub const RMP2: u32 = 0x368;

pub const BUSY: u32 = 1 << 31;
pub const HOSTCOMM_READY: u32 = 1 << 7;
/// FWSTS: firmware de pé (ILUP) e ISHTP pronto.
pub const FWSTS_ILUP: u32 = 1 << 0;
pub const FWSTS_ISHTP_UP: u32 = 1 << 1;
/// Tamanho máximo do conteúdo de uma mensagem IPC (32 registradores).
pub const IPC_MAX: usize = 128;
/// Conteúdo de um fragmento ISHTP (128 menos o cabeçalho de 4 bytes).
pub const FRAG_MAX: usize = IPC_MAX - 4;

pub const PROTO_ISHTP: u32 = 1;
pub const PROTO_MNG: u32 = 3;
pub const MNG_RESET_NOTIFY: u32 = 3;
pub const MNG_RESET_NOTIFY_ACK: u32 = 4;

// ───── HBM ─────
pub const HBM_START_REQ: u8 = 0x01;
pub const HBM_START_RES: u8 = 0x81;
pub const HBM_STOP_REQ: u8 = 0x02;
pub const HBM_FW_STOP_REQ: u8 = 0x03;
pub const HBM_ENUM_REQ: u8 = 0x04;
pub const HBM_ENUM_RES: u8 = 0x84;
pub const HBM_PROPS_REQ: u8 = 0x05;
pub const HBM_PROPS_RES: u8 = 0x85;
pub const HBM_CONNECT_REQ: u8 = 0x06;
pub const HBM_CONNECT_RES: u8 = 0x86;
pub const HBM_DISCONNECT_REQ: u8 = 0x07;
pub const HBM_DISCONNECT_RES: u8 = 0x87;
pub const HBM_FLOW_CONTROL: u8 = 0x08;

/// GUID do cliente "HID sobre ISH" (33AECD58-B679-4E54-9BD9-A04D34F0C226), na ordem dos bytes no fio.
pub const HID_GUID: [u8; 16] = [0x58, 0xCD, 0xAE, 0x33, 0x79, 0xB6, 0x54, 0x4E, 0x9B, 0xD9, 0xA0, 0x4D, 0x34, 0xF0, 0xC2, 0x26];
/// Endereço do nosso lado na conexão com o cliente HID (o 0 é do barramento).
pub const HOST_ADDR: u8 = 1;

/// Campainha de uma mensagem ISHTP com `len` bytes (cabeçalho incluído).
pub fn drbl(len: usize, proto: u32) -> u32 { BUSY | (proto & 0xF) << 10 | (len as u32 & 0x3FF) }
pub fn drbl_mng(cmd: u32, len: usize) -> u32 { BUSY | PROTO_MNG << 10 | (cmd & 0xF) << 16 | (len as u32 & 0x3FF) }
/// Cabeçalho ISHTP: cliente do firmware, cliente do host, tamanho, última parte.
pub fn ishtp_hdr(fw: u8, host: u8, len: usize, last: bool) -> u32 { fw as u32 | (host as u32) << 8 | (len as u32 & 0x1FF) << 16 | (last as u32) << 31 }

/// Propriedades de um cliente do firmware.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FwClient { pub addr: u8, pub guid: [u8; 16], pub version: u8, pub max_msg: u32 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Ainda não começou.
    Idle,
    /// Esperando o firmware avisar o reset (depois de acordá-lo).
    WaitReset,
    /// O host pediu o reset e espera a confirmação.
    WaitAck,
    /// Reset confirmado: esperando FWSTS dizer que o firmware está de pé.
    WaitFwReady,
    /// Firmware de pé: 300 ms de folga antes do ISHTP (como o Linux).
    Settle,
    HbmStart,
    Enum,
    Props,
    Connect,
    /// Conectado ao cliente HID.
    Running,
    /// Desistiu (o motivo fica no diagnóstico).
    Failed(String),
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats { pub rx: u32, pub tx: u32, pub bad: u32, pub resets: u32, pub client_msgs: u32, pub credits_in: u32, pub credits_out: u32 }

const T_RESET_MS: u64 = 10_000;
const T_ACK_MS: u64 = 2_000;
const T_FW_READY_MS: u64 = 2_000;
const T_SETTLE_MS: u64 = 300;
const T_HBM_MS: u64 = 3_000;

pub struct Ish {
    pub phase: Phase,
    since: u64,
    tx: VecDeque<(u32, Vec<u8>)>,
    clients: Vec<FwClient>,
    map: [u8; 32],
    next_prop: usize,
    /// Cliente HID do firmware e se ele nos deu crédito para mandar uma mensagem.
    hid_fw: Option<u8>,
    credit: bool,
    frag: Vec<u8>,
    host_reset_tried: bool,
    pub hid: HidClient,
    pub stats: Stats,
    pub log: Vec<String>,
    /// Último FWSTS lido (diagnóstico).
    pub fwsts: u32,
}

impl Default for Ish { fn default() -> Self { Ish::new() } }

impl Ish {
    pub fn new() -> Ish {
        Ish { phase: Phase::Idle, since: 0, tx: VecDeque::new(), clients: Vec::new(), map: [0; 32], next_prop: 0, hid_fw: None, credit: false, frag: Vec::new(), host_reset_tried: false, hid: HidClient::new(), stats: Stats::default(), log: Vec::new(), fwsts: 0 }
    }
    pub fn note(&mut self, now: u64, s: String) { crate::hidc::note(&mut self.log, now, s); }
    fn go(&mut self, p: Phase, now: u64) { self.phase = p; self.since = now; }
    fn fail(&mut self, now: u64, why: String) { self.note(now, format!("FALHOU: {}", why)); self.go(Phase::Failed(why), now); }
    pub fn clients(&self) -> &[FwClient] { &self.clients }
    pub fn running(&self) -> bool { self.phase == Phase::Running }

    /// Uma volta: lê o que o firmware mandou, cuida dos prazos, fala com o cliente HID e escreve o que estiver na fila.
    pub fn poll<R: Regs>(&mut self, r: &mut R, now: u64) {
        if self.phase == Phase::Idle { self.start(r, now); }
        if matches!(self.phase, Phase::Failed(_)) { return; }
        // até 8 mensagens por volta (um relatório de sensor por mensagem; a partida manda algumas seguidas)
        for _ in 0..8 {
            let d = r.rd(ISH2HOST_DRBL);
            if d & BUSY == 0 { break; }
            self.receive(r, d, now);
        }
        self.timers(r, now);
        if self.phase == Phase::Running {
            self.hid.tick(now, &mut self.log);
            if self.credit {
                if let Some(m) = self.hid.take_out() { self.send_client(&m); }
            }
        }
        self.flush(r);
    }

    fn start<R: Regs>(&mut self, r: &mut R, now: u64) {
        let comm = r.rd(HOST_COMM);
        r.wr(HOST_COMM, comm | HOSTCOMM_READY);
        // acorda o firmware: RMP2 e uma mensagem vazia (só o bit de ocupado) na campainha
        r.wr(RMP2, 1);
        r.wr(HOST2ISH_DRBL, BUSY);
        self.fwsts = r.rd(FWSTS);
        let f = self.fwsts;
        self.note(now, format!("host pronto e firmware acordado; FWSTS {:#010x} (de pé {}, ISHTP {}); esperando o aviso de reset do firmware", f, f & FWSTS_ILUP != 0, f & FWSTS_ISHTP_UP != 0));
        self.go(Phase::WaitReset, now);
    }

    fn receive<R: Regs>(&mut self, r: &mut R, d: u32, now: u64) {
        let len = (d & 0x3FF) as usize;
        let proto = (d >> 10) & 0xF;
        self.stats.rx += 1;
        let mut buf = [0u8; IPC_MAX];
        let ok = len <= IPC_MAX;
        if ok {
            for i in 0..len.div_ceil(4) { buf[i * 4..i * 4 + 4].copy_from_slice(&r.rd(ISH2HOST_MSG + 4 * i as u32).to_le_bytes()); }
        }
        // esvazia a campainha: o firmware pode mandar a próxima
        r.wr(ISH2HOST_DRBL, 0);
        let _ = r.rd(FWSTS);
        if !ok { self.stats.bad += 1; self.note(now, format!("mensagem com tamanho {} (máximo {})", len, IPC_MAX)); return; }
        let m = &buf[..len];
        match proto {
            PROTO_MNG => self.on_mng(r, (d >> 16) & 0xF, m, now),
            PROTO_ISHTP if len >= 4 => {
                let h = u32::from_le_bytes([m[0], m[1], m[2], m[3]]);
                let (fw, host, n, last) = (h as u8, (h >> 8) as u8, ((h >> 16) & 0x1FF) as usize, h >> 31 != 0);
                if 4 + n > len { self.stats.bad += 1; self.note(now, format!("ISHTP: cabeçalho diz {} bytes, chegaram {}", n, len - 4)); return; }
                let p = &m[4..4 + n];
                if fw == 0 && host == 0 { self.on_hbm(p, now); } else { self.on_client(fw, host, p, last, now); }
            }
            _ => { self.stats.bad += 1; self.note(now, format!("protocolo IPC {} ignorado", proto)); }
        }
    }

    fn on_mng<R: Regs>(&mut self, r: &mut R, cmd: u32, m: &[u8], now: u64) {
        match cmd {
            MNG_RESET_NOTIFY => {
                let id = if m.len() >= 4 { u32::from_le_bytes([m[0], m[1], m[2], m[3]]) & 0xFFFF } else { 0 };
                self.stats.resets += 1;
                self.note(now, format!("firmware avisou reset (número {:#06x}); respondendo", id));
                // tudo o que estava na fila e as conexões morrem com o reset
                self.tx.clear();
                self.reset_transport();
                let comm = r.rd(HOST_COMM);
                r.wr(HOST_COMM, comm | HOSTCOMM_READY);
                self.tx.push_back((drbl_mng(MNG_RESET_NOTIFY_ACK, 4), id.to_le_bytes().to_vec()));
                self.go(Phase::WaitFwReady, now);
            }
            MNG_RESET_NOTIFY_ACK => {
                if self.phase == Phase::WaitAck { self.note(now, "firmware confirmou o reset pedido pelo host".into()); self.go(Phase::WaitFwReady, now); }
            }
            _ => {}
        }
    }

    fn reset_transport(&mut self) {
        self.clients.clear();
        self.map = [0; 32];
        self.next_prop = 0;
        self.hid_fw = None;
        self.credit = false;
        self.frag.clear();
        self.hid = HidClient::new();
    }

    fn timers<R: Regs>(&mut self, r: &mut R, now: u64) {
        let age = now.saturating_sub(self.since);
        match self.phase {
            Phase::WaitReset if age > T_RESET_MS => {
                if self.host_reset_tried { self.fail(now, "o firmware do ISH não respondeu ao reset".into()); return; }
                self.host_reset_tried = true;
                self.note(now, "o firmware não avisou reset em 10 s; o host pede o reset".into());
                self.tx.push_back((drbl_mng(MNG_RESET_NOTIFY, 4), 1u32.to_le_bytes().to_vec()));
                self.go(Phase::WaitAck, now);
            }
            Phase::WaitAck if age > T_ACK_MS => self.fail(now, "o firmware não confirmou o reset pedido pelo host".into()),
            Phase::WaitFwReady => {
                self.fwsts = r.rd(FWSTS);
                if self.fwsts & (FWSTS_ILUP | FWSTS_ISHTP_UP) == FWSTS_ILUP | FWSTS_ISHTP_UP {
                    self.note(now, format!("firmware de pé (FWSTS {:#010x})", self.fwsts));
                    self.go(Phase::Settle, now);
                } else if age > T_FW_READY_MS {
                    let f = self.fwsts;
                    self.fail(now, format!("o firmware não ficou pronto depois do reset (FWSTS {:#010x})", f));
                }
            }
            Phase::Settle if age >= T_SETTLE_MS => {
                // versão do HBM: 1.0
                self.send_hbm(&[HBM_START_REQ, 0, 0, 1]);
                self.go(Phase::HbmStart, now);
            }
            Phase::HbmStart | Phase::Enum | Phase::Props | Phase::Connect if age > T_HBM_MS => {
                let p = self.phase.clone();
                self.fail(now, format!("o firmware não respondeu ao ISHTP ({:?})", p));
            }
            _ => {}
        }
    }

    fn send_hbm(&mut self, p: &[u8]) {
        let mut m = Vec::with_capacity(4 + p.len());
        m.extend_from_slice(&ishtp_hdr(0, 0, p.len(), true).to_le_bytes());
        m.extend_from_slice(p);
        self.tx.push_back((drbl(m.len(), PROTO_ISHTP), m));
    }

    /// Mensagem para o cliente HID, em partes de até 124 bytes. Gasta o crédito que o firmware deu.
    fn send_client(&mut self, msg: &[u8]) {
        let Some(fw) = self.hid_fw else { return };
        let n = msg.len().div_ceil(FRAG_MAX).max(1);
        for (i, part) in msg.chunks(FRAG_MAX).enumerate() {
            let mut m = Vec::with_capacity(4 + part.len());
            m.extend_from_slice(&ishtp_hdr(fw, HOST_ADDR, part.len(), i + 1 == n).to_le_bytes());
            m.extend_from_slice(part);
            self.tx.push_back((drbl(m.len(), PROTO_ISHTP), m));
        }
        self.credit = false;
        self.stats.client_msgs += 1;
    }

    /// Escreve a próxima mensagem da fila se a campainha do firmware estiver livre (uma por vez).
    fn flush<R: Regs>(&mut self, r: &mut R) {
        for _ in 0..16 {
            if self.tx.is_empty() || r.rd(HOST2ISH_DRBL) & BUSY != 0 { return; }
            let (d, m) = self.tx.pop_front().unwrap();
            for (i, w) in m.chunks(4).enumerate() {
                let mut b = [0u8; 4];
                b[..w.len()].copy_from_slice(w);
                r.wr(HOST2ISH_MSG + 4 * i as u32, u32::from_le_bytes(b));
            }
            // a campainha por último: ela entrega a mensagem
            r.wr(HOST2ISH_DRBL, d);
            let _ = r.rd(FWSTS);
            self.stats.tx += 1;
        }
    }

    fn on_hbm(&mut self, p: &[u8], now: u64) {
        let Some(&cmd) = p.first() else { return };
        match cmd {
            HBM_START_RES if self.phase == Phase::HbmStart => {
                let ok = p.get(1).copied().unwrap_or(0) != 0;
                let (mi, ma) = (p.get(2).copied().unwrap_or(0), p.get(3).copied().unwrap_or(0));
                if !ok { self.fail(now, format!("o firmware não aceita o HBM 1.0 (máximo {}.{})", ma, mi)); return; }
                self.note(now, format!("ISHTP iniciado (firmware aceita até HBM {}.{})", ma, mi));
                self.send_hbm(&[HBM_ENUM_REQ, 0, 0, 0]);
                self.go(Phase::Enum, now);
            }
            HBM_ENUM_RES if self.phase == Phase::Enum && p.len() >= 36 => {
                self.map.copy_from_slice(&p[4..36]);
                let n: u32 = self.map.iter().map(|b| b.count_ones()).sum();
                self.note(now, format!("{} cliente(s) no firmware", n));
                self.next_prop = 0;
                self.go(Phase::Props, now);
                self.next_props(now);
            }
            HBM_PROPS_RES if self.phase == Phase::Props && p.len() >= 4 + 28 => {
                let (addr, status) = (p[1], p[2]);
                if status == 0 {
                    let c = &p[4..];
                    let mut guid = [0u8; 16];
                    guid.copy_from_slice(&c[..16]);
                    let fc = FwClient { addr, guid, version: c[16], max_msg: u32::from_le_bytes([c[20], c[21], c[22], c[23]]) };
                    self.note(now, format!("cliente {}: {} versão {} mensagem até {} bytes{}", addr, guid_str(&guid), fc.version, fc.max_msg, if guid == HID_GUID { " (HID: os sensores)" } else { "" }));
                    self.clients.push(fc);
                } else {
                    self.note(now, format!("cliente {}: propriedades recusadas (status {})", addr, status));
                }
                self.next_prop = addr as usize + 1;
                self.since = now;
                self.next_props(now);
            }
            HBM_CONNECT_RES if self.phase == Phase::Connect && p.len() >= 4 => {
                let (fw, status) = (p[1], p[3]);
                if status != 0 { self.fail(now, format!("o cliente HID {} recusou a conexão (status {})", fw, status)); return; }
                self.note(now, format!("conectado ao cliente HID {}", fw));
                self.go(Phase::Running, now);
                // crédito para o firmware nos mandar a primeira mensagem
                self.give_credit();
                self.hid.connected(now, &mut self.log);
            }
            HBM_FLOW_CONTROL if p.len() >= 3 => {
                if Some(p[1]) == self.hid_fw && p[2] == HOST_ADDR { self.credit = true; self.stats.credits_in += 1; }
            }
            HBM_DISCONNECT_REQ if p.len() >= 3 => {
                self.note(now, format!("o firmware desconectou o cliente {}", p[1]));
                self.send_hbm(&[HBM_DISCONNECT_RES, p[1], p[2], 0]);
                if Some(p[1]) == self.hid_fw {
                    // reconecta (o cliente HID recomeça do zero)
                    self.credit = false;
                    self.frag.clear();
                    self.hid = HidClient::new();
                    self.send_hbm(&[HBM_CONNECT_REQ, p[1], HOST_ADDR, 0]);
                    self.go(Phase::Connect, now);
                }
            }
            HBM_FW_STOP_REQ => self.note(now, "o firmware pediu para parar o ISHTP".into()),
            _ => {}
        }
    }

    /// Pede as propriedades do próximo cliente da lista; depois do último, conecta ao cliente HID.
    fn next_props(&mut self, now: u64) {
        let next = (self.next_prop..256).find(|&i| self.map[i / 8] >> (i % 8) & 1 != 0);
        match next {
            Some(a) => self.send_hbm(&[HBM_PROPS_REQ, a as u8, 0, 0]),
            None => match self.clients.iter().find(|c| c.guid == HID_GUID).map(|c| c.addr) {
                Some(fw) => {
                    self.hid_fw = Some(fw);
                    self.send_hbm(&[HBM_CONNECT_REQ, fw, HOST_ADDR, 0]);
                    self.go(Phase::Connect, now);
                }
                None => self.fail(now, "o firmware do ISH não tem o cliente HID (sensores)".into()),
            },
        }
    }

    fn give_credit(&mut self) {
        let Some(fw) = self.hid_fw else { return };
        self.send_hbm(&[HBM_FLOW_CONTROL, fw, HOST_ADDR, 0, 0, 0, 0, 0]);
        self.stats.credits_out += 1;
    }

    fn on_client(&mut self, fw: u8, host: u8, p: &[u8], last: bool, now: u64) {
        if Some(fw) != self.hid_fw || host != HOST_ADDR || self.phase != Phase::Running { return; }
        if self.frag.len() + p.len() > 64 * 1024 { self.frag.clear(); self.stats.bad += 1; return; }
        self.frag.extend_from_slice(p);
        if !last { return; }
        let m = core::mem::take(&mut self.frag);
        self.hid.on_message(&m, now, &mut self.log);
        // mensagem consumida: crédito para a próxima
        self.give_credit();
    }
}

pub fn guid_str(g: &[u8; 16]) -> String {
    format!("{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15])
}
