//! Controlador SDHCI simulado com um cartão SD ou eMMC (para os testes). O controlador confere o que o driver faz
//! (energia e relógio ligados antes de comandos, bloco de 512 e contagem 1, largura do barramento igual à do cartão) e
//! os cartões seguem as máquinas de estado das especificações (identificação a no máximo 400 kHz, CMD55/ACMD41 no SD,
//! CMD1 no eMMC, RCA, seleção, EXT_CSD, SWITCH, endereçamento por setor).
use super::SdhciHw;
use std::boxed::Box;
use std::vec::Vec;

pub enum Resp { Short(u32), Long(u128) }

pub trait Card {
    /// `None` = o cartão não responde (o controlador sinaliza tempo esgotado).
    fn command(&mut self, idx: u8, arg: u32, clock_khz: u32) -> Option<Resp>;
    fn read_block(&mut self) -> [u8; 512];
    fn write_block(&mut self, data: &[u8; 512]);
    fn accepts_mv(&self, mv: u32) -> bool;
    fn bus_width(&self) -> u8;
    fn max_khz(&self) -> u32;
}

pub struct SimSdhci {
    pub version: u8,
    pub caps: u32,
    pub card: Option<Box<dyn Card>>,
    int: u16,
    err: u16,
    resp: [u32; 4],
    arg: u32,
    xfer_mode: u16,
    block_size: u16,
    block_count: u16,
    pub host_ctrl: u8,
    pub power: u8,
    pub clock: u16,
    buf: [u8; 512],
    pos: usize,
    mode: u8, // 0 parado, 1 lendo, 2 gravando
    pub time: u64,
    pub commands: Vec<(u8, u32)>,
    pub max_clock_seen: u32,
    /// C22.8: blocos que faltam na transferência atual; recusa vários blocos (cartão/controlador sem suporte).
    left: u16,
    pub refuse_multi: bool,
}

impl SimSdhci {
    pub fn new(version: u8, caps: u32, card: Option<Box<dyn Card>>) -> SimSdhci {
        SimSdhci { version, caps, card, int: 0, err: 0, resp: [0; 4], arg: 0, xfer_mode: 0, block_size: 0, block_count: 0, host_ctrl: 0, power: 0, clock: 0,
            buf: [0; 512], pos: 0, mode: 0, time: 0, commands: Vec::new(), max_clock_seen: 0, left: 0, refuse_multi: false }
    }
    pub fn clock_khz(&self) -> u32 {
        if self.clock & 4 == 0 { return 0; }
        let base = ((self.caps >> 8) & 0xFF) * 1000;
        if self.version >= 2 {
            let n = ((self.clock >> 8) & 0xFF) as u32 | (((self.clock >> 6) & 3) as u32) << 8;
            if n == 0 { base } else { base / (2 * n) }
        } else {
            let d = ((self.clock >> 8) & 0xFF) as u32;
            if d == 0 { base } else { base / (2 * d) }
        }
    }
    fn mv(&self) -> u32 { match (self.power >> 1) & 7 { 7 => 3300, 6 => 3000, 5 => 1800, _ => 0 } }
    fn fail(&mut self, e: u16) { self.int |= 1 << 15; self.err |= e; }

