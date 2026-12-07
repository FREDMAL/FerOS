use super::thread::StackDescriptor;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StackError {
    Empty,
    Overflow,
    InvalidGuard,
}

pub fn validate_stack(stack: StackDescriptor) -> Result<u64, StackError> {
    if stack.size == 0 {
        return Err(StackError::Empty);
    }
    if stack.guard_size >= stack.size {
        return Err(StackError::InvalidGuard);
    }
    stack.base.checked_add(stack.size).ok_or(StackError::Overflow)
}
