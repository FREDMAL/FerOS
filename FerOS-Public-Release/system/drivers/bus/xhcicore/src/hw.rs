//! Acesso ao hardware do xHC: registradores (MMIO) e a regiao de DMA. Tudo que o driver faz passa por este trait, entao o mesmo
//! codigo roda no aparelho (GUI) e num xHC simulado nos testes do host.

pub trait Hw {
    /// Leitura de registrador com largura 1, 2 ou 4 bytes.
    fn rd(&mut self, off: usize, width: u8) -> u32;
    fn wr(&mut self, off: usize, width: u8, v: u32);
    fn sleep_ms(&mut self, ms: u32);
    fn now_ms(&mut self) -> u64;
    /// `true` quando quem chama pode esperar muito sem congelar a tela (roda numa tarefa em segundo plano): o armazenamento então usa tempos limite longos
    /// em vez de cancelar e resetar um pendrive lento (cada cancelamento recomeça o trabalho interno dele).
    fn patient(&self) -> bool { false }
    /// Regiao de DMA fisicamente contigua: endereco fisico, tamanho e acesso por offset.
    fn dma_phys(&self) -> u64;
    fn dma_len(&self) -> usize;
    fn dma_read(&self, off: usize, out: &mut [u8]);
    fn dma_write(&mut self, off: usize, data: &[u8]);
}

/// Barreira de publicacao: garante que descritores/buffers estejam visiveis antes
/// de entregar ownership ao controlador por um doorbell/registrador MMIO.
#[inline]
pub fn dma_wmb() { core::sync::atomic::fence(core::sync::atomic::Ordering::Release); }
/// Barreira de consumo: usada depois de observar ownership/evento produzido pelo xHC.
#[inline]
pub fn dma_rmb() { core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire); }

pub fn rd32(h: &mut dyn Hw, off: usize) -> u32 { h.rd(off, 4) }
pub fn wr32(h: &mut dyn Hw, off: usize, v: u32) { h.wr(off, 4, v) }
/// Registrador de 64 bits como duas escritas de 32 (parte baixa primeiro): permitido pela especificacao.
pub fn wr64(h: &mut dyn Hw, off: usize, v: u64) { h.wr(off, 4, v as u32); h.wr(off + 4, 4, (v >> 32) as u32); }
pub fn rd64(h: &mut dyn Hw, off: usize) -> u64 { h.rd(off, 4) as u64 | (h.rd(off + 4, 4) as u64) << 32 }
pub fn dma_u32(h: &dyn Hw, off: usize) -> u32 { let mut b = [0u8; 4]; h.dma_read(off, &mut b); u32::from_le_bytes(b) }
pub fn dma_set_u32(h: &mut dyn Hw, off: usize, v: u32) { h.dma_write(off, &v.to_le_bytes()); }
pub fn dma_set_u64(h: &mut dyn Hw, off: usize, v: u64) { h.dma_write(off, &v.to_le_bytes()); }
pub fn dma_zero(h: &mut dyn Hw, off: usize, len: usize) {
    let z = [0u8; 256];
    let mut o = 0;
    while o < len { let n = (len - o).min(256); h.dma_write(off + o, &z[..n]); o += n; }
}
