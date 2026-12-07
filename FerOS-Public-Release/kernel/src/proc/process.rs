use super::address_space::AddressSpaceId;
use super::lifecycle::ProcessState;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(transparent)]
pub struct ProcessId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Process {
    pub id: ProcessId,
    pub parent: Option<ProcessId>,
    pub address_space: AddressSpaceId,
    pub state: ProcessState,
    pub flags: u32,
}

impl Process {
    pub const fn new(
        id: ProcessId,
        parent: Option<ProcessId>,
        address_space: AddressSpaceId,
    ) -> Self {
        Self {
            id,
            parent,
            address_space,
            state: ProcessState::Created,
            flags: 0,
        }
    }
}
