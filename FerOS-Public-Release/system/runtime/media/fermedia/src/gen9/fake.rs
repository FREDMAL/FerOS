//! VDBox simulado (só testes): registradores, GGTT, anel, lotes e página de status com o comportamento que o motor
//! espera do Gen9. Não decodifica nada; **confere** o que a GPU de verdade conferiria primeiro: anel ligado no modo
//! legado com forcewake, lotes bem formados (comprimentos), ordem dos comandos MFX e que todo endereço gráfico cai em
//! página mapeada na GGTT (endereço errado na GPU de verdade = leitura/escrita em memória alheia ou travamento).
use super::cmd::{self, walk};
use super::*;
use std::collections::HashMap;
use std::vec::Vec;

pub struct FakeVdbox {
    pub regs: HashMap<usize, u32>,
    pub gtt: HashMap<usize, u64>,
    pub ring: Vec<u32>,
    pub batches: [Vec<u32>; BATCH_SLOTS],
    pub batch_gpu: [u64; BATCH_SLOTS],
    pub hws: Vec<u32>,
    pub t: u64,
    /// Simula um travamento: lotes não terminam.
    pub hang: bool,
    /// Anel que não liga (firmware/GPU estranha).
    pub dead_ring: bool,
    /// Lotes executados (cópia), na ordem.
    pub executed: Vec<Vec<u32>>,
    /// Problemas encontrados (o teste exige vazio).
    pub errors: Vec<std::string::String>,
    pub resets: u32,
    /// C3.130: quantos `MI_USER_INTERRUPT` o anel executou.
    pub user_irqs: u32,
    /// Físico da página de rascunho (o que as entradas livres da GGTT apontam).
    pub scratch: u64,
    pub bits: [Vec<u8>; BATCH_SLOTS],
    /// Memória que a CPU escreveu pelo endereço gráfico (buffers de trabalho).
    pub mem: HashMap<u64, u8>,
}

impl FakeVdbox {
    pub fn new(gtt_entries: usize, scratch: u64) -> FakeVdbox {
        let mut gtt = HashMap::new();
        // a GGTT inteira aponta para a página de rascunho, menos as primeiras 1024 (framebuffer do firmware)
        for i in 0..1024 { gtt.insert(i, pte(0x8000_0000 + i as u64 * 4096)); }
        let _ = gtt_entries;
        let mut f = FakeVdbox { regs: HashMap::new(), gtt, ring: std::vec![0; RING_BYTES / 4], batches: [Vec::new(), Vec::new()], batch_gpu: [0; BATCH_SLOTS], hws: std::vec![0; 1024], t: 0, hang: false, dead_ring: false, executed: Vec::new(), errors: Vec::new(), resets: 0, user_irqs: 0, scratch, bits: [Vec::new(), Vec::new()], mem: HashMap::new() };
        f.regs.insert(RING_MODE_GEN7, GFX_RUN_LIST_ENABLE); // firmware deixou execlists? o motor tem de desligar
        f
    }
    fn reg(&self, o: usize) -> u32 { *self.regs.get(&o).unwrap_or(&0) }
    fn masked(&mut self, o: usize, v: u32) { let old = self.reg(o); let m = v >> 16; self.regs.insert(o, (old & !m) | (v & m & 0xffff)); }
    fn mapped(&self, gpu: u64) -> bool { self.gtt.get(&((gpu / 4096) as usize)).is_some_and(|&e| e & 1 == 1 && e != pte(self.scratch_phys())) }
    fn scratch_phys(&self) -> u64 { self.scratch }

    fn check_addr(&mut self, what: &str, lo: u32, hi: u32) {
        let a = (hi as u64) << 32 | lo as u64;
        if a != 0 && !self.mapped(a) { self.errors.push(std::format!("{what}: endereço {a:#x} fora das páginas mapeadas")); }
    }

