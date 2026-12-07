//! Regras puras de ciclo de vida Team.
//!
//! A liberação real continua em `Ke/kernel.rs`, que coordena PROCS, scheduler,
//! trap frames e DMA. Estas funções centralizam as decisões de pertencimento
//! sem tomar posse desses recursos.

use super::model::is_group_member;

/// Indica se uma entrada pertence ao Team líder.
pub const fn belongs_to_group(leader_slot: usize, owner: Option<usize>) -> bool {
    is_group_member(leader_slot, owner)
}

/// O Team só pode liberar o endereço quando o líder não está em execução
/// e nenhuma thread worker continua registrada.
pub const fn may_finalize(leader_running: bool, has_live_workers: bool) -> bool {
    !leader_running && !has_live_workers
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn finalization_waits_for_leader_and_workers() {
        assert!(!may_finalize(true, false));
        assert!(!may_finalize(false, true));
        assert!(may_finalize(false, false));
    }

    #[test]
    fn membership_is_explicit() {
        assert!(belongs_to_group(4, Some(4)));
        assert!(!belongs_to_group(4, Some(5)));
        assert!(!belongs_to_group(4, None));
    }
}
