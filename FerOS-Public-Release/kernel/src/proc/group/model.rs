//! Identidades e contratos Team/Thread inspirados no modelo BeOS.
//!
//! O runtime C3.134 já representa cada thread como uma entrada `Process`:
//! `owner=None` identifica a thread principal e `owner=Some(leader_slot)`
//! identifica uma thread do mesmo Team. Este módulo tipa e valida esse
//! relacionamento sem duplicar a tabela PROCS nem o scheduler.

/// Identificador estável do Team. Na implementação atual, é o PID da thread principal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GroupId(pub u32);

/// Identificador da thread. A thread principal usa o PID do Team.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThreadId(pub u32);

/// Tipo da thread dentro de um Team.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadKind {
    Main,
    Worker,
}

/// Erros detectados ao construir ou validar a relação Team/Thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembershipError {
    InvalidLeader,
    WrongTeam,
    WrongAddressSpace,
    WrongOwner,
    InvalidThreadId,
}

/// Identidade não-proprietária do Team; não duplica CR3, handles ou recursos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Team {
    pub id: GroupId,
    pub leader_slot: usize,
    pub address_space_root: u64,
    pub ipc_endpoint: u32,
}

/// Identidade tipada de uma entrada de thread no runtime atual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thread {
    pub id: ThreadId,
    pub team: GroupId,
    pub slot: usize,
    pub kind: ThreadKind,
}

/// Alias explícito para APIs que desejam enfatizar a identidade em vez do descritor.
pub type GroupIdentity = Team;
pub type ThreadIdentity = Thread;

impl Team {
    /// Cria a identidade somente a partir da entrada principal (`owner=None`).
    pub const fn from_leader(
        leader_slot: usize,
        pid: u32,
        root: u64,
        ipc_endpoint: u32,
        owner: Option<usize>,
        tid: u32,
    ) -> Result<Self, MembershipError> {
        if owner.is_some() || tid != pid {
            return Err(MembershipError::InvalidLeader);
        }
        Ok(Self {
            id: GroupId(pid),
            leader_slot,
            address_space_root: root,
            ipc_endpoint,
        })
    }

    /// Valida uma entrada da tabela contra a identidade e o espaço do Team.
    pub fn validate_member(
        self,
        slot: usize,
        pid: u32,
        root: u64,
        owner: Option<usize>,
        tid: u32,
    ) -> Result<Thread, MembershipError> {
        if pid != self.id.0 {
            return Err(MembershipError::WrongTeam);
        }
        if root != self.address_space_root {
            return Err(MembershipError::WrongAddressSpace);
        }
        if tid == 0 {
            return Err(MembershipError::InvalidThreadId);
        }

        let kind = if slot == self.leader_slot {
            if owner.is_some() || tid != pid {
                return Err(MembershipError::WrongOwner);
            }
            ThreadKind::Main
        } else {
            if owner != Some(self.leader_slot) {
                return Err(MembershipError::WrongOwner);
            }
            ThreadKind::Worker
        };

        Ok(Thread {
            id: ThreadId(tid),
            team: self.id,
            slot,
            kind,
        })
    }
}

/// Resolve o slot da thread principal sem acessar ou modificar a tabela global.
pub const fn leader_slot_for(slot: usize, owner: Option<usize>) -> usize {
    match owner {
        Some(leader) => leader,
        None => slot,
    }
}

/// Predicado canônico de pertencimento usado pelo ciclo de vida do Team.
pub const fn is_group_member(leader_slot: usize, owner: Option<usize>) -> bool {
    matches!(owner, Some(owner_slot) if owner_slot == leader_slot)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    fn team() -> GroupIdentity {
        GroupIdentity::from_leader(2, 41, 0x1000, 7, None, 41).unwrap()
    }

    #[test]
    fn main_thread_is_team_leader() {
        let t = team().validate_member(2, 41, 0x1000, None, 41).unwrap();
        assert_eq!(t.kind, ThreadKind::Main);
        assert_eq!(t.team, GroupId(41));
        assert_eq!(t.id, ThreadId(41));
    }

    #[test]
    fn worker_must_share_team_root_and_owner() {
        let t = team().validate_member(5, 41, 0x1000, Some(2), 99).unwrap();
        assert_eq!(t.kind, ThreadKind::Worker);
        assert_eq!(t.id, ThreadId(99));
        assert_eq!(t.team, GroupId(41));
    }

    #[test]
    fn rejects_wrong_team() {
        assert_eq!(
            team().validate_member(5, 42, 0x1000, Some(2), 99),
            Err(MembershipError::WrongTeam)
        );
    }

    #[test]
    fn rejects_different_address_space() {
        assert_eq!(
            team().validate_member(5, 41, 0x2000, Some(2), 99),
            Err(MembershipError::WrongAddressSpace)
        );
    }

    #[test]
    fn rejects_wrong_owner_and_zero_tid() {
        assert_eq!(
            team().validate_member(5, 41, 0x1000, Some(3), 99),
            Err(MembershipError::WrongOwner)
        );
        assert_eq!(
            team().validate_member(5, 41, 0x1000, Some(2), 0),
            Err(MembershipError::InvalidThreadId)
        );
    }

    #[test]
    fn leader_slot_resolution_is_stable() {
        assert_eq!(leader_slot_for(5, Some(2)), 2);
        assert_eq!(leader_slot_for(2, None), 2);
        assert!(is_group_member(2, Some(2)));
        assert!(!is_group_member(2, Some(3)));
        assert!(!is_group_member(2, None));
    }
}
