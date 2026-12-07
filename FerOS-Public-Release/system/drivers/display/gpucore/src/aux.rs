//! C3.173 — controlador AUX do DisplayPort/eDP da Intel Gen9 (Skylake/Kaby Lake), canal A (painel interno).
//!
//! Implementa o que o i915 faz em `intel_dp_aux_xfer` + `drm_dp_dpcd_access` + `drm_dp_i2c_xfer`:
//! * transacao fisica: dados empacotados big-endian em `DP_AUX_CH_DATA1..5`, comando em `DP_AUX_CH_CTL` com pulso de
//!   sincronismo de 32 (SKL), tempo maximo de 1600 us; ate 5 tentativas em erro de recepcao/tempo esgotado;
//! * AUX nativo (leitura/escrita do DPCD) em pedacos de 16 bytes, repetindo em DEFER (ate 32 vezes, 500 us);
//! * I2C-over-AUX com MOT (middle-of-transaction), respostas parciais, I2C DEFER/NACK e STOP (transacao so de endereco).
//!
//! Nada aqui sabe de EDID ou de enlace: so transporta bytes.
use crate::hw::Hw;

/// `DP_AUX_CH_CTL(AUX_CH_A)` no Gen9; B/C/D = +0x100 cada.
pub const AUX_CH_CTL_A: usize = 0x6_4010;
pub const SEND_BUSY: u32 = 1 << 31;
pub const DONE: u32 = 1 << 30;
pub const INTERRUPT: u32 = 1 << 29;
pub const TIME_OUT_ERROR: u32 = 1 << 28;
/// 3 << 26 = 1600 us (o maior tempo de espera da resposta).
pub const TIME_OUT_1600US: u32 = 3 << 26;
pub const RECEIVE_ERROR: u32 = 1 << 25;
pub const MESSAGE_SIZE_SHIFT: u32 = 20;
pub const MESSAGE_SIZE_MASK: u32 = 0x1F << 20;
/// Pulsos de sincronismo do SKL: `FW_SYNC_PULSE_SKL(32) | SYNC_PULSE_SKL(32)`.
pub const SYNC_PULSE_SKL_32: u32 = (31 << 5) | 31;

// Codigos de pedido (bits 7:4 do 1o byte do cabecalho)
pub const REQ_I2C_WRITE: u8 = 0x0;
pub const REQ_I2C_READ: u8 = 0x1;
pub const REQ_I2C_MOT: u8 = 0x4;
pub const REQ_NATIVE_WRITE: u8 = 0x8;
pub const REQ_NATIVE_READ: u8 = 0x9;

/// Endereco I2C do EDID (DDC) e do ponteiro de segmento E-DDC.
pub const DDC_ADDR: u8 = 0x50;
pub const DDC_SEGMENT_ADDR: u8 = 0x30;

const HW_TRIES: u32 = 5;
const DEFER_TRIES: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxError {
    /// Pedido maior que 16 bytes de dados (limite do AUX).
    TooLong,
    /// O registrador de controle le 0xFFFFFFFF: canal sem energia.
    Unreadable,
    /// O canal continuou ocupado (firmware, PSR ou transacao presa).
    Busy,
    /// O painel nao respondeu (tempo esgotado em todas as tentativas).
    Timeout,
    /// Resposta corrompida em todas as tentativas.
    Receive,
    /// Resposta vazia.
    NoReply,
    /// O painel recusou (NACK nativo ou I2C).
    Nack,
    /// O painel pediu para esperar (DEFER) mais vezes do que o limite.
    Defer,
    /// Resposta menor do que o pedido e sem progresso.
    Short,
}

impl AuxError {
    pub fn text(self) -> &'static str {
        match self {
            AuxError::TooLong => "AUX: mensagem grande demais",
            AuxError::Unreadable => "AUX: registrador ilegível (canal sem energia)",
            AuxError::Busy => "AUX: canal ocupado (firmware/PSR usando)",
            AuxError::Timeout => "AUX: tempo esgotado (painel sem resposta)",
            AuxError::Receive => "AUX: erro de recepção",
            AuxError::NoReply => "AUX: resposta vazia",
            AuxError::Nack => "AUX: painel recusou (NACK)",
            AuxError::Defer => "AUX: painel pediu espera demais (DEFER)",
            AuxError::Short => "AUX: resposta incompleta",
        }
    }
}

/// Contadores para o relatorio de diagnostico.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AuxStats {
    pub transfers: u32,
    pub hw_retries: u32,
    pub defers: u32,
    pub nacks: u32,
}

/// Um canal AUX.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aux {
    pub ctl: usize,
    pub stats: AuxStats,
}

impl Default for Aux { fn default() -> Self { Aux::port_a() } }

