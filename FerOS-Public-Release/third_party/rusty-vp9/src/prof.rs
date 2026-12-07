//! Fer: o perfilador de estágios do original (cronômetros, `eprintln!`, `thread_local!`) foi trocado por esta
//! versão vazia — mesma API, nenhum efeito. A decodificação não muda.
#![allow(dead_code)]
#[allow(unused_imports)]
use crate::prelude::*;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum S { Other = 0, Header, ModeInfo, Detokenize, IntraPred, InterPred, InvTxAdd, LoopFilter, Adapt, RefUpdate, FrameSetup, Count }
pub const N: usize = S::Count as usize;
pub struct Scope;
impl Scope { #[inline(always)] pub fn new(_stage: S) -> Scope { Scope } }
macro_rules! dprof { ($stage:expr, $body:expr) => {{ $body }}; }
pub(crate) use dprof;
pub fn dump() {}
pub fn set_enabled(_on: bool) {}
pub fn reset() {}
