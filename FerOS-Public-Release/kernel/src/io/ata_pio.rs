//! C3.148: estado compartilhado da rota ATA PIO por interrupcao.
//! estado ATA PIO com fases de IRQ, reconhecimento e rearmamento.
//! A ISR apenas publica o ticket; o driver Ring 3 valida status e transfere buffers.
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

pub const IRQ_PRIMARY: u8 = 0x2e;   // PIC IRQ14
pub const IRQ_SECONDARY: u8 = 0x2f; // PIC IRQ15
const IDLE: u8 = 0;
const COMMAND: u8 = 1;
const INTERRUPTED: u8 = 2;
const TRANSFERRED: u8 = 3;
const FAILED: u8 = 4;
const PREPARING: u8 = 5;

pub struct AtaPioState {
    phase: AtomicU8,
    request: AtomicU32,
    irq_count: AtomicU32,
}
impl AtaPioState {
    pub const fn new() -> Self {
        Self { phase: AtomicU8::new(IDLE), request: AtomicU32::new(0), irq_count: AtomicU32::new(0) }
    }
    /// Inicia uma transacao. Nao substitui uma requisicao que ainda esteja ativa.
    pub fn begin(&self, request_id: u32) -> bool {
        if self.phase.compare_exchange(IDLE, PREPARING, Ordering::AcqRel, Ordering::Acquire).is_err() { return false; }
        self.request.store(request_id, Ordering::Relaxed);
        // Publica COMMAND somente depois que request_id esta visivel para a IRQ.
        self.phase.store(COMMAND, Ordering::Release);
        true
    }
    /// Chamado pelo dispatcher da IRQ14. Nao faz locks, alocacoes nem copia de dados.
    /// C17: aceita a IRQ tambem na fase `TRANSFERRED`. Depois de reconhecer uma IRQ o driver Ring 3 ja dispara o
    /// proximo estagio do MESMO pedido (o FLUSH CACHE depois do setor gravado) e so entao chama `drv_irq_wait`, que
    /// rearma `TRANSFERRED -> COMMAND`. Se o disco terminasse o estagio nesse intervalo (o QEMU com `-cpu max` termina
    /// o flush antes), a IRQ era descartada, o driver esperava 3 s e era encerrado: o disco sumia naquele boot.
    /// Agora ela fica marcada (`INTERRUPTED`) e o `prepare_irq_wait` a consome sem dormir. Em `TRANSFERRED` o driver ja
    /// leu o STATUS do estagio anterior (o que derruba a INTRQ), entao a unica IRQ possivel e a do estagio seguinte.
    pub fn on_irq14(&self) -> Option<u32> {
        let mut phase = self.phase.load(Ordering::Acquire);
        loop {
            if phase != COMMAND && phase != TRANSFERRED { return None; }
            match self.phase.compare_exchange(phase, INTERRUPTED, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(now) => phase = now,
            }
        }
        self.irq_count.fetch_add(1, Ordering::Relaxed);
        Some(self.request.load(Ordering::Acquire))
    }
    /// Prepara uma espera de IRQ. `true` significa que o driver deve suspender;
    /// `false` significa que a IRQ ja chegou e pode ser consumida imediatamente.
    /// Depois de uma IRQ consumida (TRANSFERRED), permite armar a proxima fase
    /// da mesma requisicao (por exemplo, conclusao de WRITE/FLUSH).
    pub fn prepare_irq_wait(&self, request_id: u32) -> Option<bool> {
        if self.request.load(Ordering::Acquire) != request_id { return None; }
        loop {
            match self.phase.load(Ordering::Acquire) {
                COMMAND => return Some(true),
                INTERRUPTED => return Some(false),
                TRANSFERRED => {
                    if self.phase.compare_exchange(TRANSFERRED, COMMAND, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                        return Some(true);
                    }
                }
                _ => return None,
            }
        }
    }

