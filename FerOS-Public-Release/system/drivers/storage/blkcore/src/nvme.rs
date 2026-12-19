//! NVMe por sondagem (NVM Express 1.x, base): o suficiente para ler, gravar e esvaziar o cache de um SSD.
//!
//! Memória de DMA (uma região fisicamente contígua de [`DMA_BYTES`]):
//!
//! | deslocamento | uso |
//! |---|---|
//! | `0x0000` | fila de submissão de administração (64 × 64 B) |
//! | `0x1000` | fila de conclusão de administração (64 × 16 B) |
//! | `0x2000` | fila de submissão de E/S |
//! | `0x3000` | fila de conclusão de E/S |
//! | `0x4000` | lista de PRPs (C22.8: até 512 páginas por comando) |
//! | `0x5000` | buffer de dados ([`BUF_PAGES`] páginas: 64 KiB do lote do kernel + 1 bloco de folga para o desalinhado) |
//!
//! Sem interrupções: as filas de E/S são criadas com IEN = 0, o INTMS mascara os vetores e o driver espera a fase da
//! entrada de conclusão mudar. C22.8: um lote do kernel (até 128 setores seguidos) é UM comando de leitura/gravação
//! (PRP1 + PRP2 ou lista de PRPs), respeitando o MDTS do controlador; antes era um comando por setor de 512 B (e, com
//! bloco de 4 KiB, ler o bloco inteiro 8 vezes, e gravar = ler + gravar por setor).
use crate::BlkError;

/// O hardware que o controlador enxerga: registradores (BAR0), memória de DMA e relógio.
pub trait NvmeHw {
    fn r32(&mut self, off: usize) -> u32;
    fn w32(&mut self, off: usize, v: u32);
    /// Palavras da memória de DMA (acesso volátil no driver de verdade: o controlador escreve nela).
    fn mem_r32(&mut self, off: usize) -> u32;
    fn mem_w32(&mut self, off: usize, v: u32);
    /// A memória de DMA inteira (cópia de dados de/para o buffer).
    fn mem(&mut self) -> &mut [u8];
    /// Endereço físico do byte 0 da memória de DMA.
    fn mem_pa(&self) -> u64;
    fn now_ms(&mut self) -> u64;
    /// Ordem entre a memória de DMA e os registradores (cerca no driver de verdade).
    fn barrier(&mut self) {}
}

/// Páginas do buffer de dados (64 KiB + uma de folga para lotes desalinhados com blocos de 4 KiB).
pub const BUF_PAGES: usize = 17;
pub const DMA_BYTES: usize = (5 + BUF_PAGES) * 4096;
const ASQ: usize = 0x0000;
const ACQ: usize = 0x1000;
const IOSQ: usize = 0x2000;
const IOCQ: usize = 0x3000;
const PRPL: usize = 0x4000;
const BUF: usize = 0x5000;
const BUF_BYTES: usize = BUF_PAGES * 4096;
const QMAX: u16 = 64;

// registradores
const CAP: usize = 0x00;
const VS: usize = 0x08;
const INTMS: usize = 0x0C;
const CC: usize = 0x14;
const CSTS: usize = 0x1C;
const AQA: usize = 0x24;
const ASQ_R: usize = 0x28;
const ACQ_R: usize = 0x30;
const DOORBELLS: usize = 0x1000;

// comandos
const ADM_CREATE_SQ: u32 = 0x01;
const ADM_CREATE_CQ: u32 = 0x05;
const ADM_IDENTIFY: u32 = 0x06;
const IO_FLUSH: u32 = 0x00;
const IO_WRITE: u32 = 0x01;
const IO_READ: u32 = 0x02;

/// Prazo de um comando.
pub const CMD_TIMEOUT_MS: u64 = 5_000;

