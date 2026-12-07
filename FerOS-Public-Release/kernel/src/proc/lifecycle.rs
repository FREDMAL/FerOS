#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ProcessState {
    Created = 0,
    Ready = 1,
    Running = 2,
    Blocked = 3,
    Terminated = 4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateTransitionError {
    InvalidTransition,
}

impl ProcessState {
    pub const fn can_transition_to(self, next: Self) -> bool {
        use ProcessState::*;
        matches!(
            (self, next),
            (Created, Ready)
                | (Created, Terminated)
                | (Ready, Running)
                | (Ready, Terminated)
                | (Running, Ready)
                | (Running, Blocked)
                | (Running, Terminated)
                | (Blocked, Ready)
                | (Blocked, Terminated)
        )
    }

    pub fn transition(&mut self, next: Self) -> Result<(), StateTransitionError> {
        if self.can_transition_to(next) {
            *self = next;
            Ok(())
        } else {
            Err(StateTransitionError::InvalidTransition)
        }
    }
}
