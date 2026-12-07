use super::process::ProcessId;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(transparent)]
pub struct ThreadId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ThreadState {
    Created = 0,
    Ready = 1,
    Running = 2,
    Blocked = 3,
    Terminated = 4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Thread {
    pub id: ThreadId,
    pub process: ProcessId,
    pub state: ThreadState,
    pub kernel_stack: Option<StackDescriptor>,
    pub user_stack: Option<StackDescriptor>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StackDescriptor {
    pub base: u64,
    pub size: u64,
    pub guard_size: u64,
}

impl StackDescriptor {
    pub fn validate(&self) -> bool {
        self.size > 0
            && self.guard_size < self.size
            && self.base.checked_add(self.size).is_some()
    }
}
