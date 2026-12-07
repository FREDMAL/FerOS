/// Common page size currently selected by the C3 baseline.
/// ARMv7-A platforms may require different translation regimes or granules;
/// those differences must be represented by the platform backend.
pub const BASE_PAGE_SIZE: u64 = 4096;

/// Address-space layout descriptor. Bounds are exclusive.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AddressSpaceLayout {
    pub user_start: u64,
    pub user_end: u64,
    pub kernel_start: u64,
    pub kernel_end: u64,
}

impl AddressSpaceLayout {
    pub const fn is_valid(&self) -> bool {
        self.user_start < self.user_end
            && self.kernel_start < self.kernel_end
            && self.user_end <= self.kernel_start
    }
}
