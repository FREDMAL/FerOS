//! Armazenamento em massa USB: Bulk-Only Transport + comandos SCSI transparentes (INQUIRY, TEST UNIT READY, READ CAPACITY, READ/WRITE).
use crate::driver::*;
use crate::hw::Hw;
use alloc::{format, string::String, vec, vec::Vec};

const CBW_SIG: u32 = 0x4342_5355;
const CSW_SIG: u32 = 0x5342_5355;
/// Tempo limite na abertura (pendrives lentos acordando) e depois de aberto (uma leitura de 64 KiB leva milissegundos).
/// Tamanho inicial de cada leitura (visto no aparelho: leituras pequenas funcionam, a cópia em blocos de 64 KiB estourou o tempo; 32 KiB já provou funcionar).
/// O `read` ainda reduz sozinho se estourar o tempo.
pub const START_READ_BYTES: usize = 32 * 1024;
/// Tempo limite de cada transferência quando quem chama pode esperar sem congelar a tela (`Hw::patient`). Visto no aparelho: um pendrive ficava mudo
/// por vários segundos no meio de uma cópia; a cada 2,5 s o driver cancelava e resetava, e isso reiniciava o trabalho dele. Esperar resolve mais.
const PATIENT_TIMEOUT: u64 = 15_000;
const OPEN_TIMEOUT: u64 = 8000;
const IO_TIMEOUT: u64 = 2500;