fn header(req: u8, addr: u32) -> [u8; 3] { [(req << 4) | ((addr >> 16) & 0xF) as u8, (addr >> 8) as u8, addr as u8] }

impl Aux {
    /// Canal A: o do painel eDP interno do Surface Go.
    pub const fn port_a() -> Aux { Aux { ctl: AUX_CH_CTL_A, stats: AuxStats { transfers: 0, hw_retries: 0, defers: 0, nacks: 0 } } }

    fn data(&self, k: usize) -> usize { self.ctl + 4 + 4 * k }

    /// Transacao fisica: envia `msg` (cabecalho + dados, ate 20 bytes) e devolve o tamanho da resposta em `reply`.
    pub fn xfer<H: Hw + ?Sized>(&mut self, h: &mut H, msg: &[u8], reply: &mut [u8; 20]) -> Result<usize, AuxError> {
        if msg.len() > 20 || msg.len() < 3 { return Err(AuxError::TooLong); }
        self.stats.transfers += 1;
        // espera o canal livre (ate 10 ms: o firmware pode estar no meio de uma transacao)
        let t0 = h.now_us();
        loop {
            let c = h.rd(self.ctl);
            if c == 0xFFFF_FFFF { return Err(AuxError::Unreadable); }
            if c & SEND_BUSY == 0 { break; }
            if h.now_us().saturating_sub(t0) > 10_000 { return Err(AuxError::Busy); }
            h.sleep_us(100);
        }
        let mut last = AuxError::Timeout;
        for attempt in 0..HW_TRIES {
            if attempt > 0 { self.stats.hw_retries += 1; h.sleep_us(500); }
            for (k, c) in msg.chunks(4).enumerate() {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                h.wr(self.data(k), u32::from_be_bytes(w));
            }
            h.wr(self.ctl, SEND_BUSY | DONE | TIME_OUT_ERROR | TIME_OUT_1600US | RECEIVE_ERROR | ((msg.len() as u32) << MESSAGE_SIZE_SHIFT) | SYNC_PULSE_SKL_32);
            let t1 = h.now_us();
            let st = loop {
                let s = h.rd(self.ctl);
                if s == 0xFFFF_FFFF { return Err(AuxError::Unreadable); }
                if s & SEND_BUSY == 0 { break s; }
                if h.now_us().saturating_sub(t1) > 10_000 { return Err(AuxError::Busy); }
                h.sleep_us(20);
            };
            // limpa DONE e os erros (escrevendo 1 neles)
            h.wr(self.ctl, (st & !SEND_BUSY) | DONE | TIME_OUT_ERROR | RECEIVE_ERROR);
            if st & TIME_OUT_ERROR != 0 { last = AuxError::Timeout; continue; }
            if st & RECEIVE_ERROR != 0 { last = AuxError::Receive; continue; }
            let n = ((st & MESSAGE_SIZE_MASK) >> MESSAGE_SIZE_SHIFT) as usize;
            if n == 0 || n > 20 { last = AuxError::NoReply; continue; }
            for k in 0..n.div_ceil(4) {
                let w = h.rd(self.data(k)).to_be_bytes();
                for (j, b) in w.iter().enumerate() { if 4 * k + j < n { reply[4 * k + j] = *b; } }
            }
            return Ok(n);
        }
        Err(last)
    }

