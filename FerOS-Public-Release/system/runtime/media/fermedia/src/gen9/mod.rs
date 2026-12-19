//! Intel Gen9/Gen9.5 (HD 615): o **VDBox** pelo anel de vídeo (VCS, "BSD ring") em modo **legado** (sem execlists,
//! sem GuC), como o i915 fazia no Skylake/Kaby Lake com `enable_execlists=0`.
//!
//! O que este módulo faz, nesta ordem, e por que é seguro:
//! 1. **forcewake de mídia** (mantém o poço de energia do VDBox acordado enquanto há vídeo);
//! 2. **janela própria na GGTT**: entradas na metade de cima da tabela, longe do framebuffer do firmware e do buffer
//!    nativo da GUI. Antes de usar, confere que nenhuma delas aponta para memória de alguém (todas vazias ou todas
//!    iguais à página de rascunho); ao fechar, devolve os valores de antes;
//! 3. **anel do VCS**: para, aponta a página de status, o começo e o tamanho do anel, liga;
//! 4. **autoteste**: um `MI_FLUSH_DW` que grava um número na página de status. Se não voltar em 100 ms, o motor fica
//!    desligado nesta sessão e tudo vai para o software;
//! 5. cada imagem vira um lote (`MI_BATCH_BUFFER_START` na GGTT) seguido de uma cerca (`MI_FLUSH_DW` com o número de
//!    sequência). Lote que não termina no prazo = travamento: anel parado, VDBox reiniciado (`GDRST`, só a mídia; a tela
//!    não é tocada) e volta para o software.
//!
//! O acesso ao hardware passa pelo traço [`Platform`] (o `media-svc` implementa com o BAR0 e a memória compartilhada; os
//! testes, com um VDBox simulado em [`fake`]).
pub mod avc;
pub mod cmd;
#[cfg(test)]
pub mod fake;
pub mod hcp;
pub mod hwavc;
pub mod hwvp9;
pub mod hevc;
pub mod hwhevc;

use alloc::vec::Vec;

// ───── registradores (BAR0 / GTTMMADR) ─────
pub const FORCEWAKE_MEDIA_GEN9: usize = 0xA270;
pub const FORCEWAKE_ACK_MEDIA_GEN9: usize = 0x0D88;
pub const VCS_BASE: usize = 0x12000;
pub const RING_TAIL: usize = VCS_BASE + 0x30;
pub const RING_HEAD: usize = VCS_BASE + 0x34;
pub const RING_START: usize = VCS_BASE + 0x38;
pub const RING_CTL: usize = VCS_BASE + 0x3C;
pub const RING_IPEHR: usize = VCS_BASE + 0x68;
pub const RING_ACTHD: usize = VCS_BASE + 0x74;
pub const RING_HWS_PGA: usize = VCS_BASE + 0x80;
pub const RING_HWSTAM: usize = VCS_BASE + 0x98;
pub const RING_MI_MODE: usize = VCS_BASE + 0x9C;
pub const RING_IMR: usize = VCS_BASE + 0xA8;
pub const RING_EIR: usize = VCS_BASE + 0xB0;
pub const RING_RESET_CTL: usize = VCS_BASE + 0xD0;
pub const RING_MODE_GEN7: usize = VCS_BASE + 0x29C;
pub const GEN6_GDRST: usize = 0x941C;
pub const GEN6_GRDOM_MEDIA: u32 = 1 << 2;
pub const GFX_FLSH_CNTL_GEN6: usize = 0x101008;
/// GGTT dentro do BAR0 (8 MiB adiante, entradas de 64 bits).
pub const GTT_OFFSET: usize = 8 * 1024 * 1024;

pub const STOP_RING: u32 = 1 << 8;
pub const MODE_IDLE: u32 = 1 << 9;
pub const RING_VALID: u32 = 1;
pub const RING_NR_PAGES: u32 = 0x001F_F000;
pub const HEAD_ADDR: u32 = 0x001F_FFFC;
pub const GFX_RUN_LIST_ENABLE: u32 = 1 << 15;
pub const GFX_PPGTT_ENABLE: u32 = 1 << 9;
pub const RESET_CTL_REQUEST_RESET: u32 = 1 << 0;
pub const RESET_CTL_READY_TO_RESET: u32 = 1 << 1;