    fn run(&mut self, cmd: u16) {
        let idx = (cmd >> 8) as u8 & 0x3F;
        let data = cmd & (1 << 5) != 0;
        let kind = cmd & 3;
        self.commands.push((idx, self.arg));
        let khz = self.clock_khz();
        self.max_clock_seen = self.max_clock_seen.max(khz);
        let mv = self.mv();
        if self.power & 1 == 0 || khz == 0 { self.fail(1); return; }
        let Some(mut card) = self.card.take() else { self.fail(1); return; };
        let r = self.run_card(&mut *card, idx, data, kind, khz, mv);
        self.card = Some(card);
        r
    }
    fn run_card(&mut self, card: &mut dyn Card, idx: u8, data: bool, kind: u16, khz: u32, mv: u32) {
        if !card.accepts_mv(mv) { self.fail(1); return; }
        if khz > card.max_khz() { self.fail(1 << 1); return; } // CRC: rapido demais para o cartao
        match card.command(idx, self.arg, khz) {
            None => { self.fail(1); }
            Some(Resp::Short(v)) => { self.resp = [v, 0, 0, 0]; self.int |= 1; }
            Some(Resp::Long(v)) => {
                let s = v >> 8;
                self.resp = [s as u32, (s >> 32) as u32, (s >> 64) as u32, (s >> 96) as u32];
                self.int |= 1;
            }
        }
        if self.int & (1 << 15) != 0 { return; }
        if data {
            let multi = self.xfer_mode & 0x20 != 0;
            assert_eq!(self.block_size & 0xFFF, 512);
            if multi {
                assert!(self.xfer_mode & 0x02 != 0 && self.xfer_mode & 0x0C == 0x04, "varios blocos: contagem + CMD12 automatico");
                assert!(self.block_count > 1 && matches!(idx, 18 | 25), "CMD18/25 com contagem");
                if self.refuse_multi { self.fail(1 << 5); return; }
            } else { assert_eq!(self.block_count, 1, "um bloco por comando sem o bit de varios blocos"); }
            self.left = self.block_count;
            let width = if self.host_ctrl & 2 != 0 { 4 } else { 1 };
            if width != card.bus_width() { self.fail(1 << 5); return; } // CRC dos dados: larguras diferentes
            if self.xfer_mode & 0x10 != 0 { self.buf = card.read_block(); self.pos = 0; self.mode = 1; self.int |= 1 << 5; }
            else { self.pos = 0; self.mode = 2; self.int |= 1 << 4; }
        } else if kind == 3 {
            self.int |= 1 << 1; // R1b: fim da ocupacao
        }
    }
}

impl SimSdhci {
    /// Fim de um bloco: o próximo fica pronto, ou a transferência acaba (com o CMD12 automático se pedido).
    fn block_end(&mut self) {
        self.left = self.left.saturating_sub(1);
        if self.left > 0 {
            self.pos = 0;
            if self.mode == 1 { self.buf = self.card.as_mut().unwrap().read_block(); self.int |= 1 << 5; } else { self.int |= 1 << 4; }
            return;
        }
        self.mode = 0;
        if self.xfer_mode & 0x20 != 0 && self.xfer_mode & 0x0C == 0x04 { self.commands.push((12, 0)); if let Some(c) = self.card.as_mut() { c.command(12, 0, 400); } }
        self.int |= 1 << 1;
    }
}

impl SdhciHw for SimSdhci {
    fn r8(&mut self, off: usize) -> u8 {
        match off { 0x28 => self.host_ctrl, 0x29 => self.power, 0x2F => 0, _ => 0 }
    }
    fn r16(&mut self, off: usize) -> u16 {
        match off {
            0x2C => if self.clock & 1 != 0 { self.clock | 2 } else { self.clock },
            0x30 => self.int,
            0x32 => self.err,
            0xFE => self.version as u16,
            _ => 0,
        }
    }
    fn r32(&mut self, off: usize) -> u32 {
        match off {
            0x10 => self.resp[0], 0x14 => self.resp[1], 0x18 => self.resp[2], 0x1C => self.resp[3],
            0x20 => {
                assert_eq!(self.mode, 1, "leitura da porta de dados sem transferencia");
                let v = u32::from_le_bytes(self.buf[self.pos..self.pos + 4].try_into().unwrap());
                self.pos += 4;
                if self.pos == 512 { self.block_end(); }
                v
            }
            0x24 => 0,
            0x40 => self.caps,
            _ => 0,
        }
    }
    fn w8(&mut self, off: usize, v: u8) {
        match off {
            0x28 => self.host_ctrl = v,
            0x29 => self.power = v,
            0x2F => if v & 1 != 0 { self.int = 0; self.err = 0; self.host_ctrl = 0; self.power = 0; self.clock = 0; self.mode = 0; } else if v & 4 != 0 { self.mode = 0; },
            _ => {}
        }
    }
    fn w16(&mut self, off: usize, v: u16) {
        match off {
            0x04 => self.block_size = v,
            0x06 => self.block_count = v,
            0x0C => self.xfer_mode = v,
            0x0E => self.run(v),
            0x2C => self.clock = v,
            0x30 => self.int &= !v,
            0x32 => { self.err &= !v; if self.err == 0 { self.int &= !(1 << 15); } }
            _ => {}
        }
    }
    fn w32(&mut self, off: usize, v: u32) {
        match off {
            0x08 => self.arg = v,
            0x20 => {
                assert_eq!(self.mode, 2, "gravacao na porta de dados sem transferencia");
                self.buf[self.pos..self.pos + 4].copy_from_slice(&v.to_le_bytes());
                self.pos += 4;
                if self.pos == 512 { let b = self.buf; if let Some(c) = self.card.as_mut() { c.write_block(&b); } self.block_end(); }
            }
            _ => {}
        }
    }
    fn now_ms(&mut self) -> u64 { self.time += 1; self.time }
}

