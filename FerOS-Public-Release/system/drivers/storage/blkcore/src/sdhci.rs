//! SD Host Controller (SDHCI 2.0/3.0) em PIO, com cartão **eMMC** (MMC 4.x/5.x, o disco do Surface Go de 64 GB) ou
//! **SD** (SDSC/SDHC; o que o QEMU emula com `sdhci-pci` + `sd-card`).
//!
//! PIO pela porta de dados (0x20), sem DMA nem interrupções. C22.8: um lote de vários blocos é UM comando
//! (CMD18/CMD25 com contagem de blocos e CMD12 automático); bloco único continua CMD17/CMD24. Se o controlador ou o
//! cartão recusar o multi-bloco, o driver volta para um bloco por comando e não tenta de novo. O driver
//! espera os bits de estado. Inicialização: reset, tensão (3,3 V se o controlador oferece; senão 1,8 V, que é o que os
//! controladores de eMMC da Intel oferecem), relógio de 400 kHz, CMD0, depois tenta SD (CMD8/ACMD41) e, se não houver
//! resposta, eMMC (CMD1). No eMMC: EXT_CSD (tamanho), barramento de 4 bits e, se o cartão aceita, High Speed (52 MHz).
use crate::BlkError;

/// Registradores do controlador (BAR0) e relógio.
pub trait SdhciHw {
    fn r8(&mut self, off: usize) -> u8;
    fn r16(&mut self, off: usize) -> u16;
    fn r32(&mut self, off: usize) -> u32;
    fn w8(&mut self, off: usize, v: u8);
    fn w16(&mut self, off: usize, v: u16);
    fn w32(&mut self, off: usize, v: u32);
    fn now_ms(&mut self) -> u64;
}

// registradores
const BLOCK_SIZE: usize = 0x04;
const BLOCK_COUNT: usize = 0x06;
const ARGUMENT: usize = 0x08;
const TRANSFER_MODE: usize = 0x0C;
const COMMAND: usize = 0x0E;
const RESPONSE: usize = 0x10;
const DATA_PORT: usize = 0x20;
const PRESENT: usize = 0x24;
const HOST_CTRL: usize = 0x28;
const POWER: usize = 0x29;
const CLOCK: usize = 0x2C;
const TIMEOUT: usize = 0x2E;
const RESET: usize = 0x2F;
const INT_STATUS: usize = 0x30;
const ERR_STATUS: usize = 0x32;
const INT_ENABLE: usize = 0x34;
const ERR_ENABLE: usize = 0x36;
const SIGNAL_ENABLE: usize = 0x38;
const ERR_SIGNAL_ENABLE: usize = 0x3A;
const CAPS: usize = 0x40;
const VERSION: usize = 0xFE;