    /// Confirma que o evento IRQ foi consumido pelo contexto de kernel.
    pub fn acknowledge_irq(&self, request_id: u32) -> bool {
        self.request.load(Ordering::Acquire) == request_id
            && self.phase.compare_exchange(INTERRUPTED, TRANSFERRED, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    pub fn irq_pending(&self, request_id: u32) -> bool {
        self.request.load(Ordering::Acquire) == request_id
            && self.phase.load(Ordering::Acquire) == INTERRUPTED
    }

    /// Aborta uma espera expirada sem permitir que uma IRQ atrasada conclua
    /// uma requisicao posterior.
    pub fn abort(&self, request_id: u32) -> bool {
        if self.request.load(Ordering::Acquire) != request_id { return false; }
        let phase = self.phase.load(Ordering::Acquire);
        if phase == IDLE { return false; }
        if self.phase.compare_exchange(phase, FAILED, Ordering::AcqRel, Ordering::Acquire).is_err() { return false; }
        self.phase.store(IDLE, Ordering::Release);
        true
    }

    /// Conclui a requisicao depois que o driver validou BSY/DRQ/ERR e entregou
    /// os dados. Aceita a ultima IRQ ja reconhecida pelo kernel.
    pub fn finish(&self, success: bool) -> bool {
        let target = if success { TRANSFERRED } else { FAILED };
        if self.phase.compare_exchange(TRANSFERRED, target, Ordering::AcqRel, Ordering::Acquire).is_err() { return false; }
        self.phase.store(IDLE, Ordering::Release);
        true
    }
    /// Compatibilidade de baixo nivel/testes para a rota antiga de polling; o disk-svc C3.148 usa IRQ14.
    pub fn finish_polled(&self, success: bool) -> bool {
        let target = if success { TRANSFERRED } else { FAILED };
        if self.phase.compare_exchange(COMMAND, target, Ordering::AcqRel, Ordering::Acquire).is_err() { return false; }
        self.phase.store(IDLE, Ordering::Release);
        true
    }
    pub fn request_id(&self) -> Option<u32> {
        if self.phase.load(Ordering::Acquire) == IDLE { None } else { Some(self.request.load(Ordering::Acquire)) }
    }
    pub fn irq_count(&self) -> u32 { self.irq_count.load(Ordering::Relaxed) }
    pub fn is_active(&self) -> bool { self.phase.load(Ordering::Acquire) != IDLE }
}

pub static ATA_PIO: AtaPioState = AtaPioState::new();

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test] fn rejects_overlapping_requests() {
        let s=AtaPioState::new(); assert!(s.begin(7)); assert!(!s.begin(8));
        assert_eq!(s.on_irq14(),Some(7)); assert!(s.acknowledge_irq(7)); assert!(s.finish(true)); assert!(!s.is_active());
    }
    #[test] fn irq_without_active_command_is_ignored() {
        let s=AtaPioState::new(); assert_eq!(s.on_irq14(),None); assert_eq!(s.irq_count(),0);
    }
    #[test] fn polling_fallback_can_complete_without_irq() {
        let s=AtaPioState::new(); assert!(s.begin(1)); assert!(s.finish_polled(false));
        assert!(!s.is_active()); assert_eq!(s.irq_count(),0);
    }
    #[test] fn finish_requires_irq_or_poll_completion_phase() {
        let s=AtaPioState::new(); assert!(!s.finish(true)); assert!(s.begin(2));
        assert_eq!(s.on_irq14(),Some(2)); assert!(!s.finish_polled(true));
        assert!(s.acknowledge_irq(2)); assert!(s.finish(false));
    }
    #[test] fn irq_wait_can_be_rearmed_for_write_completion() {
        let s = AtaPioState::new();
        assert!(s.begin(44));
        assert_eq!(s.prepare_irq_wait(44), Some(true));
        assert_eq!(s.on_irq14(), Some(44));
        assert_eq!(s.prepare_irq_wait(44), Some(false));
        assert!(s.acknowledge_irq(44));
        assert_eq!(s.prepare_irq_wait(44), Some(true));
        assert_eq!(s.on_irq14(), Some(44));
        assert!(s.acknowledge_irq(44));
        assert!(s.finish(true));
    }
    #[test] fn stale_ticket_cannot_ack_or_abort_current_request() {
        let s = AtaPioState::new();
        assert!(s.begin(9));
        assert!(!s.acknowledge_irq(8));
        assert!(!s.abort(8));
        assert!(s.abort(9));
        assert!(!s.is_active());
    }


    /// C17: a IRQ do FLUSH chega ANTES do driver chamar `drv_irq_wait` de novo (fase ainda `TRANSFERRED`). Antes era
    /// descartada e o pedido morria por prazo; agora o `prepare_irq_wait` a encontra e o driver segue sem dormir.
    #[test] fn early_irq_of_the_next_stage_is_not_lost() {
        let s = AtaPioState::new();
        assert!(s.begin(9));
        assert_eq!(s.prepare_irq_wait(9), Some(true));     // espera o setor
        assert_eq!(s.on_irq14(), Some(9));
        assert!(s.acknowledge_irq(9));                     // driver le o STATUS e manda o FLUSH
        assert_eq!(s.on_irq14(), Some(9), "IRQ do flush antes do drv_irq_wait");
        assert_eq!(s.prepare_irq_wait(9), Some(false), "ja chegou: nao dorme");
        assert!(s.acknowledge_irq(9));
        assert!(s.finish(true));
        assert_eq!(s.irq_count(), 2);
        assert_eq!(s.on_irq14(), None, "sem pedido ativo continua ignorada");
    }
}
