#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct ThreadId(pub u64);

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadState {
    New = 0,
    Ready = 1,
    Running = 2,
    Blocked = 3,
    Sleeping = 4,
    Terminated = 5,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThreadInfo {
    pub id: ThreadId,
    pub state: u32,
    pub priority: u8,
    pub _reserved: [u8; 7],
    pub affinity_mask: u64,
}

impl ThreadInfo {
    pub const fn new(id: ThreadId, priority: u8) -> Self {
        Self {
            id,
            state: ThreadState::New as u32,
            priority,
            _reserved: [0; 7],
            affinity_mask: u64::MAX,
        }
    }
}
