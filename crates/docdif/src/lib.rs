//! `docdif`: reading and content-aligned comparison of documents. Word
//! (`.docx`) is the first format.
//!
//! The library owns every document rule and has no process I/O; the
//! `docdif-cli` crate adapts it to the process contract. Format-neutral
//! modules sit at the top; Word-specific ones will live under `docx`. See
//! `ARCHITECTURE.md` for the module map and `PLAN.md` for the milestones.

// The modules copied from pptdif have no callers until the Word reader
// lands in M1; remove these allowances as each gains one.
pub mod align;
mod error;
#[allow(dead_code, reason = "used from M1, by the Word reader")]
mod package;
#[allow(dead_code, reason = "used from M1, by the comparison and report")]
mod textdiff;
#[allow(dead_code, reason = "used from M1, by the Word reader")]
mod xml;

pub use error::{Error, ErrorCode};
pub use package::Limits;