const INT_CMD_DONE: u16 = 1 << 0;
const INT_XFER_DONE: u16 = 1 << 1;
const INT_WRITE_READY: u16 = 1 << 4;
const INT_READ_READY: u16 = 1 << 5;
const INT_ERROR: u16 = 1 << 15;
const ERR_CMD_TIMEOUT: u16 = 1 << 0;
const RESET_ALL: u8 = 1;
const RESET_CMD: u8 = 2;
const RESET_DAT: u8 = 4;
/// Bits de erro do estado R1: 31 OUT_OF_RANGE, 30 ADDRESS, 29 BLOCK_LEN, 28 ERASE_SEQ, 27 ERASE_PARAM, 26 WP_VIOLATION,
/// 24 LOCK_UNLOCK_FAILED, 21 CARD_ECC, 20 CC_ERROR, 19 ERROR, 16 CSD_OVERWRITE (os de CRC/comando ilegal falam do comando
/// ANTERIOR e aparecem nas sondagens de SD x eMMC).
const R1_ERRORS: u32 = 0xFD39_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rsp { None, R1, R1b, R2, R3 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind { Emmc, Sdhc, Sdsc }

/// Prazo de um comando ou de uma transferência.
const CMD_MS: u64 = 1_000;
const XFER_MS: u64 = 3_000;

/// Um cartão pronto para ler e gravar.
#[derive(Debug)]
pub struct Sdhci {
    pub kind: CardKind,
    pub rca: u16,
    /// Setores de 512 bytes.
    pub sectors: u64,
    /// Endereço por bloco (SDHC, eMMC em modo setor) ou por byte (SDSC, eMMC até 2 GB).
    block_addr: bool,
    pub model: [u8; 40],
    pub bus_width: u8,
    pub clock_khz: u32,
    pub version: u8,
    base_khz: u32,
    /// Tensão escolhida (mV), para o log.
    pub millivolts: u32,
    /// C22.8: vários blocos por comando funcionam (vira `false` na primeira recusa).
    pub multi_ok: bool,
    /// C22.8: comandos de vários blocos mandados.
    pub cmds: u32,
}

/// C22.8: blocos por comando de vários blocos (o lote do kernel inteiro).
pub const MAX_RUN: usize = 128;

fn wait(hw: &mut dyn SdhciHw, ms: u64, what: &'static str, mut done: impl FnMut(&mut dyn SdhciHw) -> bool) -> Result<(), BlkError> {
    let t0 = hw.now_ms();
    loop {
        if done(hw) { return Ok(()); }
        if hw.now_ms().saturating_sub(t0) > ms { return Err(BlkError::Timeout(what)); }
    }
}

fn reset(hw: &mut dyn SdhciHw, mask: u8) {
    hw.w8(RESET, mask);
    let _ = wait(hw, 100, "reset do SDHCI", |h| h.r8(RESET) & mask == 0);
}

/// Espera ~`ms` milissegundos (o relógio do driver é em ms).
fn sleep(hw: &mut dyn SdhciHw, ms: u64) { let t0 = hw.now_ms(); while hw.now_ms().saturating_sub(t0) < ms {} }

impl Sdhci {
    /// Liga o controlador e identifica o cartão (SD ou eMMC).
    pub fn init(hw: &mut dyn SdhciHw) -> Result<Sdhci, BlkError> {
        let version = (hw.r16(VERSION) & 0xFF) as u8;
        if hw.r32(CAPS) == u32::MAX { return Err(BlkError::Fatal("registradores do SDHCI ausentes")); }
        reset(hw, RESET_ALL);
        let caps = hw.r32(CAPS);
        let mut base_mhz = (caps >> 8) & if version >= 2 { 0xFF } else { 0x3F };
        if base_mhz == 0 { base_mhz = 50; } // "obter de outro jeito": os da Intel informam; 50 MHz e o comum
        let mut s = Sdhci { kind: CardKind::Sdsc, rca: 0, sectors: 0, block_addr: false, model: [b' '; 40], bus_width: 1, clock_khz: 0, version, base_khz: base_mhz * 1000, millivolts: 0, multi_ok: true, cmds: 0 };
        // estados: todos ligados (lidos por sondagem), nenhuma interrupcao
        hw.w16(INT_ENABLE, 0xFFFF & !(1 << 8)); // menos "interrupcao do cartao" (SDIO)
        hw.w16(ERR_ENABLE, 0xFFFF);
        hw.w16(SIGNAL_ENABLE, 0);
        hw.w16(ERR_SIGNAL_ENABLE, 0);
        hw.w8(TIMEOUT, 0x0E);
        // tensao: 3,3 V se houver; senao 3,0; senao 1,8 (eMMC da Intel)
        let (sel, mv) = if caps & (1 << 24) != 0 { (0b111, 3300) } else if caps & (1 << 25) != 0 { (0b110, 3000) } else if caps & (1 << 26) != 0 { (0b101, 1800) } else { (0b111, 3300) };
        s.millivolts = mv;
        hw.w8(POWER, 0);
        sleep(hw, 1);
        hw.w8(POWER, sel << 1);
        hw.w8(POWER, sel << 1 | 1);
        sleep(hw, 2);
        hw.w8(HOST_CTRL, 0);
        s.set_clock(hw, 400)?;
        sleep(hw, 2); // pelo menos 74 ciclos de relogio antes do primeiro comando
        s.cmd(hw, 0, 0, Rsp::None, None)?;
        match s.init_sd(hw) {
            Ok(()) => {}
            Err(BlkError::Timeout(_)) | Err(BlkError::Device(_)) => {
                // nao e SD: eMMC (comeca de novo do estado ocioso)
                s.cmd(hw, 0, 0, Rsp::None, None)?;
                s.init_emmc(hw)?;
            }
            Err(e) => return Err(e),
        }
        Ok(s)
    }

    fn set_clock(&mut self, hw: &mut dyn SdhciHw, khz: u32) -> Result<(), BlkError> {
        hw.w16(CLOCK, 0);
        let base = self.base_khz;
        let val: u16 = if self.version >= 2 {
            // 3.0: divisor de 10 bits, f = base / (2N) (N = 0: base)
            let n = if base <= khz { 0 } else { base.div_ceil(2 * khz).min(0x3FF) };
            self.clock_khz = if n == 0 { base } else { base / (2 * n) };
            (((n & 0xFF) << 8) | (((n >> 8) & 3) << 6)) as u16
        } else {
            // 2.0: potencia de dois de 1 a 256
            let mut d = 1u32;
            while d < 256 && base / d > khz { d *= 2; }
            self.clock_khz = base / d;
            ((d / 2) << 8) as u16
        };
        hw.w16(CLOCK, val | 1);
        wait(hw, 150, "relogio interno do SDHCI", |h| h.r16(CLOCK) & 2 != 0)?;
        hw.w16(CLOCK, val | 1 | 4);
        sleep(hw, 1);
        Ok(())
    }

    /// Manda um comando e espera a resposta. `data`: `Some((true, n))` = leitura de `n` blocos, `Some((false, n))` =
    /// gravação (n > 1: contagem de blocos + CMD12 automático no fim).
    fn cmd(&mut self, hw: &mut dyn SdhciHw, idx: u8, arg: u32, rsp: Rsp, data: Option<(bool, u16)>) -> Result<[u32; 4], BlkError> {
        let busy = rsp == Rsp::R1b || data.is_some();
        wait(hw, CMD_MS, "linha de comando livre", |h| h.r32(PRESENT) & 1 == 0)?;
        if busy { wait(hw, XFER_MS, "linha de dados livre", |h| h.r32(PRESENT) & 2 == 0)?; }
        hw.w16(INT_STATUS, 0xFFFF);
        hw.w16(ERR_STATUS, 0xFFFF);
        if let Some((read, n)) = data {
            hw.w16(BLOCK_SIZE, 512);
            hw.w16(BLOCK_COUNT, n.max(1));
            // bit 1 contagem de blocos, bits 3:2 = 01 CMD12 automático, bit 4 leitura, bit 5 vários blocos
            let multi = if n > 1 { 0x24 } else { 0 };
            hw.w16(TRANSFER_MODE, if read { 0x12 } else { 0x02 } | multi);
        }
        hw.w32(ARGUMENT, arg);
        let (kind, checks) = match rsp { Rsp::None => (0, 0), Rsp::R2 => (1, 1 << 3), Rsp::R3 => (2, 0), Rsp::R1 => (2, 3 << 3), Rsp::R1b => (3, 3 << 3) };
        hw.w16(COMMAND, (idx as u16) << 8 | (data.is_some() as u16) << 5 | checks | kind);
        let mut st = 0;
        let r = wait(hw, CMD_MS, "resposta do cartao", |h| { st = h.r16(INT_STATUS); st & (INT_CMD_DONE | INT_ERROR) != 0 });
        if r.is_err() || st & INT_ERROR != 0 {
            let e = hw.r16(ERR_STATUS);
            hw.w16(ERR_STATUS, 0xFFFF);
            hw.w16(INT_STATUS, 0xFFFF);
            reset(hw, RESET_CMD | if busy { RESET_DAT } else { 0 });
            return Err(if r.is_err() || e & ERR_CMD_TIMEOUT != 0 { BlkError::Timeout("resposta do cartao") } else { BlkError::Device(e as u32) });
        }
        hw.w16(INT_STATUS, INT_CMD_DONE);
        let resp = [hw.r32(RESPONSE), hw.r32(RESPONSE + 4), hw.r32(RESPONSE + 8), hw.r32(RESPONSE + 12)];
        if rsp == Rsp::R1b { self.xfer_done(hw)?; }
        // estado do cartao (R1) nos comandos que o devolvem de fato (o R6 do CMD3 e o R7 do CMD8 tem outro formato):
        // fora do intervalo, endereco, tamanho de bloco, protecao, ECC, erro do controlador do cartao, erro generico
        if matches!(idx, 6 | 7 | 13 | 16 | 17 | 18 | 24 | 25) && resp[0] & R1_ERRORS != 0 { return Err(BlkError::Device(resp[0])); }
        Ok(resp)
    }

    fn xfer_done(&mut self, hw: &mut dyn SdhciHw) -> Result<(), BlkError> {
        let mut st = 0;
        let r = wait(hw, XFER_MS, "fim da transferencia", |h| { st = h.r16(INT_STATUS); st & (INT_XFER_DONE | INT_ERROR) != 0 });
        if r.is_err() || st & INT_ERROR != 0 {
            let e = hw.r16(ERR_STATUS);
            hw.w16(ERR_STATUS, 0xFFFF);
            hw.w16(INT_STATUS, 0xFFFF);
            reset(hw, RESET_CMD | RESET_DAT);
            return Err(if r.is_err() { BlkError::Timeout("fim da transferencia") } else { BlkError::Device(e as u32) });
        }
        hw.w16(INT_STATUS, INT_XFER_DONE);
        Ok(())
    }

    fn read_block_data(&mut self, hw: &mut dyn SdhciHw, out: &mut [u8; 512]) -> Result<(), BlkError> { self.read_blocks_data(hw, out) }

    /// Lê `out.len() / 512` blocos da porta de dados (um "pronto para ler" por bloco) e espera o fim.
    fn read_blocks_data(&mut self, hw: &mut dyn SdhciHw, out: &mut [u8]) -> Result<(), BlkError> {
        for blk in out.chunks_exact_mut(512) {
            let mut st = 0;
            let r = wait(hw, XFER_MS, "dados do cartao", |h| { st = h.r16(INT_STATUS); st & (INT_READ_READY | INT_ERROR) != 0 });
            if r.is_err() || st & INT_ERROR != 0 { return self.xfer_done(hw).and(Err(BlkError::Timeout("dados do cartao"))); }
            hw.w16(INT_STATUS, INT_READ_READY);
            for i in 0..128 { blk[4 * i..4 * i + 4].copy_from_slice(&hw.r32(DATA_PORT).to_le_bytes()); }
        }
        self.xfer_done(hw)
    }

    fn write_blocks_data(&mut self, hw: &mut dyn SdhciHw, data: &[u8]) -> Result<(), BlkError> {
        for blk in data.chunks_exact(512) {
            let mut st = 0;
            let r = wait(hw, XFER_MS, "cartao pronto para receber", |h| { st = h.r16(INT_STATUS); st & (INT_WRITE_READY | INT_ERROR) != 0 });
            if r.is_err() || st & INT_ERROR != 0 { return self.xfer_done(hw).and(Err(BlkError::Timeout("cartao pronto para receber"))); }
            hw.w16(INT_STATUS, INT_WRITE_READY);
            for i in 0..128 { hw.w32(DATA_PORT, u32::from_le_bytes(blk[4 * i..4 * i + 4].try_into().unwrap())); }
        }
        self.xfer_done(hw)
    }

    // ───────────────────────────── SD ─────────────────────────────

    fn init_sd(&mut self, hw: &mut dyn SdhciHw) -> Result<(), BlkError> {
        let v2 = matches!(self.cmd(hw, 8, 0x1AA, Rsp::R1, None), Ok(r) if r[0] & 0xFFF == 0x1AA);
        let arg = 0x00FF_8000 | if v2 { 1 << 30 } else { 0 };
        let t0 = hw.now_ms();
        let ocr = loop {
            self.cmd(hw, 55, 0, Rsp::R1, None)?;          // sem resposta: nao e SD
            let r = self.cmd(hw, 41, arg, Rsp::R3, None)?;
            if r[0] & (1 << 31) != 0 { break r[0]; }
            if hw.now_ms().saturating_sub(t0) > 1_000 { return Err(BlkError::Fatal("o cartao SD nao terminou de ligar (ACMD41)")); }
            sleep(hw, 10);
        };
        let ccs = ocr & (1 << 30) != 0;
        let cid = r2(self.cmd(hw, 2, 0, Rsp::R2, None)?);
        let r6 = self.cmd(hw, 3, 0, Rsp::R1, None)?;
        self.rca = (r6[0] >> 16) as u16;
        let csd = r2(self.cmd(hw, 9, (self.rca as u32) << 16, Rsp::R2, None)?);
        self.sectors = if bits(csd, 127, 126) == 1 {
            (bits(csd, 69, 48) + 1) * 1024                                 // CSD 2.0: (C_SIZE+1) x 512 KiB
        } else {
            let (c, m, bl) = (bits(csd, 73, 62), bits(csd, 49, 47), bits(csd, 83, 80));
            ((c + 1) << (m + 2)) << bl >> 9                                 // CSD 1.0
        };
        self.kind = if ccs { CardKind::Sdhc } else { CardKind::Sdsc };
        self.block_addr = ccs;
        self.cmd(hw, 7, (self.rca as u32) << 16, Rsp::R1b, None)?;
        if !ccs { self.cmd(hw, 16, 512, Rsp::R1, None)?; }
        // barramento de 4 bits (ACMD6)
        if self.cmd(hw, 55, (self.rca as u32) << 16, Rsp::R1, None).is_ok() && self.cmd(hw, 6, 2, Rsp::R1, None).is_ok() {
            { let h = hw.r8(HOST_CTRL); hw.w8(HOST_CTRL, h | 2); };
            self.bus_width = 4;
        }
        self.set_clock(hw, 25_000)?;
        // modelo: fabricante + nome do produto (PNM, 5 caracteres)
        let mut m = [b' '; 40];
        m[..3].copy_from_slice(b"SD ");
        for i in 0..5 { m[3 + i] = bits(cid, 103 - 8 * i as u32, 96 - 8 * i as u32) as u8; }
        clean(&mut m);
        self.model = m;
        Ok(())
    }

    // ───────────────────────────── eMMC ─────────────────────────────

    fn init_emmc(&mut self, hw: &mut dyn SdhciHw) -> Result<(), BlkError> {
        // CMD1: janela 2,7-3,6 V + 1,7-1,95 V, modo setor
        let t0 = hw.now_ms();
        let ocr = loop {
            let r = self.cmd(hw, 1, 0x40FF_8080, Rsp::R3, None)?;
            if r[0] & (1 << 31) != 0 { break r[0]; }
            if hw.now_ms().saturating_sub(t0) > 1_500 { return Err(BlkError::Fatal("o eMMC nao terminou de ligar (CMD1)")); }
            sleep(hw, 5);
        };
        self.kind = CardKind::Emmc;
        self.block_addr = (ocr >> 29) & 3 == 2;
        let cid = r2(self.cmd(hw, 2, 0, Rsp::R2, None)?);
        self.rca = 1;
        self.cmd(hw, 3, 1 << 16, Rsp::R1, None)?;
        let csd = r2(self.cmd(hw, 9, 1 << 16, Rsp::R2, None)?);
        let spec = bits(csd, 125, 122);
        self.cmd(hw, 7, 1 << 16, Rsp::R1b, None)?;
        let mut ext = [0u8; 512];
        if spec >= 4 {
            self.cmd(hw, 8, 0, Rsp::R1, Some((true, 1)))?;
            self.read_block_data(hw, &mut ext)?;
        }
        let sec_count = u32::from_le_bytes([ext[212], ext[213], ext[214], ext[215]]) as u64;
        self.sectors = if self.block_addr && sec_count > 0 { sec_count } else {
            let (c, m, bl) = (bits(csd, 73, 62), bits(csd, 49, 47), bits(csd, 83, 80));
            ((c + 1) << (m + 2)) << bl >> 9
        };
        if !self.block_addr { self.cmd(hw, 16, 512, Rsp::R1, None)?; }
        self.set_clock(hw, 20_000)?;
        if spec >= 4 {
            // barramento de 4 bits: SWITCH EXT_CSD[183] = 1, conferido pelo CMD13 (SWITCH_ERROR = bit 7)
            if self.switch(hw, 183, 1).is_ok() {
                { let h = hw.r8(HOST_CTRL); hw.w8(HOST_CTRL, h | 2); };
                self.bus_width = 4;
            }
            // High Speed (52 MHz) se o cartao aceita (EXT_CSD[196] bit 1); se a leitura de teste falhar, volta a 20 MHz
            if ext[196] & 2 != 0 && self.switch(hw, 185, 1).is_ok() {
                { let h = hw.r8(HOST_CTRL); hw.w8(HOST_CTRL, h | 4); };
                self.set_clock(hw, 52_000)?;
                let mut probe = [0u8; 512];
                let ok = self.cmd(hw, 8, 0, Rsp::R1, Some((true, 1))).and_then(|_| self.read_block_data(hw, &mut probe)).is_ok() && probe[212..216] == ext[212..216];
                if !ok { { let h = hw.r8(HOST_CTRL); hw.w8(HOST_CTRL, h & !4); }; self.set_clock(hw, 20_000)?; }
            }
        }
        // modelo: nome do produto (PNM, 6 caracteres) do CID
        let mut m = [b' '; 40];
        m[..5].copy_from_slice(b"eMMC ");
        for i in 0..6 { m[5 + i] = bits(cid, 103 - 8 * i as u32, 96 - 8 * i as u32) as u8; }
        clean(&mut m);
        self.model = m;
        Ok(())
    }

    fn switch(&mut self, hw: &mut dyn SdhciHw, index: u32, value: u32) -> Result<(), BlkError> {
        self.cmd(hw, 6, (3 << 24) | (index << 16) | (value << 8), Rsp::R1b, None)?;
        let st = self.cmd(hw, 13, (self.rca as u32) << 16, Rsp::R1, None)?;
        if st[0] & (1 << 7) != 0 { return Err(BlkError::Device(st[0])); }
        Ok(())
    }

    fn arg(&self, sector: u64) -> u32 { if self.block_addr { sector as u32 } else { (sector * 512) as u32 } }

    pub fn read512(&mut self, hw: &mut dyn SdhciHw, sector: u64, out: &mut [u8; 512]) -> Result<(), BlkError> { self.read_run(hw, sector, out) }

    pub fn write512(&mut self, hw: &mut dyn SdhciHw, sector: u64, data: &[u8; 512]) -> Result<(), BlkError> { self.write_run(hw, sector, data) }

    /// C22.8: lê blocos seguidos; até [`MAX_RUN`] por comando (CMD18), um só com CMD17.
    pub fn read_run(&mut self, hw: &mut dyn SdhciHw, sector: u64, out: &mut [u8]) -> Result<(), BlkError> {
        let n = (out.len() / 512) as u64;
        if out.len() % 512 != 0 || n == 0 || sector.checked_add(n).is_none_or(|e| e > self.sectors) { return Err(BlkError::Range); }
        let step = if self.multi_ok { MAX_RUN } else { 1 };
        for (k, chunk) in out.chunks_mut(step * 512).enumerate() {
            let s = sector + (k * step) as u64;
            let cnt = (chunk.len() / 512) as u16;
            if cnt == 1 {
                self.cmd(hw, 17, self.arg(s), Rsp::R1, Some((true, 1)))?;
                self.read_blocks_data(hw, chunk)?;
                continue;
            }
            self.cmds += 1;
            let r = self.cmd(hw, 18, self.arg(s), Rsp::R1, Some((true, cnt))).and_then(|_| self.read_blocks_data(hw, chunk));
            if r.is_err() {
                self.give_up_multi(hw);
                for (j, b) in chunk.chunks_exact_mut(512).enumerate() {
                    self.cmd(hw, 17, self.arg(s + j as u64), Rsp::R1, Some((true, 1)))?;
                    self.read_blocks_data(hw, b)?;
                }
            }
        }
        Ok(())
    }

    /// C22.8: grava blocos seguidos (CMD25 com CMD12 automático; um só: CMD24). O cartão fica programando no fim (DAT0
    /// baixo): o próximo comando espera a linha de dados livre.
    pub fn write_run(&mut self, hw: &mut dyn SdhciHw, sector: u64, data: &[u8]) -> Result<(), BlkError> {
        let n = (data.len() / 512) as u64;
        if data.len() % 512 != 0 || n == 0 || sector.checked_add(n).is_none_or(|e| e > self.sectors) { return Err(BlkError::Range); }
        let step = if self.multi_ok { MAX_RUN } else { 1 };
        for (k, chunk) in data.chunks(step * 512).enumerate() {
            let s = sector + (k * step) as u64;
            let cnt = (chunk.len() / 512) as u16;
            if cnt == 1 {
                self.cmd(hw, 24, self.arg(s), Rsp::R1, Some((false, 1)))?;
                self.write_blocks_data(hw, chunk)?;
                continue;
            }
            self.cmds += 1;
            let r = self.cmd(hw, 25, self.arg(s), Rsp::R1, Some((false, cnt))).and_then(|_| self.write_blocks_data(hw, chunk));
            if r.is_err() {
                self.give_up_multi(hw);
                for (j, b) in chunk.chunks_exact(512).enumerate() {
                    self.cmd(hw, 24, self.arg(s + j as u64), Rsp::R1, Some((false, 1)))?;
                    self.write_blocks_data(hw, b)?;
                }
            }
        }
        Ok(())
    }

    /// Multi-bloco falhou: para a transferência (CMD12), limpa o controlador e fica em um bloco por comando.
    fn give_up_multi(&mut self, hw: &mut dyn SdhciHw) {
        self.multi_ok = false;
        reset(hw, RESET_CMD | RESET_DAT);
        let _ = self.cmd(hw, 12, 0, Rsp::R1b, None);
    }
}

/// Resposta R2 (136 bits): o SDHCI guarda os bits 127:8 do CID/CSD nos bits 119:0 dos registradores.
fn r2(r: [u32; 4]) -> u128 {
    ((r[0] as u128) | (r[1] as u128) << 32 | (r[2] as u128) << 64 | (r[3] as u128) << 96) << 8
}
/// Bits `hi..=lo` de um registro de 128 bits (numeração da especificação).
fn bits(v: u128, hi: u32, lo: u32) -> u64 { ((v >> lo) & ((1u128 << (hi - lo + 1)) - 1)) as u64 }
fn clean(m: &mut [u8; 40]) { for c in m.iter_mut() { if !(0x20..0x7F).contains(c) { *c = b' '; } } }

#[cfg(test)]
pub mod sim;
#[cfg(test)]
mod tests;