/// Um controlador pronto, com o namespace escolhido.
#[derive(Debug)]
pub struct Nvme {
    dstrd: u32,
    qsize: u16,
    a: Queue,
    io: Queue,
    cid: u16,
    pub nsid: u32,
    /// log2 do tamanho do bloco lógico (9 = 512 B, 12 = 4 KiB).
    pub lba_shift: u32,
    /// Blocos lógicos do namespace.
    pub nlba: u64,
    /// Modelo (40 bytes ASCII do Identify Controller).
    pub model: [u8; 40],
    pub serial: [u8; 20],
    /// Versão do controlador (`VS`: maior << 16 | menor << 8).
    pub version: u32,
    /// O controlador tem cache de gravação volátil (o flush importa).
    pub vwc: bool,
    /// C22.8: maior transferência de um comando (MDTS; 0 no Identify = sem limite, aqui o buffer).
    pub max_xfer: usize,
    /// C22.8: comandos de leitura/gravação mandados (para os testes e o log).
    pub cmds: u32,
}

#[derive(Debug, Clone, Copy)]
struct Queue { sq: usize, cq: usize, qid: u16, tail: u16, head: u16, phase: bool }

fn wait(hw: &mut dyn NvmeHw, ms: u64, what: &'static str, mut done: impl FnMut(&mut dyn NvmeHw) -> Result<bool, BlkError>) -> Result<(), BlkError> {
    let t0 = hw.now_ms();
    loop {
        if done(hw)? { return Ok(()); }
        if hw.now_ms().saturating_sub(t0) > ms { return Err(BlkError::Timeout(what)); }
    }
}

fn w64(hw: &mut dyn NvmeHw, off: usize, v: u64) { hw.w32(off, v as u32); hw.w32(off + 4, (v >> 32) as u32); }

