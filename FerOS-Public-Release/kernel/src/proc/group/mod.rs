//! Grupos de execução (processo líder + threads) e regras de ciclo de vida.
//!
//! Um grupo é dono do espaço de endereçamento, dos handles e dos recursos
//! compartilhados; cada thread é uma entrada da tabela de tarefas
//! (`proc::task`) cujo `owner` aponta para o líder.
//! (Legado C3.139: "Team" no modelo BeOS; renomeado para "Group".)

pub mod model;
pub mod lifecycle;
pub use lifecycle::{belongs_to_group, may_finalize};
pub use model::{
    is_group_member, leader_slot_for, MembershipError, GroupId, GroupIdentity,
    ThreadId, ThreadIdentity, ThreadKind,
};