// C3.130: interrupcoes do GT no Gen9 (como o i915 `gen8_gt_irq_*`). O VCS1 fica nos bits 0..15 do banco GT1; o bit 0 de
// cada motor e a interrupcao de usuario (`MI_USER_INTERRUPT`).
pub const GEN8_MASTER_IRQ: usize = 0x44200;
pub const GEN8_MASTER_IRQ_CONTROL: u32 = 1 << 31;
pub const GEN8_GT_IMR1: usize = 0x44314;
pub const GEN8_GT_IIR1: usize = 0x44318;
pub const GEN8_GT_IER1: usize = 0x4431C;
pub const GT_USER_INTERRUPT: u32 = 1 << 0;

/// Liga so a interrupcao de usuario do VCS1 (anel do motor, banco GT1 e a chave geral). `io(desl, None)` le,
/// `io(desl, Some(v))` escreve.
pub fn user_irq_enable(io: &mut dyn FnMut(usize, Option<u32>) -> u32) {
    io(GEN8_GT_IIR1, Some(0xFFFF)); // limpa o que sobrou (duas vezes: o IIR guarda um evento atras)
    io(GEN8_GT_IIR1, Some(0xFFFF));
    io(GEN8_GT_IER1, Some(GT_USER_INTERRUPT));
    io(GEN8_GT_IMR1, Some(!GT_USER_INTERRUPT));
    io(RING_IMR, Some(!GT_USER_INTERRUPT));
    io(GEN8_MASTER_IRQ, Some(GEN8_MASTER_IRQ_CONTROL));
}

/// Desliga de novo (fechar o video, cair para a CPU).
pub fn user_irq_disable(io: &mut dyn FnMut(usize, Option<u32>) -> u32) {
    io(RING_IMR, Some(0xFFFF_FFFF));
    io(GEN8_GT_IMR1, Some(0xFFFF_FFFF));
    io(GEN8_GT_IER1, Some(0));
    io(GEN8_GT_IIR1, Some(0xFFFF));
}

/// Reconhece a interrupcao depois de acordar: chave geral desligada, IIR do GT1 lido e escrito de volta, chave ligada
/// (se algo ainda estiver pendente, o religar gera a proxima MSI). Devolve o IIR lido.
pub fn user_irq_ack(io: &mut dyn FnMut(usize, Option<u32>) -> u32) -> u32 {
    io(GEN8_MASTER_IRQ, Some(0));
    let iir = io(GEN8_GT_IIR1, None);
    if iir != 0 { io(GEN8_GT_IIR1, Some(iir)); }
    io(GEN8_MASTER_IRQ, Some(GEN8_MASTER_IRQ_CONTROL));
    iir
}

pub const fn masked_on(bit: u32) -> u32 { (bit << 16) | bit }
pub const fn masked_off(bit: u32) -> u32 { bit << 16 }