pub struct Msc {
    pub slot: u8,
    pub st: Storage,
    pub lun: u8,
    pub block_size: u32,
    pub blocks: u64,
    pub vendor: String,
    pub product: String,
    tag: u32,
    pub log: Vec<String>,
    /// tempo limite atual das transferências e teto de blocos por leitura (reduzido quando uma leitura estoura)
    to: u64,
    cap_bytes: usize,
    /// leituras seguidas que deram certo desde a última redução: depois de muitas, o tamanho volta a crescer
    ok_streak: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MscError { Usb(Error), Scsi { sense_key: u8, asc: u8, ascq: u8 }, Phase, ReadOnlyMedia, NoMedia, Bad(String) }
impl From<Error> for MscError { fn from(e: Error) -> Self { MscError::Usb(e) } }
impl MscError {
    pub fn text(&self) -> String {
        match self {
            MscError::Usb(e) => e.text(),
            MscError::Scsi { sense_key, asc, ascq } => format!("o pendrive recusou o comando (SCSI {:x}/{:02x}/{:02x})", sense_key, asc, ascq),
            MscError::Phase => "erro de fase no protocolo do pendrive".into(),
            MscError::ReadOnlyMedia => "o pendrive esta protegido contra escrita".into(),
            MscError::NoMedia => "sem midia no leitor".into(),
            MscError::Bad(s) => s.clone(),
        }
    }
}

fn trim(b: &[u8]) -> String { String::from_utf8_lossy(b).trim().chars().filter(|c| (' '..='~').contains(c)).collect() }

impl Msc {
    /// Abre a unidade logica 0: GET MAX LUN, espera ficar pronta, INQUIRY e READ CAPACITY.
    /// Abre a unidade; se um pedido ficar sem resposta (hub/pendrive ainda acordando), tenta de novo ate 2 vezes.
    pub fn open(x: &mut Xhci, h: &mut dyn Hw, slot: u8) -> Result<Msc, MscError> {
        let mut last = None;
        for i in 0..2 {
            match Self::open_once(x, h, slot) {
                Ok(mut m) => { m.to = IO_TIMEOUT; if i > 0 { m.log.push(format!("aberto na tentativa {}", i + 1)); } return Ok(m); }
                Err(MscError::Usb(Error::Timeout(w))) => { h.sleep_ms(400); last = Some(MscError::Usb(Error::Timeout(w))); }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or(MscError::Phase))
    }

    fn open_once(x: &mut Xhci, h: &mut dyn Hw, slot: u8) -> Result<Msc, MscError> {
        let st = x.dev(slot).and_then(|d| d.storage).ok_or_else(|| MscError::Bad("dispositivo sem interface de armazenamento".into()))?;
        let mut m = Msc { slot, st, lun: 0, block_size: 512, blocks: 0, vendor: String::new(), product: String::new(), tag: 0x1000, log: Vec::new(), to: OPEN_TIMEOUT, cap_bytes: START_READ_BYTES, ok_streak: 0 };
        // GET MAX LUN (pode dar STALL: um unico LUN)
        match x.control(h, slot, 0xA1, 0xFE, 0, st.iface as u16, 1, None) {
            Ok(d) => m.log.push(format!("GET MAX LUN = {}", d.first().copied().unwrap_or(0))),
            Err(Error::Stall) => { m.log.push("GET MAX LUN: STALL (um LUN)".into()) }
            Err(e) => return Err(e.into()),
        }
        let inq = m.cmd_in(x, h, &[0x12, 0, 0, 0, 36, 0], 36)?;
        if inq.len() >= 32 { m.vendor = trim(&inq[8..16]); m.product = trim(&inq[16..32]); }
        m.log.push(format!("INQUIRY: tipo {:#04x} \"{}\" \"{}\"", inq.first().copied().unwrap_or(0xFF) & 0x1F, m.vendor, m.product));
        if let Some(d) = x.dev(slot) {
            if let Some(iface) = d.ifaces.iter().find(|f| f.num == st.iface) {
                for ep in &iface.eps {
                    if ep.attrs & 3 == 2 {
                        m.log.push(format!("endpoint bulk: endereco {:#04x}, max_packet {} bytes, direcao {}",
                            ep.addr, ep.mps, if ep.addr & 0x80 != 0 { "IN" } else { "OUT" }));
                    }
                }
            }
        }
        // TEST UNIT READY ate 6 vezes (pendrives lentos respondem "preparando")
        let mut ready = false;
        for i in 0..6 {
            match m.cmd_none(x, h, &[0; 6]) {
                Ok(()) => { ready = true; break; }
                Err(MscError::Scsi { sense_key, asc, .. }) => { m.log.push(format!("TEST UNIT READY {}: sense {:x}/{:02x}", i + 1, sense_key, asc)); h.sleep_ms(300); }
                Err(e) => return Err(e),
            }
        }
        if !ready { return Err(MscError::NoMedia); }
        let cap = m.cmd_in(x, h, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], 8)?;
        if cap.len() < 8 { return Err(MscError::Bad("READ CAPACITY curto".into())); }
        let last = u32::from_be_bytes([cap[0], cap[1], cap[2], cap[3]]);
        m.block_size = u32::from_be_bytes([cap[4], cap[5], cap[6], cap[7]]);
        m.blocks = last as u64 + 1;
        if last == 0xFFFF_FFFF {
            let mut c16 = [0u8; 16];
            c16[0] = 0x9E; c16[1] = 0x10; c16[13] = 32;
            let c = m.cmd_in(x, h, &c16, 32)?;
            if c.len() >= 12 { m.blocks = u64::from_be_bytes(c[0..8].try_into().unwrap()) + 1; m.block_size = u32::from_be_bytes([c[8], c[9], c[10], c[11]]); }
        }
        if m.block_size == 0 || m.block_size > 4096 || !m.block_size.is_power_of_two() { return Err(MscError::Bad(format!("tamanho de bloco estranho: {}", m.block_size))); }
        m.log.push(format!("capacidade: {} blocos de {} bytes ({} MiB)", m.blocks, m.block_size, m.blocks * m.block_size as u64 >> 20));
        Ok(m)
    }

    pub fn label(&self) -> String {
        let s = format!("{} {}", self.vendor, self.product);
        let s = s.trim();
        if s.is_empty() { "Pendrive".into() } else { s.into() }
    }

    /// Tempo limite da transferência: o normal, ou o paciente quando o chamador pode esperar.
    fn to(&self, h: &dyn Hw) -> u64 { if h.patient() { self.to.max(PATIENT_TIMEOUT) } else { self.to } }

