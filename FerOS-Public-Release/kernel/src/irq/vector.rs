/// Número de vetor/exception slot independente de arquitetura.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(transparent)]
pub struct Vector(pub u16);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VectorError {
    OutOfRange,
    Reserved,
}

impl Vector {
    pub fn validate_x86(self) -> Result<u8, VectorError> {
        if self.0 > 255 {
            return Err(VectorError::OutOfRange);
        }
        Ok(self.0 as u8)
    }

    pub fn validate_arm_exception_slot(self) -> Result<u16, VectorError> {
        if self.0 > 15 {
            return Err(VectorError::OutOfRange);
        }
        Ok(self.0)
    }
}