/// O que o motor precisa do sistema.
pub trait Platform {
    fn rd(&mut self, off: usize) -> u32;
    fn wr(&mut self, off: usize, v: u32);
    fn now_ms(&mut self) -> u64;
    /// Cede a CPU um instante enquanto espera a GPU (o laço da GUI continua).
    fn pause(&mut self);
    /// Escreve dwords no anel (deslocamento em dwords) e garante que saíram do cache da CPU.
    fn ring_write(&mut self, dw: usize, data: &[u32]);
    /// Escreve um lote no espaço de lotes `slot`.
    fn batch_write(&mut self, slot: usize, data: &[u32]);
    /// Lê (volátil, sem cache) um dword da página de status.
    fn hws_read(&mut self, dw: usize) -> u32;
    /// Copia o bitstream de uma imagem para o buffer de bitstream `slot` (e tira do cache da CPU).
    fn bits_write(&mut self, slot: usize, data: &[u8]);
    /// Escreve na memória que a GPU vê pelo endereço gráfico `gpu` (buffers de trabalho: probabilidades do VP9...).
    fn mem_write(&mut self, gpu: u64, data: &[u8]);
    /// Lê da memória que a GPU escreveu (invalida o cache da CPU antes).
    fn mem_read(&mut self, gpu: u64, out: &mut [u8]);
    /// C3.130: espera a interrupcao da GPU ate `ms` (true = chegou). Sem interrupcao ligada: so cede a CPU.
    fn wait_irq(&mut self, _ms: u64) -> bool { self.pause(); false }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwError {
    /// O poço de mídia não acordou.
    Forcewake,
    /// O anel não parou/ligou.
    RingInit(&'static str),
    /// A janela da GGTT está em uso por alguém.
    GgttBusy,
    /// Não cabe na janela da GGTT.
    GgttFull,
    /// Lote não terminou no prazo.
    Hang { seq: u32, head: u32, tail: u32, acthd: u32, ipehr: u32, eir: u32 },
    /// Lote grande demais para o espaço de lotes.
    BatchTooBig,
}

impl HwError {
    pub fn text(&self) -> &'static str {
        match self {
            HwError::Forcewake => "GPU: o poço de energia da mídia não acordou (forcewake)",
            HwError::RingInit(w) => w,
            HwError::GgttBusy => "GPU: a janela da GGTT reservada para vídeo está em uso",
            HwError::GgttFull => "GPU: a janela da GGTT do vídeo encheu",
            HwError::Hang { .. } => "GPU: o VDBox travou num lote de vídeo (reiniciado; software daqui em diante)",
            HwError::BatchTooBig => "GPU: lote de comandos maior que o espaço reservado",
        }
    }
}

/// Entrada da GGTT Gen8+: endereço físico (bits 38:12) + presente. Índice 0 de PAT (cache conforme a PPAT do firmware).
pub fn pte(phys: u64) -> u64 { (phys & 0x7F_FFFF_F000) | 1 }

/// Tamanho da GGTT (bytes de tabela) pelo campo GGMS do registrador GMCH (PCI 0x50, bits 7:6 no Gen8+).
pub fn ggtt_table_bytes(gmch: u32) -> usize { match (gmch >> 6) & 3 { 0 => 0, g => 1 << (20 + g) } }

/// C3.180: tantas entradas válidas e contíguas seguidas dentro da janela = alguém mapeou um buffer ali.
pub const BUSY_RUN: usize = 16;

/// Janela da GGTT do FerMedia: um intervalo de entradas, alocado em sequência (o vídeo inteiro cabe; ao fechar volta tudo).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GgttWindow {
    pub first: usize,
    pub len: usize,
    next: usize,
    /// Valor de cada entrada antes (quase sempre o mesmo: vazio ou página de rascunho).
    saved: u64,
}

