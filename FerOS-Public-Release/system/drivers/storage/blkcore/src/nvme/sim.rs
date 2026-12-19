//! Controlador NVMe simulado (para os testes): registradores, filas na "memória física", Identify, criação de filas,
//! leitura/gravação/flush num disco em memória. Segue a especificação no que o driver usa e confere o que ele manda
//! (endereços dentro da memória de DMA, tamanhos de fila, CID, fase, sem interrupção).
use super::NvmeHw;
use std::vec::Vec;

pub struct SimNvme {
    pub mem: Vec<u8>,
    pub pa: u64,
    pub disk: Vec<u8>,
    pub lbads: u32,
    pub mqes: u16,
    pub dstrd: u32,
    pub cc: u32,
    pub csts: u32,
    pub aqa: u32,
    pub asq: u64,
    pub acq: u64,
    pub intms: u32,
    /// (base física, tamanho, cabeça) das filas de submissão: [admin, E/S]
    sq: [(u64, u16, u16); 2],
    /// (base física, tamanho, cauda, fase) das filas de conclusão
    cq: [(u64, u16, u16, bool); 2],
    pub time: u64,
    /// O controlador demora isto (leituras de CSTS) para ficar pronto depois de CC.EN.
    pub ready_after: u32,
    reads_since_en: u32,
    pub never_ready: bool,
    pub flushes: u32,
    pub writes: u32,
    pub reads: u32,
    pub vwc: bool,
    /// C22.8: MDTS do Identify (0 = sem limite).
    pub mdts: u8,
    /// C22.8: maior comando de E/S recebido (bytes).
    pub max_seen: usize,
    /// O firmware deixou o controlador ligado (o driver tem de desligar antes de reconfigurar).
    pub firmware_left_enabled: bool,
    pub log: Vec<&'static str>,
}