    fn run_batch(&mut self, b: Vec<u32>) {
        let Some(cmds) = walk(&b) else { self.errors.push("lote mal formado (comprimento passa do fim)".into()); return };
        let mut i = 0;
        let mut seen_mode = false;
        let mut ind_base = 0u64;
        for (key, n) in cmds {
            let c = &b[i..i + n];
            match key {
                cmd::MFX_PIPE_MODE_SELECT | super::hcp::HCP_PIPE_MODE_SELECT => seen_mode = true,
                cmd::MFX_SURFACE_STATE | cmd::MFX_PIPE_BUF_ADDR_STATE | cmd::MFX_AVC_IMG_STATE | cmd::MFD_AVC_BSD_OBJECT if !seen_mode => {
                    self.errors.push(std::format!("comando {key:#x} antes do MFX_PIPE_MODE_SELECT"));
                }
                _ => {}
            }
            match key {
                cmd::MFX_PIPE_BUF_ADDR_STATE => {
                    self.check_addr("pré-deblocking", c[1], c[2]);
                    self.check_addr("pós-deblocking", c[4], c[5]);
                    self.check_addr("intra row store", c[13], c[14]);
                    self.check_addr("deblocking row store", c[16], c[17]);
                    for r in 0..16 { self.check_addr("referência", c[19 + 2 * r], c[20 + 2 * r]); }
                    if c[4] == 0 && c[1] == 0 { self.errors.push("sem saída (pré e pós-deblocking vazios)".into()); }
                }
                cmd::MFX_IND_OBJ_BASE_ADDR_STATE => { self.check_addr("bitstream", c[1], c[2]); ind_base = (c[2] as u64) << 32 | c[1] as u64; }
                cmd::MFX_BSP_BUF_BASE_ADDR_STATE => { self.check_addr("BSD/MPC row store", c[1], c[2]); self.check_addr("MPR row store", c[4], c[5]); }
                cmd::MFX_AVC_DIRECTMODE_STATE => {
                    for r in 0..16 { self.check_addr("MV direto da referência", c[1 + 2 * r], c[2 + 2 * r]); }
                    self.check_addr("MV direto atual", c[34], c[35]);
                }
                super::hcp::HCP_PIPE_BUF_ADDR_STATE => {
                    for (what, at) in [("destino", 1), ("deblock linha", 4), ("deblock tile linha", 7), ("deblock tile coluna", 10), ("meta linha", 13), ("meta tile linha", 16), ("meta tile coluna", 19), ("SAO linha", 22), ("SAO tile linha", 25), ("SAO tile coluna", 28), ("MV atual", 31)] {
                        self.check_addr(what, c[at], c[at + 1]);
                    }
                    for r in 0..8 { self.check_addr("referência HCP", c[37 + 2 * r], c[38 + 2 * r]); self.check_addr("MV da referência", c[66 + 2 * r], c[67 + 2 * r]); }
                    for (what, at) in [("probabilidades VP9", 83), ("ids de segmento", 86), ("HVD linha", 89), ("HVD tile", 92)] { self.check_addr(what, c[at], c[at + 1]); }
                    if c[1] == 0 { self.errors.push("HCP sem destino".into()); }
                }
                super::hcp::HCP_IND_OBJ_BASE_ADDR_STATE => { self.check_addr("bitstream HCP", c[1], c[2]); ind_base = (c[2] as u64) << 32 | c[1] as u64; }
                super::hcp::HCP_BSD_OBJECT => {
                    let (a, z) = (ind_base + c[2] as u64, ind_base + c[2] as u64 + c[1].max(1) as u64 - 1);
                    if !self.mapped(a) || !self.mapped(z) { self.errors.push(std::format!("dados HCP fora do bitstream mapeado ({a:#x}..{z:#x})")); }
                }
                super::hcp::HCP_SURFACE_STATE | super::hcp::HCP_VP9_PIC_STATE | super::hcp::HCP_PIC_STATE if !seen_mode => self.errors.push(std::format!("comando HCP {key:#x} antes do HCP_PIPE_MODE_SELECT")),
                cmd::MFD_AVC_BSD_OBJECT if c[1] != 0 => {
                    let (end_lo, end) = (ind_base + c[2] as u64, ind_base + c[2] as u64 + c[1] as u64 - 1);
                    if !self.mapped(end_lo) || !self.mapped(end) { self.errors.push(std::format!("dados do slice fora do bitstream mapeado ({:#x}..{:#x})", end_lo, end)); }
                }
                _ => {}
            }
            if c[0] & !0x3f == (cmd::MI_FLUSH_DW_GEN8 | cmd::MI_FLUSH_DW_OP_STOREDW | cmd::MI_FLUSH_DW_STORE_INDEX) & !0x3f && c[0] & cmd::MI_FLUSH_DW_STORE_INDEX != 0 {
                self.hws[((c[1] & !7) >> 2) as usize] = c[3];
            }
            i += n;
        }
        self.executed.push(b);
    }

