//! Protocolo I2C-HID (Microsoft, v1.00): descritor HID, reset, power-on, descritor de relatorio e leitura de relatorios de entrada.
use crate::dw::{Bus, Dw, Err};
use crate::hid::{Layout, Pointer, Tracker};
use alloc::string::String;
use alloc::vec::Vec;

/// Registradores onde os paineis costumam pôr o descritor HID (o certo vem da ACPI, que o Fer ainda nao le).
pub const DESC_CANDIDATES: [u16; 4] = [0x0001, 0x0020, 0x0000, 0x0100];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HidDesc {
    pub bcd: u16,
    pub report_desc_len: u16,
    pub report_desc_reg: u16,
    pub input_reg: u16,
    pub max_input: u16,
    pub command_reg: u16,
    pub data_reg: u16,
    pub vendor: u16,
    pub product: u16,
    pub version: u16,
}

fn le16(b: &[u8], i: usize) -> u16 { u16::from_le_bytes([b[i], b[i + 1]]) }

impl HidDesc {
    pub fn parse(b: &[u8; 30]) -> Option<HidDesc> {
        if le16(b, 0) != 30 || le16(b, 2) != 0x0100 { return None; }
        let d = HidDesc {
            bcd: le16(b, 2), report_desc_len: le16(b, 4), report_desc_reg: le16(b, 6), input_reg: le16(b, 8), max_input: le16(b, 10),
            command_reg: le16(b, 16), data_reg: le16(b, 18), vendor: le16(b, 20), product: le16(b, 22), version: le16(b, 24),
        };
        if d.max_input < 3 || d.max_input > 1024 || d.report_desc_len == 0 || d.report_desc_len > 4096 { return None; }
        Some(d)
    }
}

pub fn read_reg<B: Bus>(dw: &mut Dw<B>, addr: u8, reg: u16, out: &mut [u8]) -> Result<(), Err> {
    dw.txn(addr, &reg.to_le_bytes(), out)
}

/// Le o descritor HID de `addr`, tentando cada registrador candidato. Devolve (registrador, descritor).
pub fn find_desc<B: Bus>(dw: &mut Dw<B>, addr: u8) -> Result<(u16, HidDesc), String> {
    let mut why = String::new();
    for reg in DESC_CANDIDATES {
        let mut b = [0u8; 30];
        match read_reg(dw, addr, reg, &mut b) {
            Ok(()) => match HidDesc::parse(&b) {
                Some(d) => return Ok((reg, d)),
                None => why.push_str(&alloc::format!(" reg {:#06x}: resposta nao e descritor HID ({:02x} {:02x} {:02x} {:02x}...);", reg, b[0], b[1], b[2], b[3])),
            },
            Err(e) => why.push_str(&alloc::format!(" reg {:#06x}: {:?};", reg, e)),
        }
    }
    Err(why)
}

fn command<B: Bus>(dw: &mut Dw<B>, addr: u8, d: &HidDesc, b0: u8, opcode: u8) -> Result<(), Err> {
    let r = d.command_reg.to_le_bytes();
    dw.txn(addr, &[r[0], r[1], b0, opcode], &mut [])
}

pub struct Panel {
    pub addr: u8,
    pub desc: HidDesc,
    pub tracker: Tracker,
    buf: Vec<u8>,
    errors: u32,
    pub polls: u32,
    pub empty: u32,
    pub errs: u32,
    /// relatorios com tamanho invalido (len != 0 e fora de 3..=max): contagem, tamanho e os primeiros bytes do ultimo
    pub odd: u32,
    pub odd_len: u16,
    pub odd_head: [u8; 12],
    /// primeiros bytes do ultimo relatorio valido
    pub last_head: [u8; 12],
    pub report_desc: Vec<u8>,
}

