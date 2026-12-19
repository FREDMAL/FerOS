//! Fer: `Mutex`, `Condvar` e `OnceLock` de um fio só quando não há `std` (o Fer decodifica num só fio; sem a
//! feature `threads` o decodificador nunca cria fios). Com `std` (testes no host) são os de verdade.
#[cfg(any(test, feature = "std"))]
pub(crate) use std::sync::{Mutex, OnceLock};

#[cfg(not(any(test, feature = "std")))]
pub(crate) use single::{Mutex, OnceLock};

#[cfg(not(any(test, feature = "std")))]
#[allow(unsafe_code)]
mod single {
    use core::cell::{OnceCell, RefCell, RefMut};

    /// Erro que nunca acontece (mesma forma do `PoisonError` do std: `into_inner`).
    pub struct Poison<G>(G);
    impl<G> Poison<G> {
        #[allow(dead_code)]
        pub fn into_inner(self) -> G { self.0 }
    }

    pub struct Mutex<T>(RefCell<T>);
    // SAFETY: o Fer roda o decodificador num só fio; nada aqui é compartilhado entre fios.
    unsafe impl<T> Sync for Mutex<T> {}
    unsafe impl<T> Send for Mutex<T> {}
    impl<T: Default> Default for Mutex<T> {
        fn default() -> Mutex<T> { Mutex(RefCell::new(T::default())) }
    }
    impl<T> Mutex<T> {
        #[allow(dead_code)]
        pub const fn new(v: T) -> Mutex<T> { Mutex(RefCell::new(v)) }
        pub fn lock(&self) -> Result<RefMut<'_, T>, Poison<RefMut<'_, T>>> { Ok(self.0.borrow_mut()) }
    }

    pub struct OnceLock<T>(OnceCell<T>);
    // SAFETY: idem (um fio só).
    unsafe impl<T> Sync for OnceLock<T> {}
    impl<T> OnceLock<T> {
        pub const fn new() -> OnceLock<T> { OnceLock(OnceCell::new()) }
        pub fn get(&self) -> Option<&T> { self.0.get() }
        pub fn set(&self, v: T) -> Result<(), T> { self.0.set(v) }
    }
}
