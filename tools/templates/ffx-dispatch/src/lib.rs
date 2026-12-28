//! Dispatch table (split): references the 4 function crates.

#![allow(non_snake_case, non_camel_case_types, unused_mut, unused_assignments, unused_variables)]

pub use ps2_rt::Ctx;

pub mod dispatch;
pub mod interpreted;
mod interpreted_ops;
pub mod ovl_title;
