//! Slint view layer for Nib.
//!
//! The UI receives only the visible rows, never the whole document. All
//! document edits cross into `nib-core` through the callbacks wired in
//! `nib-app`.

slint::include_modules!();

pub mod input;
pub mod probe;
pub mod theme;
pub mod viewport;

pub use viewport::{LineSource, SyntheticSource, VecSource, Viewport};
