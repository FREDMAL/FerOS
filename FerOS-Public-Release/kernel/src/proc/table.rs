use super::process::{Process, ProcessId};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessTableError {
    Full,
    DuplicateId,
    NotFound,
}

pub struct ProcessTable<const N: usize> {
    entries: [Option<Process>; N],
}

impl<const N: usize> ProcessTable<N> {
    pub const fn new() -> Self {
        Self { entries: [None; N] }
    }

    pub fn insert(&mut self, process: Process) -> Result<(), ProcessTableError> {
        if self.entries.iter().flatten().any(|p| p.id == process.id) {
            return Err(ProcessTableError::DuplicateId);
        }
        let slot = self.entries.iter_mut().find(|entry| entry.is_none())
            .ok_or(ProcessTableError::Full)?;
        *slot = Some(process);
        Ok(())
    }

    pub fn get(&self, id: ProcessId) -> Option<&Process> {
        self.entries.iter().flatten().find(|p| p.id == id)
    }

    pub fn get_mut(&mut self, id: ProcessId) -> Option<&mut Process> {
        self.entries.iter_mut().flatten().find(|p| p.id == id)
    }

    pub fn remove(&mut self, id: ProcessId) -> Result<Process, ProcessTableError> {
        let slot = self.entries.iter_mut().find(|entry| {
            entry.as_ref().is_some_and(|p| p.id == id)
        }).ok_or(ProcessTableError::NotFound)?;
        slot.take().ok_or(ProcessTableError::NotFound)
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_some()).count()
    }

    pub const fn is_empty_capacity(&self) -> bool {
        N == 0
    }
}
