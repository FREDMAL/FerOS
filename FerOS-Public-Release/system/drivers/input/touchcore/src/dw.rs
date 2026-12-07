//! Controlador I2C mestre Synopsys DesignWare como o Intel LPSS o expoe (BAR0: registradores em 0x000, "privados" da Intel em 0x200).
use alloc::vec::Vec;

pub trait Bus {
    fn rd(&mut self, off: usize) -> u32;
    fn wr(&mut self, off: usize, v: u32);
    fn sleep_ms(&mut self, ms: u32);
}

pub const CON: usize = 0x00;
pub const TAR: usize = 0x04;
pub const DATA_CMD: usize = 0x10;
pub const SS_HCNT: usize = 0x14;
pub const SS_LCNT: usize = 0x18;
pub const FS_HCNT: usize = 0x1C;
pub const FS_LCNT: usize = 0x20;
pub const INTR_MASK: usize = 0x30;
pub const RAW_INTR: usize = 0x34;
pub const RX_TL: usize = 0x38;
pub const TX_TL: usize = 0x3C;
pub const CLR_INTR: usize = 0x40;
pub const CLR_TX_ABRT: usize = 0x54;
pub const CLR_STOP_DET: usize = 0x60;
pub const ENABLE: usize = 0x6C;
pub const STATUS: usize = 0x70;
pub const RXFLR: usize = 0x78;
pub const TX_ABRT_SOURCE: usize = 0x80;
pub const ENABLE_STATUS: usize = 0x9C;
pub const COMP_PARAM_1: usize = 0xF4;
pub const COMP_VERSION: usize = 0xF8;
pub const COMP_TYPE: usize = 0xFC;
/// Registradores privados do LPSS (Intel): reset e clock.
pub const PRIV_CLOCK: usize = 0x200;
pub const PRIV_RESETS: usize = 0x204;

pub const COMP_TYPE_DW: u32 = 0x4457_0140;
const ST_ACTIVITY: u32 = 1;
const ST_TFNF: u32 = 1 << 1;
const ST_TFE: u32 = 1 << 2;
const RAW_TX_ABRT: u32 = 1 << 6;
const RAW_STOP_DET: u32 = 1 << 9;
const CMD_READ: u32 = 1 << 8;
const CMD_STOP: u32 = 1 << 9;
const CMD_RESTART: u32 = 1 << 10;
const SPIN: u32 = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Err {
    /// O controlador nao responde (registradores leem 0xFFFFFFFF/0 ou a assinatura nao e a do DesignWare).
    NoDevice,
    /// Ninguem respondeu no endereco (ou o dispositivo recusou um byte).
    Nack,
    /// Outra causa de aborto (valor de IC_TX_ABRT_SOURCE).
    Abort(u32),
    Timeout,
    BadParam,
}

/// Fotografia dos registradores para o relatorio de diagnostico.
#[derive(Debug, Clone, Copy, Default)]
pub struct Info {
    pub comp_type: u32,
    pub comp_version: u32,
    pub param1: u32,
    pub con: u32,
    pub ss_hcnt: u32,
    pub ss_lcnt: u32,
    pub priv_clock: u32,
    pub priv_resets: u32,
    pub enable_status: u32,
}

pub struct Dw<B: Bus> {
    pub bus: B,
    addr: Option<u8>,
    rx_depth: u32,
}

impl<B: Bus> Dw<B> {
    pub fn new(bus: B) -> Self { Dw { bus, addr: None, rx_depth: 8 } }

    pub fn info(&mut self) -> Info {
        Info {
            comp_type: self.bus.rd(COMP_TYPE), comp_version: self.bus.rd(COMP_VERSION), param1: self.bus.rd(COMP_PARAM_1),
            con: self.bus.rd(CON), ss_hcnt: self.bus.rd(SS_HCNT), ss_lcnt: self.bus.rd(SS_LCNT),
            priv_clock: self.bus.rd(PRIV_CLOCK), priv_resets: self.bus.rd(PRIV_RESETS), enable_status: self.bus.rd(ENABLE_STATUS),
        }
    }

