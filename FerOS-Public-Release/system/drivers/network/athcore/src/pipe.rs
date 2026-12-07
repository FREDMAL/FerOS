//! Copy engines (CE) do QCA6174: aneis de descritores na RAM do host, por onde passa TUDO entre host e chip (BMI, HTC, WMI, HTT,
//! e a janela de diagnostico CE7 que le/escreve a RAM do alvo). Traducao direta de `ath10k/ce.c` (`ath10k_ce_init_src_ring`,
//! `_init_dest_ring`, `_ce_send_nolock`, `__ath10k_ce_rx_post_buf`, `_completed_send_next_nolock`, `_completed_recv_next_nolock`,
//! `ath10k_ce_deinit_pipe`, `ath10k_ce_disable_interrupt`) e de `pci.c` (`ath10k_pci_diag_read_mem`/`_write_mem`).
//!
//! Descritor (32 bits de endereco, `struct ce_desc`): addr u32 · nbytes u16 · flags u16 (meta = transfer_id << 2).
//! Toda a memoria fica numa UNICA arena de DMA (`Hw::dma_*`), dividida aqui: aneis, buffers de recepcao e "vagas" de envio.
use crate::hw::*;
use alloc::vec::Vec;

const DESC: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CeError {
    /// A arena de DMA e pequena demais para os aneis.
    NoMemory,
    /// Anel cheio (o alvo nao consumiu).
    Full,
    /// Nao completou no prazo.
    Timeout,
    /// O chip sumiu (0xFFFFFFFF).
    Gone,
    /// O alvo devolveu outro tamanho/buffer.
    Mismatch,
    TooBig,
}

#[derive(Clone, Debug)]
pub struct Ring {
    pub n: u32,
    /// Offset do anel na arena.
    pub off: usize,
    pub sw: u32,
    pub wr: u32,
    pub hw: u32,
    /// Endereco de barramento posto em cada entrada (recepcao) — o "contexto" do Linux.
    pub ctx: Vec<u32>,
}
impl Ring {
    fn new(n: u32, off: usize) -> Ring { Ring { n, off, sw: 0, wr: 0, hw: 0, ctx: alloc::vec![0; n as usize] } }
    pub fn mask(&self) -> u32 { self.n - 1 }
    /// `CE_RING_DELTA(mask, from, to)`.
    fn delta(&self, from: u32, to: u32) -> u32 { to.wrapping_sub(from) & self.mask() }
}

#[derive(Clone, Debug)]
pub struct Pipe {
    pub id: usize,
    pub src: Option<Ring>,
    pub dst: Option<Ring>,
    pub max: u32,
    /// Offset das vagas de envio (uma por entrada do anel de origem, `max` bytes cada).
    pub slots: usize,
    /// Offset dos buffers de recepcao (um por entrada do anel de destino, `max` bytes cada).
    pub bufs: usize,
}

pub struct Ce {
    pub pipes: Vec<Pipe>,
    pub used: usize,
}

fn align(x: usize, a: usize) -> usize { (x + a - 1) & !(a - 1) }

impl Ce {
    /// Divide a arena: todos os aneis (alinhados em 64), depois vagas de envio e buffers de recepcao.
    pub fn layout(dma_len: usize) -> Result<Ce, CeError> {
        let mut off = 0usize;
        let mut pipes = Vec::new();
        for (id, &(s, d, max)) in HOST_CE_CONFIG.iter().enumerate() {
            let src = if s > 0 { let r = Ring::new(s.next_power_of_two(), off); off = align(off + r.n as usize * DESC, 64); Some(r) } else { None };
            let dst = if d > 0 { let r = Ring::new(d.next_power_of_two(), off); off = align(off + r.n as usize * DESC, 64); Some(r) } else { None };
            pipes.push(Pipe { id, src, dst, max, slots: 0, bufs: 0 });
        }
        off = align(off, 4096);
        for p in pipes.iter_mut() {
            if let Some(r) = &p.src { p.slots = off; off = align(off + r.n as usize * p.max as usize, 64); }
            if let Some(r) = &p.dst { p.bufs = off; off = align(off + r.n as usize * p.max as usize, 64); }
        }
        if off > dma_len { return Err(CeError::NoMemory); }
        Ok(Ce { pipes, used: off })
    }