impl Nvme {
    /// Desliga o controlador (se o firmware o deixou ligado), monta as filas de administração, liga, identifica e cria
    /// o par de filas de E/S. `nsid_hint`: 0 = o primeiro namespace ativo.
    pub fn init(hw: &mut dyn NvmeHw) -> Result<Nvme, BlkError> {
        let cap = hw.r32(CAP) as u64 | (hw.r32(CAP + 4) as u64) << 32;
        if cap == 0 || cap == u64::MAX { return Err(BlkError::Fatal("registradores do NVMe ausentes")); }
        let mqes = (cap & 0xFFFF) as u16; // entradas - 1
        let to_ms = (((cap >> 24) & 0xFF).max(1) * 500).clamp(2_000, 30_000);
        let dstrd = ((cap >> 32) & 0xF) as u32;
        let mpsmin = (cap >> 48) & 0xF;
        if (cap >> 37) & 1 == 0 { return Err(BlkError::Fatal("o controlador nao tem o conjunto de comandos NVM")); }
        if mpsmin != 0 { return Err(BlkError::Fatal("o controlador nao aceita paginas de 4 KiB")); }
        let version = hw.r32(VS);
        // 1. desliga (o firmware UEFI costuma deixar ligado) e espera RDY = 0
        let cc = hw.r32(CC);
        if cc & 1 != 0 { hw.w32(CC, cc & !1); }
        wait(hw, to_ms, "CSTS.RDY=0", |h| Ok(h.r32(CSTS) & 1 == 0))?;
        // 2. filas de administração zeradas
        for b in hw.mem()[..BUF].iter_mut() { *b = 0; }
        let qsize = QMAX.min(mqes.saturating_add(1)).max(2);
        hw.w32(AQA, ((qsize as u32 - 1) << 16) | (qsize as u32 - 1));
        let pa = hw.mem_pa();
        w64(hw, ASQ_R, pa + ASQ as u64);
        w64(hw, ACQ_R, pa + ACQ as u64);
        hw.w32(INTMS, 0xFFFF_FFFF); // sem interrupcao por pino/MSI: o driver sonda
        // 3. liga: entradas de 64 B (SQ) e 16 B (CQ), paginas de 4 KiB, conjunto NVM, arbitragem round-robin
        hw.barrier();
        hw.w32(CC, (4 << 20) | (6 << 16) | 1);
        wait(hw, to_ms, "CSTS.RDY=1", |h| {
            let s = h.r32(CSTS);
            if s == u32::MAX { return Err(BlkError::Fatal("o controlador sumiu (CSTS=0xFFFFFFFF)")); }
            if s & 2 != 0 { return Err(BlkError::Fatal("falha grave do controlador (CSTS.CFS)")); }
            Ok(s & 1 != 0)
        })?;
        let mut n = Nvme {
            dstrd, qsize, cid: 0, nsid: 0, lba_shift: 9, nlba: 0, model: [b' '; 40], serial: [b' '; 20], version, vwc: false, max_xfer: BUF_BYTES, cmds: 0,
            a: Queue { sq: ASQ, cq: ACQ, qid: 0, tail: 0, head: 0, phase: true },
            io: Queue { sq: IOSQ, cq: IOCQ, qid: 1, tail: 0, head: 0, phase: true },
        };
        // 4. Identify Controller (CNS 1)
        n.admin(hw, ADM_IDENTIFY, 0, pa + BUF as u64, [1, 0, 0, 0, 0, 0])?;
        let id = &hw.mem()[BUF..BUF + 4096];
        n.serial.copy_from_slice(&id[4..24]);
        n.model.copy_from_slice(&id[24..64]);
        n.vwc = id[525] & 1 != 0;
        let mdts = id[77] as u32;
        if mdts != 0 { n.max_xfer = BUF_BYTES.min(4096usize << mdts.min(20)); }
        // 5. o primeiro namespace ativo (CNS 2); controladores 1.0 sem a lista: o 1
        let mut nsid = 1;
        if version >= 0x0001_0100 && n.admin(hw, ADM_IDENTIFY, 0, pa + BUF as u64, [2, 0, 0, 0, 0, 0]).is_ok() {
            let first = u32::from_le_bytes([hw.mem()[BUF], hw.mem()[BUF + 1], hw.mem()[BUF + 2], hw.mem()[BUF + 3]]);
            if first != 0 { nsid = first; }
        }
        // 6. Identify Namespace (CNS 0): tamanho e formato do bloco
        n.admin(hw, ADM_IDENTIFY, nsid, pa + BUF as u64, [0, 0, 0, 0, 0, 0])?;
        let m = hw.mem();
        let nsze = u64::from_le_bytes(m[BUF..BUF + 8].try_into().unwrap());
        let flbas = (m[BUF + 26] & 0xF) as usize;
        let lbaf = BUF + 128 + 4 * flbas;
        let ms = u16::from_le_bytes([m[lbaf], m[lbaf + 1]]);
        let lbads = m[lbaf + 2] as u32;
        if nsze == 0 { return Err(BlkError::Fatal("namespace vazio")); }
        if !(9..=12).contains(&lbads) || ms != 0 { return Err(BlkError::Fatal("formato de bloco nao suportado (so 512 B a 4 KiB, sem metadados)")); }
        n.nsid = nsid;
        n.nlba = nsze;
        n.lba_shift = lbads;
        // 7. filas de E/S: conclusao primeiro (IEN = 0, contigua), depois submissao ligada a ela
        for b in hw.mem()[IOSQ..BUF].iter_mut() { *b = 0; }
        let qs = n.qsize as u32 - 1;
        n.admin(hw, ADM_CREATE_CQ, 0, pa + IOCQ as u64, [(qs << 16) | 1, 1, 0, 0, 0, 0])?;
        n.admin(hw, ADM_CREATE_SQ, 0, pa + IOSQ as u64, [(qs << 16) | 1, (1 << 16) | 1, 0, 0, 0, 0])?;
        Ok(n)
    }

    /// Setores de 512 bytes do namespace (o protocolo do kernel endereça setores com 32 bits: até 2 TiB).
    pub fn sectors(&self) -> u64 { (self.nlba << (self.lba_shift - 9)).min(u32::MAX as u64) }

    fn doorbell(&self, qid: u16, cq: bool) -> usize { DOORBELLS + (2 * qid as usize + cq as usize) * (4 << self.dstrd) }

