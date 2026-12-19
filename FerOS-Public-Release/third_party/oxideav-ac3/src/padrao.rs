//! Fer: o pedaço de `std` que o decodificador usa, sem `std` e num só fio. Os "fios" rodam o trabalho na hora em que são
//! criados (o decodificador é usado com `threads = 1`, então quase nada disso chega a rodar).
#![allow(unused_imports)]
#[allow(unused_imports)]
pub use ::alloc::{borrow, boxed, format, string, vec};
#[allow(unused_imports)]
pub use ::core::{any, array, cell, cmp, f32, f64, convert, default, error, fmt, hash, iter, marker, hint, mem, num, ops, option, ptr, result, slice, str};
#[cfg(target_arch = "x86_64")]
#[allow(unused_imports)]
pub use ::core::arch;

pub mod collections {
    pub use ::alloc::collections::VecDeque;
    pub type HashMap<K, V> = ::alloc::collections::BTreeMap<K, V>;
}
pub mod panic {
    pub use ::core::panic::{AssertUnwindSafe, RefUnwindSafe, UnwindSafe};
    /// Sem desenrolar a pilha no Fer: um panic derruba só o serviço de mídia, que o kernel religa.
    pub fn catch_unwind<R>(f: AssertUnwindSafe<impl FnOnce() -> R>) -> Result<R, ()> { Ok((f.0)()) }
}
pub mod env {
    pub fn var(_: &str) -> Result<::alloc::string::String, ()> { Err(()) }
    pub fn var_os(_: &str) -> Option<()> { None }
}
pub mod thread {
    pub struct Scope;
    pub struct Feito<T>(T);
    impl<T> Feito<T> { pub fn join(self) -> Result<T, ()> { Ok(self.0) } }
    impl Scope { pub fn spawn<T>(&self, f: impl FnOnce() -> T) -> Feito<T> { Feito(f()) } }
    pub fn scope<T>(f: impl FnOnce(&Scope) -> T) -> T { f(&Scope) }
    pub fn panicking() -> bool { false }
}
pub mod sync {
    pub use ::alloc::sync::Arc;
    pub use ::core::sync::atomic;
    #[cfg(feature = "std")]
    pub use std::sync::{Condvar, Mutex, OnceLock};
    #[cfg(not(feature = "std"))]
    pub use um_fio::{Condvar, Mutex, OnceLock};
    #[cfg(not(feature = "std"))]
    mod um_fio {
    use ::core::cell::{OnceCell, RefCell, RefMut};

    #[derive(Debug)]
    pub struct Veneno<G>(G);
    impl<G> Veneno<G> { pub fn into_inner(self) -> G { self.0 } }
    #[derive(Debug, Default)]
    pub struct Mutex<T>(RefCell<T>);
    // SAFETY: o Fer roda o decodificador num só fio; nada aqui é compartilhado entre fios.
    unsafe impl<T> Sync for Mutex<T> {}
    unsafe impl<T> Send for Mutex<T> {}
    impl<T> Mutex<T> {
        pub const fn new(v: T) -> Mutex<T> { Mutex(RefCell::new(v)) }
        pub fn lock(&self) -> Result<RefMut<'_, T>, Veneno<RefMut<'_, T>>> { Ok(self.0.borrow_mut()) }
        pub fn into_inner(self) -> Result<T, Veneno<T>> { Ok(self.0.into_inner()) }
        pub fn get_mut(&mut self) -> Result<&mut T, Veneno<&mut T>> { Ok(self.0.get_mut()) }
    }
    /// Sem outros fios ninguém espera.
    #[derive(Debug, Default)]
    pub struct Condvar;
    impl Condvar {
        pub const fn new() -> Condvar { Condvar }
        pub fn notify_all(&self) {}
        pub fn notify_one(&self) {}
        pub fn wait<G>(&self, g: G) -> Result<G, Veneno<G>> { Ok(g) }
    }
    #[derive(Debug)]
    pub struct OnceLock<T>(OnceCell<T>);
    // SAFETY: idem (as tabelas estáticas são preenchidas e lidas pelo mesmo fio).
    unsafe impl<T> Sync for OnceLock<T> {}
    unsafe impl<T> Send for OnceLock<T> {}
    impl<T> Default for OnceLock<T> { fn default() -> Self { Self::new() } }
    impl<T> OnceLock<T> {
        pub const fn new() -> OnceLock<T> { OnceLock(OnceCell::new()) }
        pub fn get(&self) -> Option<&T> { self.0.get() }
        pub fn set(&self, v: T) -> Result<(), T> { self.0.set(v) }
        pub fn get_or_init(&self, f: impl FnOnce() -> T) -> &T { self.0.get_or_init(f) }
        pub fn into_inner(self) -> Option<T> { self.0.into_inner() }
    }
}
}
