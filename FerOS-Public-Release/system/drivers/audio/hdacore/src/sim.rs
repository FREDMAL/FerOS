//! Simulador de controlador HDA + codec (estilo ALC) para os testes: processa CORB/RIRB, guarda o que o driver programou e
//! "toca" o fluxo lendo a BDL e o buffer de DMA, capturando as amostras.
use crate::hw::*;
use alloc::{vec, vec::Vec};

pub struct Sim {
    pub regs: Vec<u8>,
    pub dma: Vec<u8>,
    pub phys: u64,
    pub clock: u64,
    pub codecs: u16,
    pub dead: bool,
    pub codec_mute: bool,
    pub hp_plugged: bool,
    corb_rp: usize,
    rirb_wp: usize,
    pub sets: Vec<(u16, u32, u32)>,
    pub played: Vec<u8>,
    hw_pos: usize,
    pub sd: usize,
    pub gcap: u32,
    pub unsolicited: bool,
    /// Realtek: registradores proprios ("coef") do widget 0x20 e o indice escolhido.
    pub coef: [u32; 256],
    coef_at: usize,
}

const SPEAKER: u16 = 5;
const HP: u16 = 6;

impl Sim {
    pub fn new() -> Sim {
        let mut s = Sim { regs: vec![0; 0x1000], dma: vec![0; DMA_TOTAL], phys: 0x0010_0000, clock: 0, codecs: 1, dead: false, codec_mute: false, hp_plugged: false, corb_rp: 0, rirb_wp: 0, sets: Vec::new(), played: Vec::new(), hw_pos: 0, sd: 1, gcap: 0x1101, unsolicited: false, coef: [0; 256], coef_at: 0 };
        s.coef[0x10] = 0x0220; // como sai do reset: EAPD automatico ligado (bit 9)
        s.put(reg::GCAP, 2, 0x1101);
        s.put(reg::CORBSIZE, 1, 0x40);
        s.put(reg::RIRBSIZE, 1, 0x40);
        s
    }
    fn put(&mut self, off: usize, w: u8, v: u32) { for i in 0..w as usize { self.regs[off + i] = (v >> (8 * i)) as u8; } }
    fn get(&self, off: usize, w: u8) -> u32 { (0..w as usize).fold(0u32, |a, i| a | (self.regs[off + i] as u32) << (8 * i)) }
    pub fn set_gcap(&mut self, v: u32) { self.gcap = v; self.put(reg::GCAP, 2, v); }
    pub fn last_set(&self, nid: u16, verb: u32) -> Option<u32> { self.sets.iter().rev().find(|s| s.0 == nid && s.1 == verb).map(|s| s.2) }
    pub fn sets_of(&self, nid: u16, verb: u32) -> Vec<u32> { self.sets.iter().filter(|s| s.0 == nid && s.1 == verb).map(|s| s.2).collect() }

