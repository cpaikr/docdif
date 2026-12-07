//! Runs one parsed command against the library.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use docdif::docx::diff::{self, AlignMode, CompareOptions};
use docdif::docx::model::{Document, View};
use docdif::docx::views::{self, TextFilter};
use docdif::format::Format as FileFormat;
use docdif::{Error, ErrorCode};
use serde_json::{Value, json};

use crate::cli::{Align, Command, Format, Kind, Revisions};
use crate::envelope::{CONTRACT_VERSION, Failure, Warning};

pub enum Output {
    Text(String),
    Json { result: Value, warnings: Vec<Warning> },
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("view types always serialize")
}

fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

const fn view(r: Revisions) -> View {
    match r {
        Revisions::Accept => View::Accept,
        Revisions::Reject => View::Reject,
    }
}

const fn kind_of(kind: Kind) -> diff::Kind {
    match kind {
        Kind::Paragraph => diff::Kind::Paragraph,
        Kind::Text => diff::Kind::Text,
        Kind::Table => diff::Kind::Table,
    }
}

fn read(path: &Path, v: View) -> Result<(Document, Vec<Warning>), Failure> {
    // A format docdif will read later is unsupported, not a broken archive.
    let format = docdif::format::detect(path)?;
    if matches!(format, FileFormat::Pdf | FileFormat::Hwpx) {
        return Err(Error::new(
            ErrorCode::UnsupportedFormat,
            format!("{} is {}; docdif reads Word documents (.docx, .docm) for now", file_label(path), format.as_str()),
        )
        .into());
    }
    let doc = docdif::docx::read_path(path, v)?;
    let warnings = doc.warnings(&file_label(path)).into_iter().map(Warning::from).collect();
    Ok((doc, warnings))
}

fn with_warnings(mut text: String, warnings: &[Warning]) -> String {
    for w in warnings {
        let _ = writeln!(text, "warning {}: {}", w.code, w.message);
    }
    text
}

/// `N` or `N-M`, 1-based.
fn paragraph_range(spec: &str) -> Result<(usize, usize), Failure> {
    let bad = || {
        Failure::from(
            Error::new(ErrorCode::InvalidArgument, format!("--paragraph {spec} is not N or N-M"))
                .with_hint("paragraphs count from 1, for example --paragraph 4 or --paragraph 4-9"),
        )
    };
    let (lo, hi) = spec.split_once('-').unwrap_or((spec, spec));
    let (lo, hi): (usize, usize) = (lo.trim().parse().map_err(|_| bad())?, hi.trim().parse().map_err(|_| bad())?);
    if lo == 0 || hi < lo {
        return Err(bad());
    }
    Ok((lo, hi))
}