impl SimNvme {
    pub fn new(blocks: u64, lbads: u32) -> SimNvme {
        SimNvme {
            mem: std::vec![0; super::DMA_BYTES], pa: 0x1_2340_0000, disk: std::vec![0; (blocks << lbads) as usize], lbads, mqes: 255, dstrd: 0,
            cc: 0, csts: 0, aqa: 0, asq: 0, acq: 0, intms: 0, sq: [(0, 0, 0); 2], cq: [(0, 0, 0, true); 2], time: 0, ready_after: 3,
            reads_since_en: 0, never_ready: false, flushes: 0, writes: 0, reads: 0, vwc: true, mdts: 5, max_seen: 0, firmware_left_enabled: false, log: Vec::new(),
        }
    }
    fn at(&self, pa: u64, len: usize) -> usize {
        let off = pa.checked_sub(self.pa).expect("endereco abaixo da memoria de DMA") as usize;
        assert!(off + len <= self.mem.len(), "endereco fora da memoria de DMA: {pa:#x}+{len}");
        off
    }
    fn rd32(&self, pa: u64) -> u32 { let o = self.at(pa, 4); u32::from_le_bytes(self.mem[o..o + 4].try_into().unwrap()) }
    fn wr32(&mut self, pa: u64, v: u32) { let o = self.at(pa, 4); self.mem[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
    fn blocks(&self) -> u64 { (self.disk.len() >> self.lbads) as u64 }

    fn complete(&mut self, q: usize, cid: u16, status: u16) {
        let (base, size, tail, phase) = self.cq[q];
        let e = base + tail as u64 * 16;
        let sqhd = self.sq[q].2 as u32;
        self.wr32(e, 0);
        self.wr32(e + 4, 0);
        self.wr32(e + 8, sqhd | (q as u32) << 16);
        self.wr32(e + 12, cid as u32 | (phase as u32) << 16 | (status as u32) << 17);
        let nt = (tail + 1) % size;
        self.cq[q] = (base, size, nt, if nt == 0 { !phase } else { phase });
    }

    fn run_sq(&mut self, q: usize, new_tail: u16) {
        let (base, size, _) = self.sq[q];
        assert!(size > 0, "fila {q} nao existe");
        assert!(new_tail < size, "cauda fora da fila");
        while self.sq[q].2 != new_tail {
            let head = self.sq[q].2;
            let e = base + head as u64 * 64;
            let w: Vec<u32> = (0..16).map(|i| self.rd32(e + 4 * i)).collect();
            self.sq[q].2 = (head + 1) % size;
            let (op, cid, nsid) = (w[0] & 0xFF, (w[0] >> 16) as u16, w[1]);
            let prp1 = w[6] as u64 | (w[7] as u64) << 32;
            let prp2 = w[8] as u64 | (w[9] as u64) << 32;
            let st = if q == 0 { self.admin(op, nsid, prp1, &w) } else { self.io(op, nsid, (prp1, prp2), &w) };
            self.complete(q, cid, st);
        }
    }

    fn admin(&mut self, op: u32, nsid: u32, prp1: u64, w: &[u32]) -> u16 {
        match op {
            0x06 => {
                let o = self.at(prp1, 4096);
                for b in &mut self.mem[o..o + 4096] { *b = 0; }
                match w[10] & 0xFF {
                    1 => {
                        self.mem[o + 4..o + 24].copy_from_slice(b"SIM-SERIAL-0000001  ");
                        let mut model = [b' '; 40];
                        model[..20].copy_from_slice(b"KBG30ZPZ128G TOSHIBA");
                        self.mem[o + 24..o + 64].copy_from_slice(&model);
                        self.mem[o + 525] = self.vwc as u8;
                        self.mem[o + 77] = self.mdts;
                        0
                    }
                    2 => { self.mem[o..o + 4].copy_from_slice(&1u32.to_le_bytes()); 0 }
                    0 => {
                        if nsid != 1 { return 0x0B; } // namespace invalido
                        let n = self.blocks();
                        self.mem[o..o + 8].copy_from_slice(&n.to_le_bytes());
                        self.mem[o + 8..o + 16].copy_from_slice(&n.to_le_bytes());
                        self.mem[o + 26] = 1;                       // FLBAS: o formato 1 esta em uso
                        self.mem[o + 128 + 2] = 9;                  // formato 0: 512 B
                        self.mem[o + 132 + 2] = self.lbads as u8;   // formato 1: o deste disco
                        0
                    }
                    _ => 0x02,
                }
            }
            0x05 => {
                assert_eq!(w[11] & 2, 0, "o driver sonda: a fila de conclusao deve ser criada sem interrupcao");
                assert_eq!(w[11] & 1, 1, "fila contigua");
                assert_eq!(w[10] & 0xFFFF, 1);
                let size = ((w[10] >> 16) + 1) as u16;
                assert!(size <= self.mqes + 1);
                self.at(prp1, size as usize * 16);
                self.cq[1] = (prp1, size, 0, true);
                0
            }
            0x01 => {
                assert_eq!(w[11] >> 16, 1, "a fila de submissao de E/S aponta para a de conclusao 1");
                assert!(self.cq[1].1 > 0, "a fila de conclusao vem antes");
                let size = ((w[10] >> 16) + 1) as u16;
                self.at(prp1, size as usize * 64);
                self.sq[1] = (prp1, size, 0);
                0
            }
            _ => 0x01,
        }
    }

    /// Páginas de uma transferência de `len` bytes pelos PRPs (PRP1, PRP2 página ou lista), como a especificação manda.
    fn pages(&self, (prp1, prp2): (u64, u64), len: usize) -> Vec<u64> {
        assert_eq!(prp1 % 4096, 0, "o driver usa PRP1 alinhado");
        let n = len.div_ceil(4096);
        let mut v = std::vec![prp1];
        if n == 2 { v.push(prp2); }
        if n > 2 {
            assert_eq!(prp2 % 8, 0);
            assert!(n - 1 <= 512, "lista de PRPs maior que uma pagina");
            for k in 0..n - 1 { v.push(self.rd32(prp2 + 8 * k as u64) as u64 | (self.rd32(prp2 + 8 * k as u64 + 4) as u64) << 32); }
        }
        for &p in &v { assert_eq!(p % 4096, 0, "entrada de PRP desalinhada"); self.at(p, 4096.min(len)); }
        v
    }

    fn io(&mut self, op: u32, nsid: u32, prp: (u64, u64), w: &[u32]) -> u16 {
        if nsid != 1 { return 0x0B; }
        let bs = 1usize << self.lbads;
        match op {
            0x00 => { self.flushes += 1; 0 }
            0x01 | 0x02 => {
                let slba = w[10] as u64 | (w[11] as u64) << 32;
                let n = (w[12] & 0xFFFF) as u64 + 1;
                let len = n as usize * bs;
                if self.mdts != 0 { assert!(len <= 4096 << self.mdts, "comando maior que o MDTS"); }
                if slba + n > self.blocks() { return 0x80; } // LBA fora do namespace
                self.max_seen = self.max_seen.max(len);
                let pages = self.pages(prp, len);
                let d = slba as usize * bs;
                if op == 0x02 { self.reads += 1; } else { self.writes += 1; }
                for (k, pa) in pages.into_iter().enumerate() {
                    let a = k * 4096;
                    let m = (len - a).min(4096);
                    let o = self.at(pa, m);
                    if op == 0x02 { let src = self.disk[d + a..d + a + m].to_vec(); self.mem[o..o + m].copy_from_slice(&src); }
                    else { let src = self.mem[o..o + m].to_vec(); self.disk[d + a..d + a + m].copy_from_slice(&src); }
                }
                0
            }
            _ => 0x01,
        }
    }
}

impl NvmeHw for SimNvme {
    fn r32(&mut self, off: usize) -> u32 {
        let cap = (self.mqes as u64) | 1 << 16 | 20u64 << 24 | (self.dstrd as u64) << 32 | 1 << 37;
        match off {
            0x00 => cap as u32,
            0x04 => (cap >> 32) as u32,
            0x08 => 0x0001_0300,
            0x0C => self.intms,
            0x14 => if self.firmware_left_enabled { self.cc | 1 } else { self.cc },
            0x1C => {
                if self.firmware_left_enabled { return 1; }
                if self.cc & 1 != 0 && self.csts & 1 == 0 && !self.never_ready {
                    self.reads_since_en += 1;
                    if self.reads_since_en >= self.ready_after { self.csts |= 1; }
                }
                if self.cc & (3 << 14) != 0 { self.csts = (self.csts & !(3 << 2)) | 2 << 2; }
                self.csts
            }
            0x24 => self.aqa,
            _ => 0,
        }
    }
    fn w32(&mut self, off: usize, v: u32) {
        let db = |k: usize| 0x1000 + k * (4 << self.dstrd);
        match off {
            0x0C => self.intms |= v,
            0x14 => {
                if self.firmware_left_enabled { self.firmware_left_enabled = false; self.log.push("o driver desligou o que o firmware deixou ligado"); }
                if v & 1 == 0 { self.csts &= !1; self.reads_since_en = 0; }
                else if self.cc & 1 == 0 {
                    assert_eq!((v >> 16) & 0xF, 6, "IOSQES = 64 B");
                    assert_eq!((v >> 20) & 0xF, 4, "IOCQES = 16 B");
                    assert_eq!((v >> 7) & 0xF, 0, "paginas de 4 KiB");
                    let (asqs, acqs) = ((self.aqa & 0xFFF) as u16 + 1, ((self.aqa >> 16) & 0xFFF) as u16 + 1);
                    self.at(self.asq, asqs as usize * 64);
                    self.at(self.acq, acqs as usize * 16);
                    self.sq[0] = (self.asq, asqs, 0);
                    self.cq[0] = (self.acq, acqs, 0, true);
                    self.log.push("ligado");
                }
                self.cc = v;
            }
            0x24 => self.aqa = v,
            0x28 => self.asq = (self.asq & !0xFFFF_FFFF) | v as u64,
            0x2C => self.asq = (self.asq & 0xFFFF_FFFF) | (v as u64) << 32,
            0x30 => self.acq = (self.acq & !0xFFFF_FFFF) | v as u64,
            0x34 => self.acq = (self.acq & 0xFFFF_FFFF) | (v as u64) << 32,
            o if o == db(0) => { assert!(self.csts & 1 != 0, "campainha com o controlador desligado"); self.run_sq(0, v as u16); }
            o if o == db(2) => self.run_sq(1, v as u16),
            _ => {}
        }
    }
    fn mem_r32(&mut self, off: usize) -> u32 { u32::from_le_bytes(self.mem[off..off + 4].try_into().unwrap()) }
    fn mem_w32(&mut self, off: usize, v: u32) { self.mem[off..off + 4].copy_from_slice(&v.to_le_bytes()); }
    fn mem(&mut self) -> &mut [u8] { &mut self.mem }
    fn mem_pa(&self) -> u64 { self.pa }
    fn now_ms(&mut self) -> u64 { self.time += 1; self.time }
}