impl GgttWindow {
    /// `table_bytes` de [`ggtt_table_bytes`]; `want_pages` = tamanho da janela. Começa na metade da GGTT.
    pub fn claim<P: Platform + ?Sized>(p: &mut P, table_bytes: usize, want_pages: usize) -> Result<GgttWindow, HwError> {
        let entries = table_bytes / 8;
        if entries < 2 * want_pages || table_bytes > GTT_OFFSET { return Err(HwError::GgttFull); }
        let first = entries / 2;
        let rd64 = |p: &mut P, i: usize| -> u64 { let o = GTT_OFFSET + i * 8; (p.rd(o + 4) as u64) << 32 | p.rd(o) as u64 };
        let saved = rd64(p, first);
        // confere a janela inteira (uma vez por sessão: ~64 mil leituras pelo MMIO, alguns milissegundos).
        // C3.180: o firmware só preenche a GGTT onde ele mapeia (a memória roubada, o framebuffer); o resto fica com o lixo
        // que estava na RAM (visto no Surface Go: 7191af6612896957, 09c61100208c4394...). Exigir todas as entradas iguais
        // recusava a janela e o vídeo ia todo para o software (~6 qps em 1080p). "Em uso" agora é o que um mapeamento de
        // verdade tem e lixo não: `BUSY_RUN` entradas válidas seguidas apontando para páginas físicas contíguas.
        let mut run = 0usize;
        let mut prev: Option<u64> = None;
        for i in first..first + want_pages {
            let v = rd64(p, i);
            if v == saved || v & 1 == 0 { run = 0; prev = None; continue; }
            let ph = v & 0x7F_FFFF_F000;
            run = if prev.is_some_and(|q| ph == q + 4096) { run + 1 } else { 1 };
            prev = Some(ph);
            if run >= BUSY_RUN { return Err(HwError::GgttBusy); }
        }
        Ok(GgttWindow { first, len: want_pages, next: first, saved })
    }
    /// Mapeia `pages` páginas físicas contíguas a partir de `phys`; devolve o endereço gráfico.
    pub fn map<P: Platform + ?Sized>(&mut self, p: &mut P, phys: u64, pages: usize) -> Result<u64, HwError> {
        if self.next + pages > self.first + self.len { return Err(HwError::GgttFull); }
        let at = self.next;
        for k in 0..pages {
            let v = pte(phys + k as u64 * 4096);
            let o = GTT_OFFSET + (at + k) * 8;
            p.wr(o + 4, (v >> 32) as u32);
            p.wr(o, v as u32);
        }
        self.next += pages;
        Self::flush(p, at + pages - 1);
        Ok(at as u64 * 4096)
    }
    fn flush<P: Platform + ?Sized>(p: &mut P, last: usize) {
        let _ = p.rd(GTT_OFFSET + last * 8); // posting read
        p.wr(GFX_FLSH_CNTL_GEN6, 1);
        let _ = p.rd(GFX_FLSH_CNTL_GEN6);
    }
    /// Devolve as entradas usadas ao valor de antes.
    pub fn release<P: Platform + ?Sized>(&mut self, p: &mut P) {
        for i in self.first..self.next {
            let o = GTT_OFFSET + i * 8;
            p.wr(o, self.saved as u32);
            p.wr(o + 4, (self.saved >> 32) as u32);
        }
        if self.next > self.first { Self::flush(p, self.next - 1); }
        self.next = self.first;
    }
    pub fn used_pages(&self) -> usize { self.next - self.first }
    /// C3.177: pula entradas até o próximo endereço múltiplo de `pages` páginas (o plano de vídeo linear do Gen9 quer a
    /// superfície alinhada a 256 KiB = 64 páginas).
    pub fn align_to(&mut self, pages: usize) {
        if pages > 1 { let n = self.next.div_ceil(pages) * pages; self.next = n.min(self.first + self.len); }
    }
}

/// Liga o forcewake de mídia e espera a confirmação.
pub fn forcewake_media<P: Platform + ?Sized>(p: &mut P, on: bool) -> Result<(), HwError> {
    p.wr(FORCEWAKE_MEDIA_GEN9, if on { masked_on(1) } else { masked_off(1) });
    let t0 = p.now_ms();
    loop {
        let ack = p.rd(FORCEWAKE_ACK_MEDIA_GEN9) & 1 != 0;
        if ack == on { return Ok(()); }
        if p.now_ms().saturating_sub(t0) > 50 { return Err(HwError::Forcewake); }
        p.pause();
    }
}

/// Espaços de lote (um em execução, um sendo montado).
pub const BATCH_SLOTS: usize = 2;
/// Bytes de cada espaço de lote.
pub const BATCH_BYTES: usize = 64 * 1024;
/// Anel: 16 KiB.
pub const RING_BYTES: usize = 16 * 1024;

/// Estado de um slot do anel, consultado sem bloquear a thread do media-svc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotPoll {
    /// Slot livre para receber bitstream e lote.
    Ready(usize),
    /// Slot ainda está em uso pela GPU; consultar novamente no próximo ciclo.
    Pending { slot: usize, seq: u32, age_ms: u64 },
}