/// Power-on + reset + descritor de relatorio. `Err` carrega o motivo (vai para o relatorio de diagnostico).
pub fn open<B: Bus>(dw: &mut Dw<B>, addr: u8, d: HidDesc) -> Result<(Panel, Layout), String> {
    command(dw, addr, &d, 0x00, 0x08).map_err(|e| alloc::format!("SET_POWER(on): {:?}", e))?;
    dw.bus.sleep_ms(10);
    command(dw, addr, &d, 0x00, 0x01).map_err(|e| alloc::format!("RESET: {:?}", e))?;
    // depois do reset o painel responde com um relatorio de tamanho 0 (2 bytes); damos ate ~300 ms
    let mut reset_ack = false;
    for _ in 0..30 {
        dw.bus.sleep_ms(10);
        let mut b = [0u8; 2];
        if dw.txn(addr, &[], &mut b).is_ok() && b == [0, 0] { reset_ack = true; break; }
    }
    let _ = reset_ack; // alguns paineis nao confirmam; seguimos mesmo assim e registramos no relatorio
    let mut rd = alloc::vec![0u8; d.report_desc_len as usize];
    read_reg(dw, addr, d.report_desc_reg, &mut rd).map_err(|e| alloc::format!("descritor de relatorio: {:?}", e))?;
    let lay = Layout::parse(&rd);
    let tracker = Tracker::new(lay.clone()).ok_or_else(|| alloc::format!("o descritor de relatorio ({} bytes) nao tem tela de toque com X/Y ({} campos)", rd.len(), lay.fields.len()))?;
    let n = (d.max_input as usize).min(256);
    Ok((Panel { addr, desc: d, tracker, buf: alloc::vec![0u8; n], errors: 0, polls: 0, empty: 0, errs: 0, odd: 0, odd_len: 0, odd_head: [0; 12], last_head: [0; 12], report_desc: rd }, lay))
}

impl Panel {
    /// Le um relatorio (se houver). `Err(())` quando o barramento falha muitas vezes seguidas (desiste).
    pub fn poll<B: Bus>(&mut self, dw: &mut Dw<B>) -> Result<Option<Pointer>, ()> {
        self.polls += 1;
        let addr = self.addr;
        if dw.txn(addr, &[], &mut self.buf).is_err() {
            self.errors += 1;
            self.errs += 1;
            return if self.errors > 200 { Err(()) } else { Ok(None) };
        }
        self.errors = 0;
        let len = le16(&self.buf, 0) as usize;
        if len == 0 || len == 0xFFFF { self.empty += 1; return Ok(None); } // 0xFFFF: o painel ocioso devolve tudo 1 (visto no aparelho)
        if len < 3 || len > self.buf.len() {
            self.odd += 1;
            self.odd_len = len as u16;
            let n = self.buf.len().min(12);
            self.odd_head[..n].copy_from_slice(&self.buf[..n]);
            return Ok(None);
        }
        let n = self.buf.len().min(12);
        self.last_head[..n].copy_from_slice(&self.buf[..n]);
        Ok(self.tracker.feed(&self.buf[2..len]))
    }

    /// C22.7: **consulta leve em repouso.** Sem a linha de interrupção do painel (o FerOS ainda não liga a GPIO do
    /// ELAN), o painel é consultado a cada 20 ms mesmo sem dedo na tela; cada consulta lia o relatório inteiro
    /// (`max_input` bytes, ~1,5 ms de barramento com o processador esperando a FIFO). Esta lê só o tamanho (2 bytes,
    /// ~0,1 ms): 0 (ou 0xFFFF, o painel ocioso) = nada; senão há relatório — o primeiro do toque pode ser consumido por
    /// esta leitura curta (o painel manda outro a cada ~8 ms enquanto há dedo) e o chamador passa às leituras inteiras.
    pub fn probe<B: Bus>(&mut self, dw: &mut Dw<B>) -> Result<bool, ()> {
        self.polls += 1;
        let mut hdr = [0u8; 2];
        if dw.txn(self.addr, &[], &mut hdr).is_err() {
            self.errors += 1;
            self.errs += 1;
            return if self.errors > 200 { Err(()) } else { Ok(false) };
        }
        self.errors = 0;
        let len = le16(&hdr, 0);
        if len == 0 || len == 0xFFFF { self.empty += 1; return Ok(false); }
        Ok(true)
    }

    /// O chamador soltou o dedo por tempo esgotado (nenhum relatorio de "levantou" chegou).
    pub fn force_up(&mut self) { self.tracker.reset(); }
    pub fn max_input(&self) -> usize { self.buf.len() }
}