    fn clear_halt(&mut self, x: &mut Xhci, h: &mut dyn Hw, dci: u8, _addr: u8) {
        // reset_endpoint executa a sequencia xHCI completa:
        // Reset Endpoint -> CLEAR_FEATURE(ENDPOINT_HALT) -> Set TR Dequeue.
        let _ = x.reset_endpoint(h, self.slot, dci);
    }

    /// Um comando BOT. `dir_in`: dados do dispositivo para o host. Devolve os dados lidos.
    fn bot(&mut self, x: &mut Xhci, h: &mut dyn Hw, cb: &[u8], dir_in: bool, len: usize, out: Option<&[u8]>) -> Result<Vec<u8>, MscError> {
        let r = self.bot_once(x, h, cb, dir_in, len, out);
        if matches!(r, Err(MscError::Usb(Error::Timeout(_))) | Err(MscError::Phase)) { self.reset_recovery(x, h); }
        r
    }

    /// "Reset recovery" do Bulk-Only: Mass Storage Reset + limpar o halt dos dois endpoints.
    fn reset_recovery(&mut self, x: &mut Xhci, h: &mut dyn Hw) {
        let _ = x.control(h, self.slot, 0x21, 0xFF, 0, self.st.iface as u16, 0, None);
        self.clear_halt(x, h, self.st.in_dci, self.st.in_addr);
        self.clear_halt(x, h, self.st.out_dci, self.st.out_addr);
    }

    fn bot_once(&mut self, x: &mut Xhci, h: &mut dyn Hw, cb: &[u8], dir_in: bool, len: usize, out: Option<&[u8]>) -> Result<Vec<u8>, MscError> {
        self.tag = self.tag.wrapping_add(1);
        let mut cbw = [0u8; 31];
        cbw[0..4].copy_from_slice(&CBW_SIG.to_le_bytes());
        cbw[4..8].copy_from_slice(&self.tag.to_le_bytes());
        cbw[8..12].copy_from_slice(&(len as u32).to_le_bytes());
        cbw[12] = if dir_in && len > 0 { 0x80 } else { 0 };
        cbw[13] = self.lun;
        cbw[14] = cb.len() as u8;
        cbw[15..15 + cb.len()].copy_from_slice(cb);
        let to = self.to(h);
        x.bulk_out(h, self.slot, self.st.out_dci, &cbw, to)?;
        let mut data = Vec::new();
        let mut stalled = false;
        if len > 0 {
            if dir_in {
                let mut buf = vec![0u8; len];
                match x.bulk_in(h, self.slot, self.st.in_dci, &mut buf, to) {
                    Ok(n) => { buf.truncate(n); data = buf; }
                    Err(Error::Stall) => { self.clear_halt(x, h, self.st.in_dci, self.st.in_addr); stalled = true; }
                    Err(e) => return Err(e.into()),
                }
            } else {
                match x.bulk_out(h, self.slot, self.st.out_dci, out.unwrap_or(&[]), to) {
                    Ok(()) => {}
                    Err(Error::Stall) => { self.clear_halt(x, h, self.st.out_dci, self.st.out_addr); stalled = true; }
                    Err(e) => return Err(e.into()),
                }
            }
        }
        let mut csw = [0u8; 13];
        let mut n = x.bulk_in(h, self.slot, self.st.in_dci, &mut csw, to);
        if matches!(n, Err(Error::Stall)) { self.clear_halt(x, h, self.st.in_dci, self.st.in_addr); n = x.bulk_in(h, self.slot, self.st.in_dci, &mut csw, to); }
        let n = n?;
        if n != 13 || u32::from_le_bytes([csw[0], csw[1], csw[2], csw[3]]) != CSW_SIG || u32::from_le_bytes([csw[4], csw[5], csw[6], csw[7]]) != self.tag { return Err(MscError::Phase); }
        match csw[12] {
            0 => { let _ = stalled; Ok(data) }
            1 => { let (k, a, q) = self.sense(x, h)?; Err(MscError::Scsi { sense_key: k, asc: a, ascq: q }) }
            _ => Err(MscError::Phase),
        }
    }