/// O anel do VCS.
pub struct Vcs {
    ring_gpu: u64,
    hws_gpu: u64,
    batch_gpu: [u64; BATCH_SLOTS],
    batch_seq: [u32; BATCH_SLOTS],
    batch_submitted_ms: [u64; BATCH_SLOTS],
    tail: usize,
    seq: u32,
    next_slot: usize,
}

impl Vcs {
    /// Para o anel e o liga de novo apontando para `ring_gpu` (`RING_BYTES`), status em `hws_gpu`. Faz o autoteste.
    pub fn start<P: Platform + ?Sized>(p: &mut P, ring_gpu: u64, hws_gpu: u64, batch_gpu: [u64; BATCH_SLOTS]) -> Result<Vcs, HwError> {
        let wait = |p: &mut P, ms: u64, ok: &dyn Fn(&mut P) -> bool| -> bool {
            let t0 = p.now_ms();
            loop { if ok(p) { return true; } if p.now_ms().saturating_sub(t0) > ms { return false; } p.pause(); }
        };
        // 1. parar
        p.wr(RING_MI_MODE, masked_on(STOP_RING));
        if !wait(p, 100, &|p| p.rd(RING_MI_MODE) & MODE_IDLE != 0) {
            // anel de alguém (firmware) ocupado: segue, a troca abaixo zera tudo de qualquer jeito
        }
        p.wr(RING_CTL, 0);
        p.wr(RING_HEAD, 0);
        p.wr(RING_TAIL, 0);
        // 2. modo legado: sem execlists e sem PPGTT (todo endereço é GGTT)
        p.wr(RING_MODE_GEN7, masked_off(GFX_RUN_LIST_ENABLE) | masked_off(GFX_PPGTT_ENABLE));
        if p.rd(RING_MODE_GEN7) & GFX_RUN_LIST_ENABLE != 0 { return Err(HwError::RingInit("GPU: o VCS não aceitou o modo legado (execlists continuam ligadas)")); }
        // 3. página de status, sem interrupções (o FerMedia consulta a página)
        p.wr(RING_HWS_PGA, hws_gpu as u32);
        let _ = p.rd(RING_HWS_PGA);
        p.wr(RING_HWSTAM, 0xFFFF_FFFF);
        p.wr(RING_IMR, 0xFFFF_FFFF);
        // 4. anel
        p.ring_write(0, &[0u32; RING_BYTES / 4]);
        p.wr(RING_START, ring_gpu as u32);
        p.wr(RING_HEAD, 0);
        p.wr(RING_TAIL, 0);
        p.wr(RING_CTL, ((RING_BYTES as u32 - 4096) & RING_NR_PAGES) | RING_VALID);
        let ok = wait(p, 100, &|p| p.rd(RING_CTL) & RING_VALID != 0 && p.rd(RING_START) == ring_gpu as u32 && p.rd(RING_HEAD) & HEAD_ADDR == 0);
        if !ok { return Err(HwError::RingInit("GPU: o anel do VCS não ligou (RING_CTL/RING_START não confirmaram)")); }
        p.wr(RING_MI_MODE, masked_off(STOP_RING));
        let mut v = Vcs { ring_gpu, hws_gpu, batch_gpu, batch_seq: [0; BATCH_SLOTS], batch_submitted_ms: [0; BATCH_SLOTS], tail: 0, seq: p.hws_read(cmd::HWS_SEQNO_INDEX as usize), next_slot: 0 };
        // 5. autoteste: uma cerca sem lote
        let s = v.fence(p);
        v.wait(p, s, 100)?;
        Ok(v)
    }

    pub fn ring_gpu(&self) -> u64 { self.ring_gpu }
    pub fn hws_gpu(&self) -> u64 { self.hws_gpu }
    pub fn last_seq(&self) -> u32 { self.seq }

