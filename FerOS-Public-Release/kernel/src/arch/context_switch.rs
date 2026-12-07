//! Shared contract and explicit unavailable backend for architecture switching.
use crate::arch::traits::Context;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwitchError {
    BackendNotImplemented,
    InvalidContext,
    UnsupportedPrivilegeTransition,
}

/// A backend must save the outgoing frame and restore the incoming frame.
/// Implementations must define interrupt masking, stack ownership, FPU/SIMD
/// policy and exception-return semantics for the target CPU.
pub trait ContextSwitch {
    type Frame: Context;
    type Error;

    fn switch(
        &mut self,
        previous: Option<&mut Self::Frame>,
        next: &mut Self::Frame,
    ) -> Result<(), Self::Error>;
}

/// Safe placeholder used until assembly entry/exit routines are implemented.
/// It deliberately refuses to switch rather than silently pretending success.
pub struct UnimplementedContextSwitch<F: Context>(core::marker::PhantomData<fn() -> F>);

impl<F: Context> UnimplementedContextSwitch<F> {
    pub const fn new() -> Self {
        Self(core::marker::PhantomData)
    }
}

impl<F: Context> Default for UnimplementedContextSwitch<F> {
    fn default() -> Self {
        Self::new()
    }
}

impl<F: Context> ContextSwitch for UnimplementedContextSwitch<F> {
    type Frame = F;
    type Error = SwitchError;

    fn switch(
        &mut self,
        _previous: Option<&mut F>,
        _next: &mut F,
    ) -> Result<(), Self::Error> {
        Err(SwitchError::BackendNotImplemented)
    }
}
