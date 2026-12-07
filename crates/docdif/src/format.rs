//! Which document format a file holds, told from its content, not its
//! name, so two inputs of different formats are refused before either is
//! read in depth.

use std::io::Read;
use std::path::Path;

use serde::Serialize;

use crate::package::{Limits, Package};
use crate::{Error, ErrorCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Format {
    /// A Word document (`.docx`, `.docm`, and their templates).
    Docx,
    Pdf,
    /// An HWPX document (a ZIP whose `mimetype` says so).
    Hwpx,
    /// An OLE compound file: a legacy `.doc`, an `.hwp`, or a
    /// password-protected Office file. Not told apart.
    Legacy,
    /// Anything else, including other Office packages.
    Other,
}

impl Format {
    pub const fn as_str(self) -> &'static str {
        match self {
            Format::Docx => "docx",
            Format::Pdf => "pdf",
            Format::Hwpx => "hwpx",
            Format::Legacy => "legacy",
            Format::Other => "other",
        }
    }
}

const WORD_MAIN: &str = "wordprocessingml";
const MACRO_WORD_MAIN: &str = "application/vnd.ms-word.";

/// The format of the file at `path`.
pub fn detect(path: &Path) -> Result<Format, Error> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => {
            Error::new(ErrorCode::FileNotFound, format!("{} does not exist", path.display()))
        }
        _ => Error::new(ErrorCode::IoError, format!("reading {}: {e}", path.display())),
    };
    // Only a regular file is opened: a folder fails as "access denied" on
    // Windows, and opening a FIFO on POSIX can block until a writer comes.
    if !std::fs::metadata(path).map_err(failed)?.is_file() {
        return Err(Error::new(ErrorCode::FileNotFound, format!("{} is not a file", path.display())));
    }
    let mut head = [0u8; 8];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).map_err(failed)?;
    let head = &head[..n];
    if head.starts_with(b"%PDF-") {
        return Ok(Format::Pdf);
    }
    if head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Ok(Format::Legacy);
    }
    if !head.starts_with(b"PK\x03\x04") {
        return Ok(Format::Other);
    }
    let Ok(mut pkg) = Package::open(path, &Limits::default()) else { return Ok(Format::Other) };
    if pkg.read_text("mimetype").ok().flatten().is_some_and(|m| m.trim() == "application/hwp+zip") {
        return Ok(Format::Hwpx);
    }
    let main = pkg
        .relationships("")
        .ok()
        .and_then(|rels| rels.into_iter().find(|r| r.kind == "officeDocument" && !r.external))
        .map(|r| r.target);
    let content_type = main.and_then(|m| pkg.content_type(&m).ok().flatten()).unwrap_or_default();
    Ok(if content_type.contains(WORD_MAIN) || content_type.starts_with(MACRO_WORD_MAIN) {
        Format::Docx
    } else {
        Format::Other
    })
}