    // ───────────── codec ─────────────
    fn params(&self, nid: u16, p: u32) -> u32 {
        const AMP: u32 = 0x8003_5727; // mudo, offset 0x27, 0x57 passos
        match (nid, p) {
            (0, 0) => 0x10EC_0298,
            (0, 2) => 0x0010_0003,
            (0, 4) => 0x0001_0001,
            (1, 5) => 1,
            (1, 4) => (2 << 16) | 31,
            (1, 0x11) => 3,
            (1, 0x12) | (1, 0x0D) => AMP,
            (_, 9) => match nid {
                2 | 3 => 5,
                4 => 2 << 20 | 1 | 2 | 4 | 0x100,
                SPEAKER | HP | 9 => 4 << 20 | 1 | 4 | 0x100,
                7 => 4 << 20 | 1 | 0x100,
                8 => 1 << 20 | 1 | 0x100,
                0x20 => 0xF << 20 | 0x40,
                _ => 0,
            },
            (_, 0x0E) => match nid { 4 => 2, SPEAKER => 1, HP => 2, 9 => 1, 8 => 1, _ => 0 },
            (_, 0x0C) => match nid { SPEAKER => 0x10 | 0x10000, HP => 0x10 | 4 | 0x10000, 9 => 0x10, 7 => 0x20, _ => 0 },
            _ => 0,
        }
    }
    fn conns(&self, nid: u16) -> Vec<u16> { match nid { 4 => vec![2, 3], SPEAKER => vec![4], HP => vec![3, 4], 9 => vec![2], 8 => vec![7], _ => vec![] } }
    fn handle(&mut self, cmd: u32) -> Option<u32> {
        if self.codec_mute { return None; }
        let (cad, nid) = ((cmd >> 28) as u8, ((cmd >> 20) & 0xFF) as u16);
        if cad != 0 { return None; }
        let top = (cmd >> 16) & 0xF;
        if nid == 0x20 && top == 5 { self.coef_at = (cmd & 0xFF) as usize; return Some(0); }
        if nid == 0x20 && (top == 4 || top == 0xC) {
            let v = self.coef[self.coef_at];
            if top == 4 { self.coef[self.coef_at] = cmd & 0xFFFF; }
            self.coef_at = (self.coef_at + 1) & 255; // o indice anda sozinho
            return Some(if top == 4 { 0 } else { v });
        }
        if top == 0xB { let s = self.sets_of(nid, 3); return Some(s.iter().rev().find(|&&p| p & (cmd & 0x8000) != 0).map_or(0, |p| p & 0xFF)); }
        if top == 2 || top == 3 { self.sets.push((nid, top, cmd & 0xFFFF)); return Some(0); }
        let (verb, pay) = ((cmd >> 8) & 0xFFF, cmd & 0xFF);
        if verb >> 8 == 7 { self.sets.push((nid, verb, pay)); return Some(0); }
        Some(match verb {
            0xF00 => self.params(nid, pay),
            0xF02 => { let c = self.conns(nid); (0..4).fold(0u32, |a, k| a | (*c.get(pay as usize + k).unwrap_or(&0) as u32) << (8 * k)) }
            0xF1C => match nid { SPEAKER => 0x8000_0000 | 1 << 20 | 0x0100_0000, HP => 2 << 20, 9 => 0x4000_0000 | 1 << 20, 7 => 0xA << 20, _ => 0 },
            0xF09 => if nid == HP && self.hp_plugged { 0x8000_0000 } else { 0 },
            0xF06 => self.last_set(nid, 0x706).unwrap_or(0),
            0xA00 => self.last_set(nid, 2).unwrap_or(0),
            0xF15 => self.last_set(1, 0x715).unwrap_or(0),
            _ => 0,
        })
    }
    fn run_corb(&mut self) {
        if self.get(reg::CORBCTL, 1) & 2 == 0 || self.get(reg::RIRBCTL, 1) & 2 == 0 { return; }
        assert_eq!(self.get(reg::CORBLBASE, 4) as u64 | (self.get(reg::CORBUBASE, 4) as u64) << 32, self.phys + CORB_OFF as u64, "base do CORB errada");
        assert_eq!(self.get(reg::RIRBLBASE, 4) as u64 | (self.get(reg::RIRBUBASE, 4) as u64) << 32, self.phys + RIRB_OFF as u64, "base do RIRB errada");
        let (n, rn) = (if self.get(reg::CORBSIZE, 1) & 3 == 2 { 256 } else if self.get(reg::CORBSIZE, 1) & 3 == 1 { 16 } else { 2 }, if self.get(reg::RIRBSIZE, 1) & 3 == 2 { 256 } else if self.get(reg::RIRBSIZE, 1) & 3 == 1 { 16 } else { 2 });
        let wp = self.get(reg::CORBWP, 2) as usize & 0xFF;
        while self.corb_rp != wp {
            self.corb_rp = (self.corb_rp + 1) % n;
            let o = CORB_OFF + self.corb_rp * 4;
            let cmd = u32::from_le_bytes([self.dma[o], self.dma[o + 1], self.dma[o + 2], self.dma[o + 3]]);
            if let Some(r) = self.handle(cmd) {
                if self.unsolicited {
                    // evento de jack (bit 4 do segundo dword) entra no RIRB antes da resposta de verdade
                    self.rirb_wp = (self.rirb_wp + 1) % rn;
                    let uo = RIRB_OFF + self.rirb_wp * 8;
                    self.dma[uo..uo + 4].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
                    self.dma[uo + 4..uo + 8].copy_from_slice(&0x10u32.to_le_bytes());
                }
                self.rirb_wp = (self.rirb_wp + 1) % rn;
                let ro = RIRB_OFF + self.rirb_wp * 8;
                self.dma[ro..ro + 4].copy_from_slice(&r.to_le_bytes());
                self.dma[ro + 4..ro + 8].copy_from_slice(&0u32.to_le_bytes());
                self.put(reg::RIRBWP, 2, self.rirb_wp as u32);
            }
        }
        self.put(reg::CORBRP, 2, self.corb_rp as u32);
    }