    fn admin(&mut self, hw: &mut dyn NvmeHw, opcode: u32, nsid: u32, prp1: u64, cdw: [u32; 6]) -> Result<u32, BlkError> {
        let mut q = self.a;
        let r = self.submit(hw, &mut q, opcode, nsid, (prp1, 0), cdw);
        self.a = q;
        r
    }
    fn io_cmd(&mut self, hw: &mut dyn NvmeHw, opcode: u32, prp: (u64, u64), cdw: [u32; 6]) -> Result<u32, BlkError> {
        let mut q = self.io;
        let r = self.submit(hw, &mut q, opcode, self.nsid, prp, cdw);
        self.io = q;
        r
    }

    /// Escreve a entrada na fila, toca a campainha e espera a conclusão (fase). Devolve o DW0 da conclusão.
    fn submit(&mut self, hw: &mut dyn NvmeHw, q: &mut Queue, opcode: u32, nsid: u32, (prp1, prp2): (u64, u64), cdw: [u32; 6]) -> Result<u32, BlkError> {
        self.cid = self.cid.wrapping_add(1);
        let cid = self.cid;
        let e = q.sq + q.tail as usize * 64;
        let mut w = [0u32; 16];
        w[0] = opcode | (cid as u32) << 16;
        w[1] = nsid;
        w[6] = prp1 as u32;
        w[7] = (prp1 >> 32) as u32;
        w[8] = prp2 as u32;
        w[9] = (prp2 >> 32) as u32;
        w[10..16].copy_from_slice(&cdw);
        for (i, v) in w.iter().enumerate() { hw.mem_w32(e + 4 * i, *v); }
        q.tail = (q.tail + 1) % self.qsize;
        hw.barrier();
        hw.w32(self.doorbell(q.qid, false), q.tail as u32);
        let c = q.cq + q.head as usize * 16;
        let phase = q.phase;
        let mut dw3 = 0;
        wait(hw, CMD_TIMEOUT_MS, "conclusao do comando NVMe", |h| {
            dw3 = h.mem_r32(c + 12);
            if h.r32(CSTS) & 2 != 0 { return Err(BlkError::Fatal("falha grave do controlador (CSTS.CFS)")); }
            Ok(((dw3 >> 16) & 1 != 0) == phase)
        })?;
        hw.barrier();
        let dw0 = hw.mem_r32(c);
        q.head = (q.head + 1) % self.qsize;
        if q.head == 0 { q.phase = !q.phase; }
        hw.w32(self.doorbell(q.qid, true), q.head as u32);
        let status = (dw3 >> 17) & 0x7FFF;
        if (dw3 & 0xFFFF) as u16 != cid { return Err(BlkError::Fatal("conclusao de outro comando")); }
        if status != 0 { return Err(BlkError::Device(status)); }
        Ok(dw0)
    }

    /// C22.8: lê/grava `nblk` blocos lógicos a partir de `lba` de/para o início do buffer de DMA, num comando só.
    fn xfer(&mut self, hw: &mut dyn NvmeHw, write: bool, lba: u64, nblk: u64) -> Result<(), BlkError> {
        if nblk == 0 || lba.checked_add(nblk).is_none_or(|e| e > self.nlba) { return Err(BlkError::Range); }
        let len = (nblk << self.lba_shift) as usize;
        if len > BUF_BYTES.min(self.max_xfer).max(1 << self.lba_shift) { return Err(BlkError::Range); }
        let base = hw.mem_pa() + BUF as u64;
        let pages = len.div_ceil(4096);
        let prp2 = match pages {
            1 => 0,
            2 => base + 4096,
            _ => {
                for k in 1..pages { let v = base + 4096 * k as u64; hw.mem_w32(PRPL + 8 * (k - 1), v as u32); hw.mem_w32(PRPL + 8 * (k - 1) + 4, (v >> 32) as u32); }
                hw.mem_pa() + PRPL as u64
            }
        };
        self.cmds += 1;
        self.io_cmd(hw, if write { IO_WRITE } else { IO_READ }, (base, prp2), [lba as u32, (lba >> 32) as u32, (nblk - 1) as u32, 0, 0, 0]).map(|_| ())
    }

