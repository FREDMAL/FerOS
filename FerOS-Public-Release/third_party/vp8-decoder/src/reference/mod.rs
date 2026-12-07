//! The scalar code of version 0.1.0, kept unchanged for the tests: every
//! faster path must give exactly the same bytes.

#![allow(dead_code, clippy::all)]

#[allow(unused_imports)]
use crate::prelude::*;
pub(crate) mod loop_filter;
pub(crate) mod predict;
