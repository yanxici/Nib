//! Core text storage for Nib.
//!
//! The UI must never see a `ropey` type. All public positions are character
//! offsets (Unicode scalar values), which lets the UI bridge convert to Slint's
//! UTF-8 byte offsets without caring about the backing store.

mod buffer;
mod position;
pub mod search;

pub use buffer::{Buffer, BufferSnapshot};
pub use position::Position;