    /// Setores de 512 B por comando (folga de um bloco para o começo desalinhado com blocos de 4 KiB).
    fn run_sectors(&self) -> usize { (BUF_BYTES.min(self.max_xfer) >> 9).saturating_sub((1 << (self.lba_shift - 9)) - 1).max(1) }

    /// C22.8: lê `out.len() / 512` setores seguidos a partir de `sector` (um comando por até 64 KiB).
    pub fn read_run(&mut self, hw: &mut dyn NvmeHw, sector: u64, out: &mut [u8]) -> Result<(), BlkError> {
        let n = (out.len() / 512) as u64;
        if out.len() % 512 != 0 || sector.checked_add(n).is_none_or(|e| e > self.sectors()) { return Err(BlkError::Range); }
        let per = self.lba_shift - 9;
        let step = self.run_sectors();
        for (k, chunk) in out.chunks_mut(step * 512).enumerate() {
            let s = sector + (k * step) as u64;
            let cnt = (chunk.len() / 512) as u64;
            let (first, last) = (s >> per, (s + cnt - 1) >> per);
            self.xfer(hw, false, first, last - first + 1)?;
            let off = ((s - (first << per)) * 512) as usize;
            chunk.copy_from_slice(&hw.mem()[BUF + off..BUF + off + chunk.len()]);
        }
        Ok(())
    }

    /// C22.8: grava setores seguidos (um comando por até 64 KiB; com bloco de 4 KiB e começo/fim desalinhados, lê os
    /// blocos antes). `flush` = esvazia o cache do controlador UMA vez, no fim.
    pub fn write_run(&mut self, hw: &mut dyn NvmeHw, sector: u64, data: &[u8], flush: bool) -> Result<(), BlkError> {
        let n = (data.len() / 512) as u64;
        if data.len() % 512 != 0 || sector.checked_add(n).is_none_or(|e| e > self.sectors()) { return Err(BlkError::Range); }
        let per = self.lba_shift - 9;
        let mask = (1u64 << per) - 1;
        let step = self.run_sectors();
        for (k, chunk) in data.chunks(step * 512).enumerate() {
            let s = sector + (k * step) as u64;
            let cnt = (chunk.len() / 512) as u64;
            let (first, last) = (s >> per, (s + cnt - 1) >> per);
            if s & mask != 0 || (s + cnt) & mask != 0 { self.xfer(hw, false, first, last - first + 1)?; }
            let off = ((s - (first << per)) * 512) as usize;
            hw.mem()[BUF + off..BUF + off + chunk.len()].copy_from_slice(chunk);
            self.xfer(hw, true, first, last - first + 1)?;
        }
        if flush { self.flush(hw)?; }
        Ok(())
    }

    /// Lê o setor de 512 bytes `sector`.
    pub fn read512(&mut self, hw: &mut dyn NvmeHw, sector: u64, out: &mut [u8; 512]) -> Result<(), BlkError> { self.read_run(hw, sector, out) }

    /// Grava o setor `sector`. `flush` = esvazia o cache do controlador.
    pub fn write512(&mut self, hw: &mut dyn NvmeHw, sector: u64, data: &[u8; 512], flush: bool) -> Result<(), BlkError> { self.write_run(hw, sector, data, flush) }

    /// Tudo o que foi gravado vai para a memória não volátil.
    pub fn flush(&mut self, hw: &mut dyn NvmeHw) -> Result<(), BlkError> {
        if !self.vwc { return Ok(()); }
        self.io_cmd(hw, IO_FLUSH, (0, 0), [0; 6]).map(|_| ())
    }

    /// Antes de desligar ou entregar o controlador (opcional): pede o desligamento normal (CC.SHN = 01).
    pub fn shutdown(&mut self, hw: &mut dyn NvmeHw) {
        let cc = hw.r32(CC);
        hw.w32(CC, (cc & !(3 << 14)) | (1 << 14));
        let _ = wait(hw, 2_000, "CSTS.SHST", |h| Ok((h.r32(CSTS) >> 2) & 3 == 2));
    }
}

#[cfg(test)]
pub mod sim;

#[cfg(test)]
mod tests;