    // ───────────── fluxo ─────────────
    fn sdreg(&self, o: usize) -> usize { reg::sd(self.sd) + o }
    fn running(&self) -> bool { self.get(self.sdreg(reg::SD_CTL), 1) & 2 != 0 }
    /// O hardware consome `n` bytes: segue a BDL, captura em `played` e avança o LPIB.
    pub fn advance(&mut self, n: usize) {
        if !self.running() { return; }
        let cbl = self.get(self.sdreg(reg::SD_CBL), 4) as usize;
        let lvi = self.get(self.sdreg(reg::SD_LVI), 2) as usize + 1;
        let bdl = self.get(self.sdreg(reg::SD_BDPL), 4) as u64 | (self.get(self.sdreg(reg::SD_BDPU), 4) as u64) << 32;
        assert_eq!(bdl, self.phys + BDL_OFF as u64, "BDL errada");
        let mut ents: Vec<(usize, usize)> = Vec::new(); // (offset na dma, tamanho)
        for i in 0..lvi {
            let o = BDL_OFF + i * 16;
            let a = u32::from_le_bytes([self.dma[o], self.dma[o + 1], self.dma[o + 2], self.dma[o + 3]]) as u64 | (u32::from_le_bytes([self.dma[o + 4], self.dma[o + 5], self.dma[o + 6], self.dma[o + 7]]) as u64) << 32;
            let len = u32::from_le_bytes([self.dma[o + 8], self.dma[o + 9], self.dma[o + 10], self.dma[o + 11]]) as usize;
            ents.push(((a - self.phys) as usize, len));
        }
        assert_eq!(ents.iter().map(|e| e.1).sum::<usize>(), cbl, "a BDL precisa somar o CBL");
        for _ in 0..n {
            let mut p = self.hw_pos;
            let mut idx = 0;
            while p >= ents[idx].1 { p -= ents[idx].1; idx += 1; }
            self.played.push(self.dma[ents[idx].0 + p]);
            self.hw_pos = (self.hw_pos + 1) % cbl;
        }
        let pos = self.hw_pos as u32;
        self.put(self.sdreg(reg::SD_LPIB), 4, pos);
    }
}

impl Hw for Sim {
    fn rd(&mut self, off: usize, w: u8) -> u32 {
        if self.dead { return if w == 4 { 0xFFFF_FFFF } else if w == 2 { 0xFFFF } else { 0xFF }; }
        self.get(off, w)
    }
    fn wr(&mut self, off: usize, w: u8, v: u32) {
        if self.dead { return; }
        match (off, w) {
            (reg::GCTL, 4) => {
                if v & 1 == 0 { for b in self.regs[0x40..0x80].iter_mut() { *b = 0; } self.put(reg::CORBSIZE, 1, 0x40); self.put(reg::RIRBSIZE, 1, 0x40); self.put(reg::STATESTS, 2, 0); self.put(reg::GCTL, 4, 0); self.corb_rp = 0; self.rirb_wp = 0; }
                else if self.get(reg::GCTL, 4) & 1 == 0 { self.put(reg::GCTL, 4, 1); self.put(reg::STATESTS, 2, self.codecs as u32); }
            }
            (reg::CORBSIZE, 1) | (reg::RIRBSIZE, 1) => { let cur = self.get(off, 1); self.put(off, 1, (cur & 0xFC) | (v & 3)); }
            (reg::CORBRP, 2) => { if v & 0x8000 != 0 { self.corb_rp = 0; self.put(off, 2, 0x8000); } else { self.put(off, 2, 0); } }
            (reg::RIRBWP, 2) => { if v & 0x8000 != 0 { self.rirb_wp = 0; self.put(off, 2, 0); } }
            (reg::CORBWP, 2) => { self.put(off, 2, v & 0xFF); self.run_corb(); }
            (reg::CORBCTL, 1) | (reg::RIRBCTL, 1) => { self.put(off, 1, v & 3); }
            _ => {
                let sdc = self.sdreg(reg::SD_CTL);
                if off == sdc && w == 1 {
                    if v & 1 != 0 { self.put(off, 1, 1); self.hw_pos = 0; let l = self.sdreg(reg::SD_LPIB); self.put(l, 4, 0); }
                    else { self.put(off, 1, v & 2); }
                } else if off == self.sdreg(reg::SD_STS) { /* W1C */ }
                else { self.put(off, w, v); }
            }
        }
    }
    fn sleep_ms(&mut self, ms: u32) { self.clock += ms as u64; }
    fn dma_phys(&self) -> u64 { self.phys }
    fn dma_len(&self) -> usize { self.dma.len() }
    fn dma_rd32(&self, off: usize) -> u32 { u32::from_le_bytes([self.dma[off], self.dma[off + 1], self.dma[off + 2], self.dma[off + 3]]) }
    fn dma_wr32(&mut self, off: usize, v: u32) { self.dma[off..off + 4].copy_from_slice(&v.to_le_bytes()); }
    fn dma_wr(&mut self, off: usize, b: &[u8]) { self.dma[off..off + b.len()].copy_from_slice(b); }
}