    fn rmw<H: Hw + ?Sized>(h: &mut H, reg: usize, mask: u32, val: u32) { let v = h.rd(reg); h.wr(reg, (v & !mask) | (val & mask)); }

    /// `ath10k_pci_ce_deinit`: zera base/tamanho/dmax/marca alta de origem e destino dos 8 CEs.
    pub fn deinit<H: Hw + ?Sized>(h: &mut H) {
        for id in 0..CE_COUNT {
            let b = ce_base(id);
            h.wr(b + CE_SR_BA, 0);
            h.wr(b + CE_SR_SIZE, 0);
            Self::rmw(h, b + CE_CTRL1, CE_CTRL1_DMAX_MASK, 0);
            Self::rmw(h, b + CE_SRC_WATERMARK, 0xFFFF, 0);
            h.wr(b + CE_DR_BA, 0);
            h.wr(b + CE_DR_SIZE, 0);
            Self::rmw(h, b + CE_DST_WATERMARK, 0xFFFF, 0);
        }
    }

    /// `ath10k_ce_disable_interrupts` (o CE7 e sondado: fica de fora, como no Linux).
    pub fn disable_interrupts<H: Hw + ?Sized>(h: &mut H) {
        for id in 0..CE_COUNT {
            if id == DIAG_CE { continue; }
            let b = ce_base(id);
            Self::rmw(h, b + CE_HOST_IE, CE_HOST_IE_COPY_COMPLETE, 0);
            Self::rmw(h, b + CE_MISC_IE, CE_MISC_IE_ERR_MASK, 0);
            Self::rmw(h, b + CE_HOST_IE, CE_HOST_IE_WM_MASK, 0);
        }
    }

    /// `ath10k_pci_init_pipes`: programa cada anel (indices lidos do hardware, como o Linux faz depois de um reset).
    pub fn init_pipes<H: Hw + ?Sized>(&mut self, h: &mut H) {
        let phys = h.dma_phys();
        for p in self.pipes.iter_mut() {
            let b = ce_base(p.id);
            if let Some(r) = p.src.as_mut() {
                h.dma_write(r.off, &alloc::vec![0u8; r.n as usize * DESC]);
                r.sw = h.rd(b + CE_CURRENT_SRRI) & r.mask();
                r.hw = r.sw;
                r.wr = h.rd(b + CE_SR_WR_INDEX) & r.mask();
                h.wr(b + CE_SR_BA, phys + r.off as u32);
                h.wr(b + CE_SR_SIZE, r.n);
                Self::rmw(h, b + CE_CTRL1, CE_CTRL1_DMAX_MASK, p.max);
                Self::rmw(h, b + CE_CTRL1, CE_CTRL1_SRC_SWAP, 0);
                Self::rmw(h, b + CE_SRC_WATERMARK, 0xFFFF_0000, 0);
                Self::rmw(h, b + CE_SRC_WATERMARK, 0xFFFF, r.n);
            }
            if let Some(r) = p.dst.as_mut() {
                h.dma_write(r.off, &alloc::vec![0u8; r.n as usize * DESC]);
                r.sw = h.rd(b + CE_CURRENT_DRRI) & r.mask();
                r.wr = h.rd(b + CE_DST_WR_INDEX) & r.mask();
                h.wr(b + CE_DR_BA, phys + r.off as u32);
                h.wr(b + CE_DR_SIZE, r.n);
                Self::rmw(h, b + CE_CTRL1, CE_CTRL1_DST_SWAP, 0);
                Self::rmw(h, b + CE_DST_WATERMARK, 0xFFFF_0000, 0);
                Self::rmw(h, b + CE_DST_WATERMARK, 0xFFFF, r.n);
            }
        }
    }