    fn sense(&mut self, x: &mut Xhci, h: &mut dyn Hw) -> Result<(u8, u8, u8), MscError> {
        // REQUEST SENSE sem recursao: se este tambem falhar, desiste
        self.tag = self.tag.wrapping_add(1);
        let mut cbw = [0u8; 31];
        cbw[0..4].copy_from_slice(&CBW_SIG.to_le_bytes());
        cbw[4..8].copy_from_slice(&self.tag.to_le_bytes());
        cbw[8..12].copy_from_slice(&18u32.to_le_bytes());
        cbw[12] = 0x80; cbw[13] = self.lun; cbw[14] = 6;
        cbw[15] = 0x03; cbw[19] = 18;
        let to = self.to(h);
        x.bulk_out(h, self.slot, self.st.out_dci, &cbw, to)?;
        let mut buf = [0u8; 18];
        let got = match x.bulk_in(h, self.slot, self.st.in_dci, &mut buf, to) { Ok(n) => n, Err(Error::Stall) => { self.clear_halt(x, h, self.st.in_dci, self.st.in_addr); 0 } Err(e) => return Err(e.into()) };
        let mut csw = [0u8; 13];
        let mut r = x.bulk_in(h, self.slot, self.st.in_dci, &mut csw, to);
        if matches!(r, Err(Error::Stall)) { self.clear_halt(x, h, self.st.in_dci, self.st.in_addr); r = x.bulk_in(h, self.slot, self.st.in_dci, &mut csw, to); }
        r?;
        if got < 14 { return Ok((0, 0, 0)); }
        Ok((buf[2] & 0xF, buf[12], buf[13]))
    }

    fn cmd_in(&mut self, x: &mut Xhci, h: &mut dyn Hw, cb: &[u8], len: usize) -> Result<Vec<u8>, MscError> { self.bot(x, h, cb, true, len, None) }
    fn cmd_none(&mut self, x: &mut Xhci, h: &mut dyn Hw, cb: &[u8]) -> Result<(), MscError> { self.bot(x, h, cb, false, 0, None).map(|_| ()) }

    fn rw_cdb(&self, write: bool, lba: u64, count: u32) -> Vec<u8> {
        if lba + count as u64 > 0x1_0000_0000 || count > 0xFFFF {
            let mut c = vec![0u8; 16];
            c[0] = if write { 0x8A } else { 0x88 };
            c[2..10].copy_from_slice(&lba.to_be_bytes());
            c[10..14].copy_from_slice(&count.to_be_bytes());
            c
        } else {
            let mut c = vec![0u8; 10];
            c[0] = if write { 0x2A } else { 0x28 };
            c[2..6].copy_from_slice(&(lba as u32).to_be_bytes());
            c[7..9].copy_from_slice(&(count as u16).to_be_bytes());
            c
        }
    }

    /// **Ejetar com segurança** (Bulk-Only): descarrega o cache do pendrive (SYNCHRONIZE CACHE), libera a trava da mídia (PREVENT ALLOW MEDIUM REMOVAL)
    /// e para a unidade (START STOP UNIT com LoEj). Quem chama já gravou o sistema de arquivos. "Comando não suportado" é aceito (muitos pendrives
    /// não têm cache nem bandeja); erro de verdade ao sincronizar (tempo esgotado, falha de fase) é devolvido: os dados podem não ter chegado.
    pub fn eject(&mut self, x: &mut Xhci, h: &mut dyn Hw) -> Result<(), MscError> {
        match self.cmd_none(x, h, &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0]) {
            Ok(()) => self.log.push("ejetar: cache sincronizado".into()),
            Err(MscError::Scsi { sense_key, asc, .. }) if sense_key == 5 => self.log.push(format!("ejetar: SYNCHRONIZE CACHE não suportado (asc {:#04x}); seguindo", asc)),
            Err(e) => { self.log.push(format!("ejetar: sincronizar o cache FALHOU: {}", e.text())); return Err(e); }
        }
        for (nome, cb) in [("liberar a trava da mídia", [0x1Eu8, 0, 0, 0, 0, 0].as_slice()), ("parar a unidade", [0x1B, 0, 0, 0, 0x02, 0].as_slice())] {
            match self.cmd_none(x, h, cb) {
                Ok(()) => self.log.push(format!("ejetar: {nome}: ok")),
                Err(e) => self.log.push(format!("ejetar: {nome}: {} (ignorado)", e.text())),
            }
        }
        Ok(())
    }