    fn wait(&mut self, mut f: impl FnMut(&mut B) -> bool) -> bool {
        for _ in 0..SPIN { if f(&mut self.bus) { return true; } }
        false
    }

    fn set_enabled(&mut self, on: bool) -> Result<(), Err> {
        for _ in 0..4 {
            self.bus.wr(ENABLE, on as u32);
            if self.wait(|b| b.rd(ENABLE_STATUS) & 1 == on as u32) { return Ok(()); }
        }
        Err(Err::Timeout)
    }

    /// Libera o reset do LPSS, confere a assinatura e deixa o controlador configurado como mestre de 100 kHz (desligado).
    /// `clk_mhz` so e usado se o firmware nao deixou contagens de SCL (HCNT/LCNT) validas.
    pub fn init(&mut self, clk_mhz: u32) -> Result<Info, Err> {
        if self.bus.rd(PRIV_RESETS) & 3 != 3 { self.bus.wr(PRIV_RESETS, 3); self.bus.sleep_ms(2); }
        let ct = self.bus.rd(COMP_TYPE);
        if ct != COMP_TYPE_DW { return Err(Err::NoDevice); }
        self.set_enabled(false)?;
        let (mut h, mut l) = (self.bus.rd(SS_HCNT) & 0xFFFF, self.bus.rd(SS_LCNT) & 0xFFFF);
        if h < 8 || l < 8 || h == 0xFFFF || l == 0xFFFF {
            // 100 kHz: SCL alto >= 4,0 us e baixo >= 4,7 us (margem de ~8 ciclos para o filtro de picos)
            h = (clk_mhz * 4000 / 1000).saturating_sub(8).max(8);
            l = (clk_mhz * 4700 / 1000).saturating_sub(1).max(8);
            self.bus.wr(SS_HCNT, h);
            self.bus.wr(SS_LCNT, l);
        }
        self.bus.wr(CON, 0x1 | 0x2 | 0x20 | 0x40 | 0x100); // mestre, padrao (100k), restart, escravo desligado, TX_EMPTY_CTRL
        self.bus.wr(INTR_MASK, 0);
        self.bus.wr(RX_TL, 0);
        self.bus.wr(TX_TL, 0);
        let p = self.bus.rd(COMP_PARAM_1);
        self.rx_depth = ((p >> 8) & 0xFF) + 1;
        self.addr = None;
        Ok(self.info())
    }

    /// Passa para o modo rapido (~400 kHz), derivando as contagens de SCL das do modo padrao que JA funcionam (assim nao depende de
    /// adivinhar o relogio do I2C): alto = padrao/5 (>= 0,6 us) e baixo = padrao/3 (>= 1,3 us). Devolve `false` se nao conseguiu.
    pub fn set_fast(&mut self) -> bool {
        let (h, l) = (self.bus.rd(SS_HCNT) & 0xFFFF, self.bus.rd(SS_LCNT) & 0xFFFF);
        if h < 40 || l < 60 || self.set_enabled(false).is_err() { return false; }
        self.bus.wr(FS_HCNT, (h / 5).max(8));
        self.bus.wr(FS_LCNT, (l / 3).max(8));
        let con = self.bus.rd(CON);
        self.bus.wr(CON, (con & !0x6) | 0x4);
        self.addr = None;
        true
    }

    /// Volta ao modo padrao (100 kHz).
    pub fn set_standard(&mut self) {
        if self.set_enabled(false).is_ok() {
            let con = self.bus.rd(CON);
            self.bus.wr(CON, (con & !0x6) | 0x2);
            self.addr = None;
        }
    }

    fn select(&mut self, addr: u8) -> Result<(), Err> {
        if addr > 0x7F { return Err(Err::BadParam); }
        if self.addr == Some(addr) { return Ok(()); }
        self.set_enabled(false)?;
        self.bus.wr(TAR, addr as u32);
        self.set_enabled(true)?;
        self.addr = Some(addr);
        Ok(())
    }