    /// Le `buf.len()` bytes do DPCD a partir de `addr` (qualquer tamanho; vai em pedacos de 16).
    pub fn native_read<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32, buf: &mut [u8]) -> Result<(), AuxError> {
        let mut done = 0usize;
        while done < buf.len() {
            let len = (buf.len() - done).min(16);
            let a = addr + done as u32;
            let hd = header(REQ_NATIVE_READ, a);
            let msg = [hd[0], hd[1], hd[2], (len - 1) as u8];
            let mut tries = 0;
            loop {
                let mut r = [0u8; 20];
                let n = self.xfer(h, &msg, &mut r)?;
                match (r[0] >> 4) & 3 {
                    0 => {
                        let got = (n - 1).min(len);
                        if got == 0 { return Err(AuxError::Short); }
                        buf[done..done + got].copy_from_slice(&r[1..1 + got]);
                        done += got;
                        break;
                    }
                    1 => { self.stats.nacks += 1; return Err(AuxError::Nack); }
                    _ => {
                        self.stats.defers += 1;
                        tries += 1;
                        if tries >= DEFER_TRIES { return Err(AuxError::Defer); }
                        h.sleep_us(500);
                    }
                }
            }
        }
        Ok(())
    }

    /// Escreve `data` no DPCD a partir de `addr`.
    pub fn native_write<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32, data: &[u8]) -> Result<(), AuxError> {
        for (i, chunk) in data.chunks(16).enumerate() {
            let a = addr + 16 * i as u32;
            let hd = header(REQ_NATIVE_WRITE, a);
            let mut msg = [0u8; 20];
            msg[..3].copy_from_slice(&hd);
            msg[3] = (chunk.len() - 1) as u8;
            msg[4..4 + chunk.len()].copy_from_slice(chunk);
            let mut tries = 0;
            loop {
                let mut r = [0u8; 20];
                self.xfer(h, &msg[..4 + chunk.len()], &mut r)?;
                match (r[0] >> 4) & 3 {
                    0 => break,
                    1 => { self.stats.nacks += 1; return Err(AuxError::Nack); }
                    _ => {
                        self.stats.defers += 1;
                        tries += 1;
                        if tries >= DEFER_TRIES { return Err(AuxError::Defer); }
                        h.sleep_us(500);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn read_u8<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32) -> Result<u8, AuxError> {
        let mut b = [0u8; 1];
        self.native_read(h, addr, &mut b)?;
        Ok(b[0])
    }

    pub fn write_u8<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32, v: u8) -> Result<(), AuxError> { self.native_write(h, addr, &[v]) }

    /// Uma mensagem I2C-over-AUX. `data`: bytes a escrever (escrita) ou `None` (leitura de `rlen` bytes em `out`).
    /// Trata AUX DEFER, I2C DEFER e respostas parciais. Devolve quantos bytes foram transferidos.
    fn i2c_msg<H: Hw + ?Sized>(&mut self, h: &mut H, req: u8, addr7: u8, data: Option<&[u8]>, out: &mut [u8]) -> Result<usize, AuxError> {
        let hd = header(req, addr7 as u32);
        let mut msg = [0u8; 20];
        msg[..3].copy_from_slice(&hd);
        let len = match data { Some(d) => d.len(), None => out.len() };
        if len > 16 { return Err(AuxError::TooLong); }
        let mlen = if len == 0 { 3 } else {
            msg[3] = (len - 1) as u8;
            if let Some(d) = data { msg[4..4 + d.len()].copy_from_slice(d); 4 + d.len() } else { 4 }
        };
        let mut tries = 0;
        loop {
            let mut r = [0u8; 20];
            let n = self.xfer(h, &msg[..mlen], &mut r)?;
            let native = (r[0] >> 4) & 3;
            let i2c = (r[0] >> 6) & 3;
            if native == 1 { self.stats.nacks += 1; return Err(AuxError::Nack); }
            let defer = native == 2 || i2c == 2;
            if !defer && i2c == 1 { self.stats.nacks += 1; return Err(AuxError::Nack); }
            if defer {
                self.stats.defers += 1;
                tries += 1;
                if tries >= DEFER_TRIES { return Err(AuxError::Defer); }
                h.sleep_us(500);
                continue;
            }
            return Ok(if data.is_some() || len == 0 { len } else {
                let got = (n - 1).min(len);
                out[..got].copy_from_slice(&r[1..1 + got]);
                got
            });
        }
    }

    /// Escrita I2C (`mot` = mantem a transacao aberta para a proxima mensagem).
    pub fn i2c_write<H: Hw + ?Sized>(&mut self, h: &mut H, addr7: u8, data: &[u8], mot: bool) -> Result<(), AuxError> {
        let req = REQ_I2C_WRITE | if mot { REQ_I2C_MOT } else { 0 };
        self.i2c_msg(h, req, addr7, Some(data), &mut [])?;
        Ok(())
    }

    /// Leitura I2C de `buf.len()` bytes (pedacos de 16, respostas parciais completadas com novos pedidos).
    pub fn i2c_read<H: Hw + ?Sized>(&mut self, h: &mut H, addr7: u8, buf: &mut [u8], mot: bool) -> Result<(), AuxError> {
        let mut done = 0;
        let mut stalls = 0;
        while done < buf.len() {
            let len = (buf.len() - done).min(16);
            let last = done + len == buf.len();
            let req = REQ_I2C_READ | if mot || !last { REQ_I2C_MOT } else { 0 };
            let got = self.i2c_msg(h, req, addr7, None, &mut buf[done..done + len])?;
            if got == 0 { stalls += 1; if stalls > 8 { return Err(AuxError::Short); } continue; }
            done += got;
        }
        Ok(())
    }

    /// Encerra a transacao I2C (mensagem so de endereco, sem MOT).
    pub fn i2c_stop<H: Hw + ?Sized>(&mut self, h: &mut H, addr7: u8, read: bool) -> Result<(), AuxError> {
        let req = if read { REQ_I2C_READ } else { REQ_I2C_WRITE };
        self.i2c_msg(h, req, addr7, None, &mut [])?;
        Ok(())
    }
}
