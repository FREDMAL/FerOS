//! Acesso ao hardware do controlador HDA: registradores (MMIO) e a regiao de DMA. Tudo que o driver faz passa por este trait,
//! entao o mesmo codigo roda no aparelho (GUI) e num simulador de controlador+codec nos testes do host.

/// Registradores do controlador (offsets da especificacao Intel HD Audio 1.0a).
pub mod reg {
    pub const GCAP: usize = 0x00;
    pub const GCTL: usize = 0x08;
    pub const STATESTS: usize = 0x0E;
    pub const INTCTL: usize = 0x20;
    pub const CORBLBASE: usize = 0x40;
    pub const CORBUBASE: usize = 0x44;
    pub const CORBWP: usize = 0x48;
    pub const CORBRP: usize = 0x4A;
    pub const CORBCTL: usize = 0x4C;
    pub const CORBSIZE: usize = 0x4E;
    pub const RIRBLBASE: usize = 0x50;
    pub const RIRBUBASE: usize = 0x54;
    pub const RIRBWP: usize = 0x58;
    pub const RINTCNT: usize = 0x5A;
    pub const RIRBCTL: usize = 0x5C;
    /// C22: status do RIRB (escrever 1 limpa): bit 0 RINTFL (chegaram `RINTCNT` respostas), bit 2 RIRBOIS (estouro).
    pub const RIRBSTS: usize = 0x5D;
    pub const RIRBSIZE: usize = 0x5E;
    /// Descritor de fluxo `n` (entradas primeiro, depois saidas).
    pub const fn sd(n: usize) -> usize { 0x80 + 0x20 * n }
    pub const SD_CTL: usize = 0x00; // 8 bits: bit0 SRST, bit1 RUN
    pub const SD_TAG: usize = 0x02; // 8 bits: bits 7:4 = numero do fluxo (tag)
    pub const SD_STS: usize = 0x03; // 8 bits (escrever 1 limpa)
    pub const SD_LPIB: usize = 0x04;
    pub const SD_CBL: usize = 0x08;
    pub const SD_LVI: usize = 0x0C; // 16 bits
    pub const SD_FMT: usize = 0x12; // 16 bits
    pub const SD_BDPL: usize = 0x18;
    pub const SD_BDPU: usize = 0x1C;
}

pub trait Hw {
    /// Leitura de registrador com largura 1, 2 ou 4 bytes.
    fn rd(&mut self, off: usize, width: u8) -> u32;
    fn wr(&mut self, off: usize, width: u8, v: u32);
    fn sleep_ms(&mut self, ms: u32);
    /// Regiao de DMA fisicamente contigua: endereco fisico, tamanho e acesso por offset (little endian).
    fn dma_phys(&self) -> u64;
    fn dma_len(&self) -> usize;
    fn dma_rd32(&self, off: usize) -> u32;
    fn dma_wr32(&mut self, off: usize, v: u32);
    fn dma_wr(&mut self, off: usize, bytes: &[u8]);
}

/// Espera ate `f` ser verdadeira (consulta a cada 1 ms, no maximo `tries` vezes).
pub fn wait_until(h: &mut dyn Hw, tries: u32, mut f: impl FnMut(&mut dyn Hw) -> bool) -> bool {
    for _ in 0..tries {
        if f(h) { return true; }
        h.sleep_ms(1);
    }
    f(h)
}

/// Layout da regiao de DMA: anel de comandos, anel de respostas, lista de descritores (BDL) e o buffer de audio.
pub const CORB_OFF: usize = 0x000; // ate 256 x 4 B
pub const RIRB_OFF: usize = 0x400; // ate 256 x 8 B
pub const BDL_OFF: usize = 0xC00; // 128 B alinhado
pub const AUDIO_OFF: usize = 0x1000;
/// Buffer de audio: 128 KiB (680 ms a 48 kHz estereo 16 bits), dividido em 8 entradas de BDL de 16 KiB.
pub const AUDIO_LEN: usize = 128 * 1024;
pub const BDL_ENTRIES: usize = 8;
pub const DMA_TOTAL: usize = AUDIO_OFF + AUDIO_LEN;
pub const DMA_PAGES: u32 = (DMA_TOTAL / 4096) as u32;