/// Estados do cartão (os mesmos números do campo CURRENT_STATE do estado R1).
const IDLE: u32 = 0; const READY: u32 = 1; const IDENT: u32 = 2; const STBY: u32 = 3; const TRAN: u32 = 4;

pub struct SdCard { pub data: Vec<u8>, state: u32, app: bool, polls: u32, rca: u16, width: u8, pending: Option<(bool, usize)>, pub hc: bool }
impl SdCard {
    pub fn new(sectors: usize) -> SdCard { SdCard { data: std::vec![0; sectors * 512], state: IDLE, app: false, polls: 0, rca: 0x4567, width: 1, pending: None, hc: true } }
    fn status(&self) -> u32 { self.state << 9 | 1 << 8 }
    fn cid() -> u128 { (0x03u128 << 120) | (0x5344u128 << 104) | (u128::from_be_bytes(*b"\0\0\0\0\0\0\0\0\0\0\0SIM64") & 0xFF_FFFF_FFFF) << 64 | 1 }
    fn csd(&self) -> u128 { let c = (self.data.len() / 512 / 1024 - 1) as u128; (1u128 << 126) | (c << 48) | 1 }
}
impl Card for SdCard {
    fn command(&mut self, idx: u8, arg: u32, khz: u32) -> Option<Resp> {
        if self.state < STBY && khz > 400 && idx != 0 { return None; } // identificacao: no maximo 400 kHz
        if core::mem::take(&mut self.app) {
            return match idx {
                41 if self.state <= READY => {
                    self.polls += 1;
                    let busy = self.polls >= 3;
                    if busy { self.state = READY; }
                    Some(Resp::Short(0x00FF_8000 | if busy { 1 << 31 } else { 0 } | if busy && self.hc && arg & (1 << 30) != 0 { 1 << 30 } else { 0 }))
                }
                6 if self.state == TRAN => { self.width = if arg & 3 == 2 { 4 } else { 1 }; Some(Resp::Short(self.status())) }
                _ => None,
            };
        }
        match idx {
            0 => { self.state = IDLE; self.polls = 0; self.width = 1; Some(Resp::Short(0)) }
            8 if self.state == IDLE => Some(Resp::Short(arg & 0xFFF)),
            55 => { self.app = true; Some(Resp::Short(self.status() | 1 << 5)) }
            2 if self.state == READY => { self.state = IDENT; Some(Resp::Long(Self::cid())) }
            3 if self.state == IDENT || self.state == STBY => { self.state = STBY; Some(Resp::Short((self.rca as u32) << 16 | 0x0500)) }
            9 if self.state == STBY && (arg >> 16) as u16 == self.rca => Some(Resp::Long(self.csd())),
            7 if (arg >> 16) as u16 == self.rca => { self.state = TRAN; Some(Resp::Short(self.status())) }
            13 | 16 => Some(Resp::Short(self.status())),
            17 | 24 | 18 | 25 if self.state == TRAN => {
                let s = arg as usize;
                if (s + 1) * 512 > self.data.len() { return Some(Resp::Short(self.status() | 1 << 31)); }
                self.pending = Some((idx == 17 || idx == 18, s));
                Some(Resp::Short(self.status()))
            }
            12 => { self.pending = None; Some(Resp::Short(self.status())) }
            _ => None,
        }
    }
    fn read_block(&mut self) -> [u8; 512] { let (r, s) = self.pending.unwrap(); self.pending = Some((r, s + 1)); self.data[s * 512..s * 512 + 512].try_into().unwrap() }
    fn write_block(&mut self, d: &[u8; 512]) { let (r, s) = self.pending.unwrap(); self.pending = Some((r, s + 1)); self.data[s * 512..s * 512 + 512].copy_from_slice(d); }
    fn accepts_mv(&self, mv: u32) -> bool { mv >= 2700 }
    fn bus_width(&self) -> u8 { self.width }
    fn max_khz(&self) -> u32 { 25_000 }
}