    fn emit<P: Platform + ?Sized>(&mut self, p: &mut P, cmds: &[u32]) {
        let ring_dw = RING_BYTES / 4;
        debug_assert!(cmds.len() % 2 == 0 && cmds.len() < ring_dw / 4);
        if self.tail + cmds.len() > ring_dw {
            // completa com NOOP até o fim e volta ao começo (o anel dá a volta sozinho)
            let pad = alloc::vec![cmd::MI_NOOP; ring_dw - self.tail];
            p.ring_write(self.tail, &pad);
            self.tail = 0;
        }
        p.ring_write(self.tail, cmds);
        self.tail = (self.tail + cmds.len()) % ring_dw;
        p.wr(RING_TAIL, (self.tail * 4) as u32);
    }

    /// Cerca: o anel grava `seq` na página de status quando tudo antes dela terminou.
    pub fn fence<P: Platform + ?Sized>(&mut self, p: &mut P) -> u32 {
        self.seq = self.seq.wrapping_add(1).max(1);
        let mut c = Vec::with_capacity(6);
        cmd::mi_flush_seqno(&mut c, self.seq);
        // C3.130: depois de gravar a cerca, "avise a CPU": com a interrupcao ligada, acorda o media-svc que dorme em
        // irq_wait; com ela desligada (mascarada), nao faz nada
        c.push(cmd::MI_USER_INTERRUPT);
        c.push(cmd::MI_NOOP);
        self.emit(p, &c);
        self.seq
    }

    pub fn done<P: Platform + ?Sized>(&self, p: &mut P, seq: u32) -> bool { crate::surface::fence_passed(p.hws_read(cmd::HWS_SEQNO_INDEX as usize), seq) }

    pub fn wait<P: Platform + ?Sized>(&self, p: &mut P, seq: u32, timeout_ms: u64) -> Result<(), HwError> {
        let t0 = p.now_ms();
        loop {
            if self.done(p, seq) { return Ok(()); }
            if p.now_ms().saturating_sub(t0) > timeout_ms {
                return Err(HwError::Hang { seq, head: p.rd(RING_HEAD), tail: p.rd(RING_TAIL), acthd: p.rd(RING_ACTHD), ipehr: p.rd(RING_IPEHR), eir: p.rd(RING_EIR) });
            }
            // C3.130: dorme ate a GPU avisar (ou 2 ms, se a interrupcao nao vier); antes girava `sleep_ms(0)`
            p.wait_irq(2);
        }
    }

    /// Estado observável do espaço de lote: pronto, ainda ocupado ou erro de hardware.
    /// `Pending` significa apenas "tente novamente no próximo ciclo"; nunca espera pela GPU.
    pub fn try_prepare_slot<P: Platform + ?Sized>(&mut self, p: &mut P, timeout_ms: u64) -> Result<SlotPoll, HwError> {
        let slot = self.next_slot;
        let seq = self.batch_seq[slot];
        if seq == 0 { return Ok(SlotPoll::Ready(slot)); }
        if self.done(p, seq) {
            self.batch_seq[slot] = 0;
            self.batch_submitted_ms[slot] = 0;
            return Ok(SlotPoll::Ready(slot));
        }
        let age = p.now_ms().saturating_sub(self.batch_submitted_ms[slot]);
        if age >= timeout_ms {
            return Err(HwError::Hang { seq, head: p.rd(RING_HEAD), tail: p.rd(RING_TAIL), acthd: p.rd(RING_ACTHD), ipehr: p.rd(RING_IPEHR), eir: p.rd(RING_EIR) });
        }
        Ok(SlotPoll::Pending { slot, seq, age_ms: age })
    }

