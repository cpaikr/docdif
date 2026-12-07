//! `docdif`: reading and content-aligned comparison of documents. Word
//! (`.docx`) is the first format.
//!
//! The library owns every document rule and has no process I/O; the
//! `docdif-cli` crate adapts it to the process contract. Format-neutral
//! modules sit at the top; Word-specific ones live under [`docx`]. See
//! `ARCHITECTURE.md` for the module map and `PLAN.md` for the milestones.

pub mod align;
pub mod docx;
mod error;
pub mod format;
#[allow(dead_code, reason = "kept in step with pptdif; some helpers wait for later milestones")]
mod package;
mod textdiff;
#[allow(dead_code, reason = "kept in step with pptdif; some helpers wait for later milestones")]
mod xml;

pub use error::{Error, ErrorCode};
pub use package::Limits;
pub use textdiff::Marks;