    fn run_ring(&mut self) {
        if self.dead_ring || self.reg(RING_CTL) & RING_VALID == 0 || self.reg(RING_MI_MODE) & STOP_RING != 0 { return; }
        if self.reg(FORCEWAKE_ACK_MEDIA_GEN9) & 1 == 0 { self.errors.push("anel usado sem forcewake de mídia".into()); }
        if self.reg(RING_MODE_GEN7) & GFX_RUN_LIST_ENABLE != 0 { self.errors.push("anel legado com execlists ligadas".into()); return; }
        let n = self.ring.len();
        let mut head = (self.reg(RING_HEAD) & HEAD_ADDR) as usize / 4;
        let tail = self.reg(RING_TAIL) as usize / 4;
        let mut guard = 0;
        while head != tail && guard < n {
            guard += 1;
            let h = self.ring[head];
            let op = (h >> 23) & 0x3f;
            let len = if h >> 29 == 0 && op != 0 && op != 0xA && op != 0x02 { (h & 0x3f) as usize + 2 } else { 1 };
            // C3.130: interrupcao de usuario: conta, e acende o IIR do GT1 se o motor e o banco nao a mascaram
            if h >> 29 == 0 && op == 0x02 && h == cmd::MI_USER_INTERRUPT {
                self.user_irqs += 1;
                if self.reg(super::RING_IMR) & 1 == 0 && self.reg(super::GEN8_GT_IMR1) & 1 == 0 && self.reg(super::GEN8_GT_IER1) & 1 != 0 {
                    let iir = self.reg(super::GEN8_GT_IIR1) | 1;
                    self.regs.insert(super::GEN8_GT_IIR1, iir);
                }
            }
            let c: Vec<u32> = (0..len).map(|k| self.ring[(head + k) % n]).collect();
            if h & !0x3f == cmd::MI_BATCH_BUFFER_START_GEN8 & !0x3f {
                if self.hang { return; }
                let a = (c[2] as u64) << 32 | c[1] as u64;
                if !self.mapped(a) { self.errors.push(std::format!("lote em {a:#x} não mapeado")); }
                match self.batch_gpu.iter().position(|&g| g == a) {
                    Some(s) => { let b = self.batches[s].clone(); self.run_batch(b); }
                    None => self.errors.push(std::format!("MI_BATCH_BUFFER_START para {a:#x}, que não é um espaço de lote")),
                }
            } else if h & cmd::MI_FLUSH_DW_STORE_INDEX != 0 && h >> 23 == 0x26 {
                self.hws[((c[1] & !7) >> 2) as usize] = c[3];
            }
            head = (head + len) % n;
        }
        self.regs.insert(RING_HEAD, (head * 4) as u32);
    }
}

impl FakeVdbox {
    fn gtt_entry(&self, i: usize) -> u64 { self.gtt.get(&i).copied().unwrap_or(pte(self.scratch)) }
}

impl Platform for FakeVdbox {
    fn rd(&mut self, off: usize) -> u32 {
        if off >= GTT_OFFSET { let i = (off - GTT_OFFSET) / 8; let e = self.gtt_entry(i); return if off % 8 == 0 { e as u32 } else { (e >> 32) as u32 }; }
        if off == RING_CTL && self.dead_ring { return 0; }
        self.reg(off)
    }
    fn wr(&mut self, off: usize, v: u32) {
        if off >= GTT_OFFSET {
            let i = (off - GTT_OFFSET) / 8;
            let e = self.gtt_entry(i);
            let n = if off % 8 == 0 { (e & !0xffff_ffff) | v as u64 } else { (e & 0xffff_ffff) | (v as u64) << 32 };
            self.gtt.insert(i, n);
            return;
        }
        match off {
            FORCEWAKE_MEDIA_GEN9 => { self.masked(off, v); let on = self.reg(off) & 1; self.regs.insert(FORCEWAKE_ACK_MEDIA_GEN9, on); }
            RING_MI_MODE => { self.masked(off, v); let m = self.reg(off); self.regs.insert(off, if m & STOP_RING != 0 { m | MODE_IDLE } else { m & !MODE_IDLE }); }
            RING_MODE_GEN7 | RING_RESET_CTL => {
                self.masked(off, v);
                if off == RING_RESET_CTL { let r = self.reg(off); self.regs.insert(off, if r & RESET_CTL_REQUEST_RESET != 0 { r | RESET_CTL_READY_TO_RESET } else { r & !RESET_CTL_READY_TO_RESET }); }
            }
            GEN6_GDRST => { if v & GEN6_GRDOM_MEDIA != 0 { self.resets += 1; self.hang = false; self.regs.insert(RING_HEAD, 0); self.regs.insert(RING_TAIL, 0); self.regs.insert(RING_CTL, 0); } self.regs.insert(off, 0); }
            RING_TAIL => { self.regs.insert(off, v); self.run_ring(); }
            super::GEN8_GT_IIR1 => { let r = self.reg(off) & !v; self.regs.insert(off, r); } // escrever 1 limpa
            _ => { self.regs.insert(off, v); }
        }
    }
    fn now_ms(&mut self) -> u64 { self.t }
    fn pause(&mut self) { self.t += 1; }
    fn ring_write(&mut self, dw: usize, data: &[u32]) { self.ring[dw..dw + data.len()].copy_from_slice(data); }
    fn batch_write(&mut self, slot: usize, data: &[u32]) { self.batches[slot] = data.to_vec(); }
    fn hws_read(&mut self, dw: usize) -> u32 { self.hws[dw] }
    fn bits_write(&mut self, slot: usize, data: &[u8]) { self.bits[slot] = data.to_vec(); }
    fn mem_write(&mut self, gpu: u64, data: &[u8]) {
        if !self.mapped(gpu) || !self.mapped(gpu + data.len() as u64 - 1) { self.errors.push(std::format!("CPU escreveu em {gpu:#x}, fora do mapeado")); }
        for (k, &v) in data.iter().enumerate() { self.mem.insert(gpu + k as u64, v); }
    }
    fn mem_read(&mut self, gpu: u64, out: &mut [u8]) { for (k, o) in out.iter_mut().enumerate() { *o = *self.mem.get(&(gpu + k as u64)).unwrap_or(&0); } }
}
