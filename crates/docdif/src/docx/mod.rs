//! Word documents (`.docx`, `.docm`): the reader, model, comparison, and
//! command views. Everything Word-specific lives here; the modules above
//! it are format-neutral.

pub mod diff;
pub mod html;
pub mod model;
mod numbering;
pub mod reader;
pub mod views;

pub use reader::{read_bytes, read_bytes_with, read_path, read_path_with};