pub struct EmmcCard { pub data: Vec<u8>, pub ext: [u8; 512], state: u32, polls: u32, rca: u16, pending: Option<(bool, usize)>, ext_read: bool, switch_err: bool }
impl EmmcCard {
    pub fn new(sectors: usize, hs52: bool) -> EmmcCard {
        let mut ext = [0u8; 512];
        ext[212..216].copy_from_slice(&(sectors as u32).to_le_bytes());
        ext[196] = if hs52 { 0x03 } else { 0x01 }; // CARD_TYPE: 26 MHz (+ 52 MHz)
        ext[192] = 8; // EXT_CSD_REV (eMMC 5.1)
        EmmcCard { data: std::vec![0; sectors * 512], ext, state: IDLE, polls: 0, rca: 0, pending: None, ext_read: false, switch_err: false }
    }
    fn status(&self) -> u32 { self.state << 9 | 1 << 8 | if self.switch_err { 1 << 7 } else { 0 } }
    fn cid() -> u128 { (0x45u128 << 120) | (u128::from_be_bytes(*b"\0\0\0\0\0\0\0\0\0\0SIMMC1") & 0xFFFF_FFFF_FFFF) << 56 | 1 }
}
impl Card for EmmcCard {
    fn command(&mut self, idx: u8, arg: u32, khz: u32) -> Option<Resp> {
        if self.state < STBY && khz > 400 && idx != 0 { return None; }
        match idx {
            0 => { self.state = IDLE; self.polls = 0; self.ext[183] = 0; self.ext[185] = 0; Some(Resp::Short(0)) }
            1 if self.state <= READY => {
                assert!(arg & 0x00FF_8080 != 0, "janela de tensao vazia");
                self.polls += 1;
                let busy = self.polls >= 2;
                if busy { self.state = READY; }
                Some(Resp::Short(0x00FF_8080 | 2 << 29 | if busy { 1 << 31 } else { 0 }))
            }
            55 => Some(Resp::Short(self.status() | 1 << 5)),      // o MMC tambem conhece o APP_CMD...
            2 if self.state == READY => { self.state = IDENT; Some(Resp::Long(Self::cid())) }
            3 if self.state == IDENT => { self.rca = (arg >> 16) as u16; self.state = STBY; Some(Resp::Short(self.status())) }
            9 if self.state == STBY && (arg >> 16) as u16 == self.rca => Some(Resp::Long((4u128 << 122) | (0xFFFu128 << 62) | 1)),
            7 if (arg >> 16) as u16 == self.rca => { self.state = TRAN; Some(Resp::Short(self.status())) }
            8 if self.state == TRAN => { self.ext_read = true; Some(Resp::Short(self.status())) }
            6 if self.state == TRAN => {
                let (mode, index, value) = ((arg >> 24) & 3, ((arg >> 16) & 0xFF) as usize, ((arg >> 8) & 0xFF) as u8);
                self.switch_err = !(mode == 3 && matches!(index, 183 | 185) && value <= 2);
                if !self.switch_err {
                    if index == 185 && value == 1 && self.ext[196] & 2 == 0 { self.switch_err = true; } else { self.ext[index] = value; }
                }
                Some(Resp::Short(self.status()))
            }
            13 => { let s = self.status(); self.switch_err = false; Some(Resp::Short(s)) }
            16 => Some(Resp::Short(self.status())),
            17 | 24 | 18 | 25 if self.state == TRAN => {
                let s = arg as usize;
                if (s + 1) * 512 > self.data.len() { return Some(Resp::Short(self.status() | 1 << 31)); }
                self.pending = Some((idx == 17 || idx == 18, s));
                Some(Resp::Short(self.status()))
            }
            12 => { self.pending = None; Some(Resp::Short(self.status())) }
            _ => None, // inclusive CMD8 ocioso (nao e SD) e ACMD41
        }
    }
    fn read_block(&mut self) -> [u8; 512] {
        if core::mem::take(&mut self.ext_read) { return self.ext; }
        let (r, s) = self.pending.unwrap(); self.pending = Some((r, s + 1)); self.data[s * 512..s * 512 + 512].try_into().unwrap()
    }
    fn write_block(&mut self, d: &[u8; 512]) { let (r, s) = self.pending.unwrap(); self.pending = Some((r, s + 1)); self.data[s * 512..s * 512 + 512].copy_from_slice(d); }
    fn accepts_mv(&self, mv: u32) -> bool { mv == 1800 || mv >= 2700 }
    fn bus_width(&self) -> u8 { match self.ext[183] { 1 => 4, 2 => 8, _ => 1 } }
    fn max_khz(&self) -> u32 { if self.ext[185] == 1 { 52_000 } else { 26_000 } }
}
