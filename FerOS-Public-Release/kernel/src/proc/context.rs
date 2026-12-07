#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum PrivilegeLevel {
    Kernel = 0,
    User = 1,
}

/// Descritor lógico portátil. O frame real é definido por arquitetura.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContextDescriptor {
    pub instruction_pointer: u64,
    pub stack_pointer: u64,
    pub privilege: PrivilegeLevel,
    pub architecture_tag: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextError {
    InvalidAddress,
    BackendUnavailable,
    UnsupportedPrivilegeTransition,
}

pub trait ContextSwitchBackend {
    type Error;

    /// Mantido para integração com o scheduler C7. O identificador não é
    /// um endereço de frame; o backend deve resolvê-lo por sua tabela interna.
    fn switch(&mut self, previous: Option<u64>, next: u64) -> Result<(), Self::Error>;
}

pub trait UserModeBackend {
    type Error;

    fn enter_user(
        &mut self,
        instruction_pointer: u64,
        stack_pointer: u64,
    ) -> Result<(), Self::Error>;

    fn return_to_kernel(&mut self) -> Result<(), Self::Error>;
}