pub fn run(command: Command) -> Result<Output, Failure> {
    match command {
        Command::Inspect { doc, revisions, format } => {
            let (d, warnings) = read(&doc, view(revisions))?;
            let inspection = views::inspect(&d);
            Ok(match format {
                Format::Json => {
                    let mut result = to_json(&inspection);
                    result["file"] = json!(file_label(&doc));
                    Output::Json { result, warnings }
                }
                Format::Text => Output::Text(with_warnings(views::inspect_listing(&inspection), &warnings)),
            })
        }
        Command::Text { doc, heading, paragraph, revisions, format } => {
            let paragraphs = paragraph.as_deref().map(paragraph_range).transpose()?;
            let (d, warnings) = read(&doc, view(revisions))?;
            let listing = views::text(&d, &TextFilter { heading, paragraphs });
            Ok(match format {
                Format::Json => {
                    let mut result = to_json(&listing);
                    result["file"] = json!(file_label(&doc));
                    Output::Json { result, warnings }
                }
                Format::Text => Output::Text(with_warnings(views::text_listing(&listing), &warnings)),
            })
        }
        Command::Revisions { doc, format } => {
            let (d, warnings) = read(&doc, View::Accept)?;
            // The listing is the tracked changes; the warning would repeat it.
            let warnings: Vec<Warning> = warnings.into_iter().filter(|w| w.code != "tracked_changes").collect();
            let listing = views::revisions(&d);
            Ok(match format {
                Format::Json => {
                    let mut result = to_json(&listing);
                    result["file"] = json!(file_label(&doc));
                    Output::Json { result, warnings }
                }
                Format::Text => Output::Text(with_warnings(views::revisions_listing(&listing), &warnings)),
            })
        }
        Command::Compare {
            base,
            other,
            kind,
            limit,
            all,
            revisions,
            base_revisions,
            other_revisions,
            align,
            format,
            output,
            force,
        } => {
            if let Some(path) = &output {
                check_output(path, &[&base, &other], force)?;
            }
            check_formats(&base, &other)?;
            let (va, vb) = (view(base_revisions.unwrap_or(revisions)), view(other_revisions.unwrap_or(revisions)));
            let (a, wa) = read(&base, va)?;
            let (b, wb) = read(&other, vb)?;
            let options = CompareOptions {
                kinds: kind.into_iter().map(kind_of).collect(),
                limit,
                all,
                align: match align {
                    Align::Content => AlignMode::Content,
                    Align::Position => AlignMode::Position,
                },
            };
            let comparison = diff::compare(&a, &b, &options);
            let mut warnings: Vec<Warning> = wa.into_iter().chain(wb).collect();
            if comparison.fell_back {
                warnings.push(Warning {
                    code: "alignment_fallback".to_owned(),
                    message: "paragraphs, tables, or rows were too many to pair fully and were paired near their \
                              positions; the best pairing may have been missed"
                        .to_owned(),
                });
            }
            let side = |path: &Path, d: &Document| {
                json!({
                    "file": file_label(path),
                    "paragraphs": d.paragraphs().count(),
                    "tables": d.tables().count(),
                    "revisions": d.view.as_str(),
                    "trackedChanges": d.revisions.len(),
                })
            };
            let mut result = json!({"format": "docx", "base": side(&base, &a), "other": side(&other, &b)});
            if let (Value::Object(r), Value::Object(c)) = (&mut result, to_json(&comparison)) {
                r.extend(c);
            }
            let document = match format {
                Format::Json => Output::Json { result: result.clone(), warnings: warnings.clone() },
                Format::Text => Output::Text(with_warnings(views::compare_listing(&comparison), &warnings)),
            };
            let Some(path) = output else { return Ok(document) };
            let text = match document {
                Output::Text(text) => text,
                Output::Json { result, .. } => {
                    let mut text = serde_json::to_string_pretty(&result).expect("JSON values always serialize");
                    text.push('\n');
                    text
                }
            };
            std::fs::write(&path, text)
                .map_err(|e| Error::new(ErrorCode::IoError, format!("writing {}: {e}", path.display())))?;
            let summary = json!({
                "output": path.display().to_string(),
                "summary": result["summary"],
                "listed": result["listed"],
            });
            Ok(Output::Json { result: summary, warnings })
        }
        Command::Version => Ok(Output::Json {
            result: json!({"version": crate::VERSION, "contract": CONTRACT_VERSION}),
            warnings: Vec::new(),
        }),
    }
}

/// Two inputs of different document formats are refused before either is
/// read in depth: each format is compared only with itself.
fn check_formats(base: &Path, other: &Path) -> Result<(), Failure> {
    let (fa, fb) = (docdif::format::detect(base)?, docdif::format::detect(other)?);
    let known = |f: FileFormat| matches!(f, FileFormat::Docx | FileFormat::Pdf | FileFormat::Hwpx);
    if fa != fb && known(fa) && known(fb) {
        return Err(Error::new(
            ErrorCode::FormatMismatch,
            format!("{} is {} but {} is {}", file_label(base), fa.as_str(), file_label(other), fb.as_str()),
        )
        .with_hint("docdif compares documents of one format with each other")
        .into());
    }
    Ok(())
}

/// An output path must not be a compared document (even with `--force`)
/// and must not exist unless `--force` says to replace it. "The same
/// document" is the same file, by identity: a link to an input is the
/// input.
fn check_output(path: &Path, inputs: &[&PathBuf], force: bool) -> Result<(), Failure> {
    if inputs.iter().any(|i| same_file::is_same_file(path, i).unwrap_or(false)) {
        return Err(Error::new(ErrorCode::OutputExists, format!("{} is a compared document", path.display()))
            .with_hint("choose another output file; a compared document is never replaced")
            .into());
    }
    if path.exists() && !force {
        return Err(Error::new(ErrorCode::OutputExists, format!("{} already exists", path.display()))
            .with_hint("pass --force to replace it")
            .into());
    }
    Ok(())
}
