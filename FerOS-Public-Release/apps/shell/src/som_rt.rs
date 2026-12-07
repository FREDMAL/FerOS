//! Acesso ao `Som` (cliente do `audio-svc`) pelo laço da interface.
//!
//! C3.175–C21: aqui vivia a thread de áudio de tempo real (prioridade 120) que alimentava o HDA de dentro da interface.
//! C22: o driver, o mixer e essa thread foram para o `audio-svc` (processo próprio); a interface só manda comandos e o
//! fluxo da música, sem trava nenhuma. Fica o mesmo `som.lock()` de antes, para os chamadores não mudarem.
use alloc::boxed::Box;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use crate::som::Som;

pub struct SomRt { som: &'static UnsafeCell<Som> }

pub struct SomGuard { som: &'static UnsafeCell<Som> }
impl Deref for SomGuard { type Target = Som; fn deref(&self) -> &Som { unsafe { &*self.som.get() } } }
impl DerefMut for SomGuard { fn deref_mut(&mut self) -> &mut Som { unsafe { &mut *self.som.get() } } }

impl SomRt {
    pub fn new(som: Som) -> SomRt { SomRt { som: Box::leak(Box::new(UnsafeCell::new(som))) } }
    /// O `Som` (a interface tem um fio só: uma expressão por vez, como antes).
    pub fn lock(&self) -> SomGuard { SomGuard { som: self.som } }
}