    /// Versão bloqueante mantida para inicialização e compatibilidade com chamadores antigos.
    pub fn prepare_slot<P: Platform + ?Sized>(&mut self, p: &mut P, timeout_ms: u64) -> Result<usize, HwError> {
        let t0 = p.now_ms();
        loop {
            if let SlotPoll::Ready(slot) = self.try_prepare_slot(p, timeout_ms)? { return Ok(slot); }
            if p.now_ms().saturating_sub(t0) >= timeout_ms {
                let seq = self.batch_seq[self.next_slot];
                return Err(HwError::Hang { seq, head: p.rd(RING_HEAD), tail: p.rd(RING_TAIL), acthd: p.rd(RING_ACTHD), ipehr: p.rd(RING_IPEHR), eir: p.rd(RING_EIR) });
            }
            p.wait_irq(1);
        }
    }

    /// Submete usando um slot já confirmado por `try_prepare_slot`. Não espera pela GPU.
    pub fn submit_prepared<P: Platform + ?Sized>(&mut self, p: &mut P, slot: usize, batch: &[u32]) -> Result<u32, HwError> {
        if slot != self.next_slot || self.batch_seq[slot] != 0 { return Err(HwError::RingInit("GPU: slot VCS não está livre para submissão")); }
        let mut b = Vec::with_capacity(batch.len() + 2);
        b.extend_from_slice(batch);
        cmd::mi_batch_end(&mut b);
        if b.len() * 4 > BATCH_BYTES { return Err(HwError::BatchTooBig); }
        p.batch_write(slot, &b);
        let mut c = Vec::with_capacity(8);
        cmd::mi_batch_start(&mut c, self.batch_gpu[slot]);
        c.push(cmd::MI_NOOP);
        self.emit(p, &c);
        let s = self.fence(p);
        self.batch_seq[slot] = s;
        self.batch_submitted_ms[slot] = p.now_ms();
        self.next_slot = (slot + 1) % BATCH_SLOTS;
        Ok(s)
    }

    /// Compatibilidade: API antiga bloqueante usada em autotestes e ferramentas.
    pub fn submit<P: Platform + ?Sized>(&mut self, p: &mut P, batch: &[u32], timeout_ms: u64) -> Result<u32, HwError> {
        let slot = self.prepare_slot(p, timeout_ms)?;
        self.submit_prepared(p, slot, batch)
    }

    /// Para o anel (fechar o vídeo ou depois de um travamento).
    pub fn stop<P: Platform + ?Sized>(&mut self, p: &mut P) {
        p.wr(RING_MI_MODE, masked_on(STOP_RING));
        let t0 = p.now_ms();
        while p.rd(RING_MI_MODE) & MODE_IDLE == 0 && p.now_ms().saturating_sub(t0) < 50 { p.pause(); }
        p.wr(RING_CTL, 0);
        p.wr(RING_HEAD, 0);
        p.wr(RING_TAIL, 0);
    }
}

/// Reinicia só o VDBox (domínio de mídia), com o aperto de mão do Gen8+ (`RING_RESET_CTL`). A tela não é tocada.
pub fn reset_media<P: Platform + ?Sized>(p: &mut P) -> bool {
    p.wr(RING_RESET_CTL, masked_on(RESET_CTL_REQUEST_RESET));
    let t0 = p.now_ms();
    // O reset do domínio só pode começar depois do handshake READY_TO_RESET.
    // Antes, o código saía do laço após 20 ms e prosseguia mesmo sem confirmação.
    while p.rd(RING_RESET_CTL) & RESET_CTL_READY_TO_RESET == 0 {
        if p.now_ms().saturating_sub(t0) >= 20 {
            p.wr(RING_RESET_CTL, masked_off(RESET_CTL_REQUEST_RESET));
            return false;
        }
        p.pause();
    }
    p.wr(GEN6_GDRST, GEN6_GRDOM_MEDIA);
    let t1 = p.now_ms();
    while p.rd(GEN6_GDRST) & GEN6_GRDOM_MEDIA != 0 {
        if p.now_ms().saturating_sub(t1) >= 50 {
            p.wr(RING_RESET_CTL, masked_off(RESET_CTL_REQUEST_RESET));
            return false;
        }
        p.pause();
    }
    p.wr(RING_RESET_CTL, masked_off(RESET_CTL_REQUEST_RESET));
    true
}