    fn clear(&mut self) { let _ = self.bus.rd(CLR_INTR); let _ = self.bus.rd(CLR_TX_ABRT); let _ = self.bus.rd(CLR_STOP_DET); }

    fn aborted(&mut self) -> Option<Err> {
        if self.bus.rd(RAW_INTR) & RAW_TX_ABRT == 0 { return None; }
        let src = self.bus.rd(TX_ABRT_SOURCE);
        let _ = self.bus.rd(CLR_TX_ABRT);
        // bit0 = endereco de 7 bits sem ACK; bit3 = dado sem ACK
        Some(if src & 0x9 != 0 { Err::Nack } else { Err::Abort(src) })
    }

    fn recover(&mut self) { self.addr = None; let _ = self.set_enabled(false); self.clear(); }

    /// Escreve `w` e depois (com START repetido) le `r.len()` bytes; uma transacao so. `w` ou `r` podem ser vazios (nao os dois).
    pub fn txn(&mut self, addr: u8, w: &[u8], r: &mut [u8]) -> Result<(), Err> {
        if w.is_empty() && r.is_empty() { return Err(Err::BadParam); }
        self.select(addr)?;
        self.clear();
        let res = self.txn_inner(w, r);
        if res.is_err() { self.recover(); }
        res
    }

    fn txn_inner(&mut self, w: &[u8], r: &mut [u8]) -> Result<(), Err> {
        for (i, &b) in w.iter().enumerate() {
            let stop = if r.is_empty() && i + 1 == w.len() { CMD_STOP } else { 0 };
            loop {
                if let Some(e) = self.aborted() { return Err(e); }
                if self.bus.rd(STATUS) & ST_TFNF != 0 { break; }
                if !self.wait(|bus| bus.rd(STATUS) & ST_TFNF != 0 || bus.rd(RAW_INTR) & RAW_TX_ABRT != 0) { return Err(Err::Timeout); }
            }
            self.bus.wr(DATA_CMD, b as u32 | stop);
        }
        let (mut pushed, mut got) = (0usize, 0usize);
        let lim = (self.rx_depth.saturating_sub(2)).max(1) as usize;
        let mut spins = 0u32;
        while got < r.len() {
            if let Some(e) = self.aborted() { return Err(e); }
            let mut progress = false;
            while pushed < r.len() && pushed - got < lim && self.bus.rd(STATUS) & ST_TFNF != 0 {
                let cmd = CMD_READ | if pushed == 0 && !w.is_empty() { CMD_RESTART } else { 0 } | if pushed + 1 == r.len() { CMD_STOP } else { 0 };
                self.bus.wr(DATA_CMD, cmd);
                pushed += 1;
                progress = true;
            }
            while got < r.len() && self.bus.rd(RXFLR) > 0 {
                r[got] = self.bus.rd(DATA_CMD) as u8;
                got += 1;
                progress = true;
            }
            if progress { spins = 0 } else { spins += 1; if spins > SPIN { return Err(Err::Timeout); } }
        }
        // espera o STOP sair no barramento
        let ok = self.wait(|b| { let s = b.rd(STATUS); s & ST_TFE != 0 && s & ST_ACTIVITY == 0 || b.rd(RAW_INTR) & RAW_STOP_DET != 0 });
        if let Some(e) = self.aborted() { return Err(e); }
        if ok { Ok(()) } else { Err(Err::Timeout) }
    }

    /// Existe algo respondendo em `addr`? (leitura de 1 byte, como o `i2cdetect`).
    pub fn probe(&mut self, addr: u8) -> bool {
        let mut b = [0u8; 1];
        self.txn(addr, &[], &mut b).is_ok()
    }

    /// Enderecos 0x08..=0x77 que responderam.
    pub fn scan(&mut self) -> Vec<u8> {
        (0x08u8..=0x77).filter(|&a| self.probe(a)).collect()
    }
}
