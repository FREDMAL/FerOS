use crate::mem::vma::VmaMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(transparent)]
pub struct AddressSpaceId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum AddressSpaceState {
    Reserved = 0,
    Building = 1,
    Active = 2,
    Destroying = 3,
    Destroyed = 4,
}

/// Metadados do espaço de endereçamento. Não contém tabelas de páginas reais.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AddressSpaceDescriptor {
    pub id: AddressSpaceId,
    pub state: AddressSpaceState,
    pub user_min: u64,
    pub user_max: u64,
    pub kernel_min: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressSpaceError {
    InvalidLayout,
    BackendUnavailable,
    InvalidState,
}

impl AddressSpaceDescriptor {
    pub fn validate(&self) -> Result<(), AddressSpaceError> {
        if self.user_min >= self.user_max || self.user_max > self.kernel_min {
            return Err(AddressSpaceError::InvalidLayout);
        }
        Ok(())
    }
}

/// Backend por arquitetura deverá implementar criação/ativação/destruição
/// das tabelas de páginas e o isolamento real entre kernel e usuário.
pub trait AddressSpaceBackend {
    type Error;

    fn create(&mut self, descriptor: &AddressSpaceDescriptor) -> Result<(), Self::Error>;
    fn activate(&mut self, id: AddressSpaceId) -> Result<(), Self::Error>;
    fn destroy(&mut self, id: AddressSpaceId) -> Result<(), Self::Error>;
}

/// Validação isolada da região de VMAs. A posse/vida útil do mapa continua
/// pertencendo ao subsistema de memória.
pub fn validate_user_map(
    descriptor: &AddressSpaceDescriptor,
    map: &VmaMap<'_>,
) -> Result<(), AddressSpaceError> {
    descriptor.validate()?;
    let _ = map;
    Ok(())
}