    /// (máximo de bytes por leitura agora, tempo limite de cada transferência em ms) — para o visor de diagnóstico
    pub fn io_info(&self) -> (usize, u64) { (self.cap_bytes.min(BULK_BUF), self.to) }

    pub fn max_blocks_per_io(&self) -> u32 { ((self.cap_bytes.min(BULK_BUF) as u32) / self.block_size).max(1) }

    /// Le `count` blocos a partir de `lba` (em pedacos de ate 64 KiB).
    pub fn read(&mut self, x: &mut Xhci, h: &mut dyn Hw, lba: u64, count: u32, out: &mut Vec<u8>) -> Result<(), MscError> {
        if lba + count as u64 > self.blocks { return Err(MscError::Bad("leitura alem do fim do pendrive".into())); }
        let (mut l, mut left) = (lba, count);
        let mut timeouts = 0;
        while left > 0 {
            let n = left.min(self.max_blocks_per_io());
            let cb = self.rw_cdb(false, l, n);
            match self.cmd_in(x, h, &cb, (n * self.block_size) as usize) {
                Ok(d) => {
                    if d.len() != (n * self.block_size) as usize { return Err(MscError::Phase); }
                    out.extend_from_slice(&d);
                    l += n as u64; left -= n;
                    self.ok_streak += 1;
                    if self.ok_streak >= 48 && self.cap_bytes < START_READ_BYTES { self.cap_bytes = (self.cap_bytes * 2).min(START_READ_BYTES); self.ok_streak = 0; }
                }
                // estourou o tempo: alguns pendrives travam com leituras grandes. Já houve "reset recovery"; tenta de novo com metade do tamanho
                Err(MscError::Usb(Error::Timeout(w))) => {
                    timeouts += 1;
                    self.ok_streak = 0;
                    if timeouts > 2 || self.cap_bytes <= 4096 { return Err(MscError::Usb(Error::Timeout(w))); }
                    self.cap_bytes = (self.cap_bytes / 4).max(4096);
                    self.log.push(format!("leitura de {} blocos em {} estourou o tempo: passa a ler no máximo {} KiB por vez", n, l, self.cap_bytes / 1024));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn write(&mut self, x: &mut Xhci, h: &mut dyn Hw, lba: u64, data: &[u8]) -> Result<(), MscError> {
        let bs = self.block_size as usize;
        if data.len() % bs != 0 { return Err(MscError::Bad("escrita fora do tamanho de bloco".into())); }
        let count = (data.len() / bs) as u64;
        if lba + count > self.blocks { return Err(MscError::Bad("escrita alem do fim do pendrive".into())); }
        let (mut l, mut off) = (lba, 0usize);
        while off < data.len() {
            let n = ((data.len() - off) / bs).min(self.max_blocks_per_io() as usize);
            let cb = self.rw_cdb(true, l, n as u32);
            match self.bot(x, h, &cb, false, n * bs, Some(&data[off..off + n * bs])) {
                Ok(_) => {}
                Err(MscError::Scsi { sense_key: 7, .. }) => return Err(MscError::ReadOnlyMedia),
                Err(e) => return Err(e),
            }
            l += n as u64; off += n * bs;
        }
        Ok(())
    }
}