    /// Envia `nbytes` a partir do endereco de BARRAMENTO `addr` (`_ath10k_ce_send_nolock`).
    pub fn send_addr<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize, addr: u32, nbytes: u32, transfer_id: u32) -> Result<(), CeError> {
        let p = &mut self.pipes[ce];
        let r = p.src.as_mut().ok_or(CeError::Mismatch)?;
        if nbytes > 0xFFFF { return Err(CeError::TooBig); }
        if r.delta(r.wr, r.sw.wrapping_sub(1)) == 0 { return Err(CeError::Full); }
        let d = r.off + r.wr as usize * DESC;
        let mut desc = [0u8; DESC];
        desc[0..4].copy_from_slice(&addr.to_le_bytes());
        desc[4..6].copy_from_slice(&(nbytes as u16).to_le_bytes());
        desc[6..8].copy_from_slice(&desc_meta(transfer_id).to_le_bytes());
        h.dma_write(d, &desc);
        r.wr = (r.wr + 1) & r.mask();
        h.wr(ce_base(ce) + CE_SR_WR_INDEX, r.wr);
        Ok(())
    }

    /// Copia `data` para a vaga da proxima entrada e a envia.
    pub fn send<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize, data: &[u8], transfer_id: u32) -> Result<(), CeError> {
        let p = &self.pipes[ce];
        let r = p.src.as_ref().ok_or(CeError::Mismatch)?;
        if data.len() > p.max as usize { return Err(CeError::TooBig); }
        let slot = p.slots + r.wr as usize * p.max as usize;
        h.dma_write(slot, data);
        let addr = h.dma_phys() + slot as u32;
        self.send_addr(h, ce, addr, data.len() as u32, transfer_id)
    }

    /// Um envio terminou? (`_ath10k_ce_completed_send_next_nolock`)
    pub fn completed_send<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize) -> Result<bool, CeError> {
        let r = self.pipes[ce].src.as_mut().ok_or(CeError::Mismatch)?;
        if r.hw == r.sw {
            let ri = h.rd(ce_base(ce) + CE_CURRENT_SRRI);
            if ri == 0xFFFF_FFFF { return Err(CeError::Gone); }
            r.hw = ri & r.mask();
        }
        if r.hw == r.sw { return Ok(false); }
        h.dma_write(r.off + r.sw as usize * DESC + 4, &[0, 0]);
        r.sw = (r.sw + 1) & r.mask();
        Ok(true)
    }

    /// Poe um buffer de recepcao no endereco de barramento `addr` (`__ath10k_ce_rx_post_buf`).
    pub fn post_rx_addr<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize, addr: u32) -> Result<(), CeError> {
        let r = self.pipes[ce].dst.as_mut().ok_or(CeError::Mismatch)?;
        if ce != 5 && r.delta(r.wr, r.sw.wrapping_sub(1)) == 0 { return Err(CeError::Full); }
        let d = r.off + r.wr as usize * DESC;
        let mut desc = [0u8; DESC];
        desc[0..4].copy_from_slice(&addr.to_le_bytes());
        h.dma_write(d, &desc);
        r.ctx[r.wr as usize] = addr;
        r.wr = (r.wr + 1) & r.mask();
        h.wr(ce_base(ce) + CE_DST_WR_INDEX, r.wr);
        Ok(())
    }

    /// Endereco de barramento e offset na arena do buffer de recepcao da entrada `i`.
    pub fn rx_buf(&self, h_phys: u32, ce: usize, i: u32) -> (u32, usize) {
        let p = &self.pipes[ce];
        let off = p.bufs + i as usize * p.max as usize;
        (h_phys + off as u32, off)
    }

    /// Poe o buffer proprio da proxima entrada livre.
    pub fn post_rx<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize) -> Result<(), CeError> {
        let wr = self.pipes[ce].dst.as_ref().ok_or(CeError::Mismatch)?.wr;
        let (addr, _) = self.rx_buf(h.dma_phys(), ce, wr);
        self.post_rx_addr(h, ce, addr)
    }

    /// Enche o anel de recepcao (deixando uma entrada vazia, como o Linux).
    pub fn fill_rx<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize) -> Result<u32, CeError> {
        let mut n = 0;
        while self.post_rx(h, ce).is_ok() { n += 1; if n > 4096 { break; } }
        if n == 0 { Err(CeError::Full) } else { Ok(n) }
    }

    /// Uma recepcao terminou? Devolve `(bytes, endereco de barramento posto)` (`_ath10k_ce_completed_recv_next_nolock`).
    pub fn completed_recv<H: Hw + ?Sized>(&mut self, h: &mut H, ce: usize) -> Result<Option<(u32, u32)>, CeError> {
        let r = self.pipes[ce].dst.as_mut().ok_or(CeError::Mismatch)?;
        let d = r.off + r.sw as usize * DESC;
        let n = dma_u16(h, d + 4) as u32;
        if n == 0 { return Ok(None); }
        h.dma_write(d + 4, &[0, 0]);
        let addr = r.ctx[r.sw as usize];
        r.sw = (r.sw + 1) & r.mask();
        Ok(Some((n, addr)))
    }

    /// Converte um endereco de barramento posto num buffer proprio de volta ao offset na arena.
    pub fn arena_off(&self, h_phys: u32, addr: u32) -> Option<usize> {
        let o = addr.checked_sub(h_phys)? as usize;
        (o < self.used).then_some(o)
    }

    fn wait<H: Hw + ?Sized>(h: &mut H, timeout_ms: u64, mut f: impl FnMut(&mut H) -> Result<bool, CeError>) -> Result<(), CeError> {
        let t0 = h.now_ms();
        loop {
            if f(h)? { return Ok(()); }
            if h.now_ms().saturating_sub(t0) > timeout_ms { return Err(CeError::Timeout); }
            h.sleep_ms(0);
        }
    }

    /// Le `out.len()` bytes da RAM do ALVO pela janela de diagnostico (CE7) — `ath10k_pci_diag_read_mem`.
    pub fn diag_read<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32, out: &mut [u8]) -> Result<(), CeError> {
        let mut ce_addr = targ_cpu_to_ce_addr(h.rd(CORE_CTRL), addr);
        let bounce = self.pipes[DIAG_CE].slots; // vaga 0 do CE7 como buffer de recepcao
        let bphys = h.dma_phys() + bounce as u32;
        let mut done = 0;
        while done < out.len() {
            let n = (out.len() - done).min(DIAG_TRANSFER_LIMIT);
            self.post_rx_addr(h, DIAG_CE, bphys)?;
            self.send_addr(h, DIAG_CE, ce_addr, n as u32, 0)?;
            Self::wait(h, 100, |h| self.completed_send(h, DIAG_CE))?;
            let mut got = None;
            Self::wait(h, 100, |h| { got = self.completed_recv(h, DIAG_CE)?; Ok(got.is_some()) })?;
            let (nb, ctx) = got.unwrap();
            if nb as usize != n || ctx != bphys { return Err(CeError::Mismatch); }
            h.dma_read(bounce, &mut out[done..done + n]);
            done += n;
            ce_addr = ce_addr.wrapping_add(n as u32);
        }
        Ok(())
    }

    /// Escreve na RAM do ALVO pela janela de diagnostico (`ath10k_pci_diag_write_mem`).
    pub fn diag_write<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32, data: &[u8]) -> Result<(), CeError> {
        let mut ce_addr = targ_cpu_to_ce_addr(h.rd(CORE_CTRL), addr);
        let bounce = self.pipes[DIAG_CE].slots + self.pipes[DIAG_CE].max as usize; // vaga 1: origem dos dados
        let bphys = h.dma_phys() + bounce as u32;
        let mut done = 0;
        while done < data.len() {
            let n = (data.len() - done).min(DIAG_TRANSFER_LIMIT);
            h.dma_write(bounce, &data[done..done + n]);
            self.post_rx_addr(h, DIAG_CE, ce_addr)?;
            self.send_addr(h, DIAG_CE, bphys, n as u32, 0)?;
            Self::wait(h, 100, |h| self.completed_send(h, DIAG_CE))?;
            let mut got = None;
            Self::wait(h, 100, |h| { got = self.completed_recv(h, DIAG_CE)?; Ok(got.is_some()) })?;
            let (nb, ctx) = got.unwrap();
            if nb as usize != n || ctx != ce_addr { return Err(CeError::Mismatch); }
            done += n;
            ce_addr = ce_addr.wrapping_add(n as u32);
        }
        Ok(())
    }

    pub fn diag_read32<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32) -> Result<u32, CeError> {
        let mut b = [0u8; 4];
        self.diag_read(h, addr, &mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    pub fn diag_write32<H: Hw + ?Sized>(&mut self, h: &mut H, addr: u32, v: u32) -> Result<(), CeError> { self.diag_write(h, addr, &v.to_le_bytes()) }
}
