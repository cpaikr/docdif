//! Runs one parsed command against the library.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use docdif::docx::diff::{self, AlignMode, CompareOptions};
use docdif::docx::html;
use docdif::docx::model::{Document, View};
use docdif::docx::views::{self, TextFilter};
use docdif::format::Format as FileFormat;
use docdif::{Error, ErrorCode};
use serde_json::{Value, json};

use crate::cli::{Align, Command, CompareFormat, Format, Kind, Revisions};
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
        Kind::Note => diff::Kind::Note,
        Kind::Header => diff::Kind::Header,
        Kind::Footer => diff::Kind::Footer,
        Kind::Picture => diff::Kind::Picture,
        Kind::Textbox => diff::Kind::Textbox,
        Kind::Section => diff::Kind::Section,
        Kind::Numbering => diff::Kind::Numbering,
    }
}

fn read(path: &Path, v: View) -> Result<(Document, Vec<Warning>), Failure> {
    read_as(path, v, &file_label(path))
}

/// Reads `path`, naming it `label` in its warnings.
fn read_as(path: &Path, v: View, label: &str) -> Result<(Document, Vec<Warning>), Failure> {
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
    let warnings = doc.warnings(label).into_iter().map(Warning::from).collect();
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
            if format == CompareFormat::Html && output.is_none() {
                return Err(Error::new(ErrorCode::InvalidArgument, "--format html needs -o FILE")
                    .with_hint("for example: docdif compare a.docx b.docx --format html -o report.html")
                    .into());
            }
            if let Some(path) = &output {
                check_output(path, &[&base, &other], force)?;
            }
            check_formats(&base, &other)?;
            let (va, vb) = (view(base_revisions.unwrap_or(revisions)), view(other_revisions.unwrap_or(revisions)));
            // Two inputs of one file name (versions in two folders, or one
            // file in two views) need their side named for their warnings
            // to be told apart.
            let (la, lb) = (file_label(&base), file_label(&other));
            let (la, lb) = if la == lb { (format!("{la} (base)"), format!("{lb} (other)")) } else { (la, lb) };
            let side = |name: &'static str| move |w: Warning| Warning { side: Some(name), ..w };
            let (a, wa) = read_as(&base, va, &la)?;
            let (b, wb) = read_as(&other, vb, &lb)?;
            let (wa, wb) = (wa.into_iter().map(side("base")), wb.into_iter().map(side("other")));
            let options = CompareOptions {
                kinds: kind.into_iter().map(kind_of).collect(),
                // The report shows every change: its reader could not tell
                // that a limit left some out.
                limit: if format == CompareFormat::Html { 0 } else { limit },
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
                    side: None,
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
                CompareFormat::Json => Output::Json { result: result.clone(), warnings: warnings.clone() },
                CompareFormat::Text => Output::Text(with_warnings(views::compare_listing(&comparison), &warnings)),
                CompareFormat::Html => {
                    let shown: Vec<(String, String)> =
                        warnings.iter().map(|w| (w.code.clone(), w.message.clone())).collect();
                    let report =
                        html::Report { base: &file_label(&base), other: &file_label(&other), warnings: &shown };
                    Output::Text(html::render(&comparison, &a, &b, &report))
                }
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
            write_output(&path, &text, force)?;
            let summary = json!({
                "output": path.display().to_string(),
                "summary": result["summary"],
                "listed": result["listed"],
            });
            Ok(Output::Json { result: summary, warnings })
        }
        Command::Version { check } => {
            let mut result = json!({
                "version": crate::VERSION,
                "contract": CONTRACT_VERSION,
                "target": crate::release_check::TARGET,
                "installation": crate::upgrade::installation(),
            });
            if check {
                result["releaseCheck"] = to_json(&crate::release_check::explicit_check());
            }
            Ok(Output::Json { result, warnings: Vec::new() })
        }
        Command::Upgrade { check } => {
            Ok(Output::Json { result: to_json(&crate::upgrade::run(check)?), warnings: Vec::new() })
        }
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
        return Err(already_exists(path));
    }
    Ok(())
}

fn already_exists(path: &Path) -> Failure {
    Error::new(ErrorCode::OutputExists, format!("{} already exists", path.display()))
        .with_hint("pass --force to replace it")
        .into()
}

/// Writes the output file. A failure leaves what was there and nothing
/// else. Without `--force` a file that exists by then is kept too:
/// `check_output` ran before the comparison, and another process may have
/// made it since.
fn write_output(path: &Path, text: &str, force: bool) -> Result<(), Failure> {
    use std::io::Write as _;
    replace(path, force, |file| file.write_all(text.as_bytes())).map_err(|e| {
        if !force && e.kind() == std::io::ErrorKind::AlreadyExists {
            already_exists(path)
        } else {
            Error::new(ErrorCode::IoError, format!("writing {}: {e}", path.display())).into()
        }
    })
}

/// Puts what `write` writes at `path`, all of it or nothing: a new file is
/// written beside its place and moved there once whole.
fn replace(
    path: &Path,
    force: bool,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if force && (path.exists() || path.is_symlink()) {
        return overwrite(path, write);
    }
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(".docdif-");
    #[cfg(unix)]
    {
        // As any new file, less the umask; a temporary file is private.
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut file = builder.tempfile_in(folder)?;
    write(file.as_file_mut())?;
    file.as_file().sync_all()?;
    // Dropped in an error, the temporary file is removed.
    if force { file.persist(path) } else { file.persist_noclobber(path) }.map(drop).map_err(|e| e.error)
}

/// Writes over an existing file and, if that fails, puts back what it held.
/// Another file moved into its place would take the folder's permissions:
/// a report its owner had closed to others would open to them.
fn overwrite(path: &Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    use std::io::{Seek as _, Write as _};
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    if !file.metadata()?.is_file() {
        // A device or a pipe.
        return write(&mut file);
    }
    let old = std::fs::read(path)?;
    // Cut to length only after, so the old text's room on the disk is there
    // to put it back.
    let written = write(&mut file).and_then(|()| {
        let end = file.stream_position()?;
        file.set_len(end)?;
        file.sync_all()
    });
    written.map_err(|e| {
        let restored = file.rewind().and_then(|()| file.write_all(&old)).and_then(|()| file.set_len(old.len() as u64));
        match restored {
            Ok(()) => e,
            Err(lost) => std::io::Error::new(e.kind(), format!("{e}; what it held could not be put back: {lost}")),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::Path;

    #[test]
    fn an_output_made_after_the_check_is_not_replaced_without_force() {
        let dir = std::env::temp_dir().join(format!("docdif-write-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("result.json");
        let _ = std::fs::remove_file(&path);
        // Another process creates the file between the check and the write.
        super::check_output(&path, &[], false).unwrap();
        std::fs::write(&path, "theirs").unwrap();
        let failure = super::write_output(&path, "ours", false).unwrap_err();
        assert_eq!(failure.code, "output_exists");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
        super::write_output(&path, "ours", true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "ours");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The names in a folder.
    fn names(dir: &Path) -> Vec<String> {
        let names = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
        names.collect()
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file_and_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.html");
        let partly = |file: &mut std::fs::File| {
            file.write_all(b"<!doctype")?;
            Err(std::io::Error::other("the disk is full"))
        };
        for force in [false, true] {
            assert!(super::replace(&path, force, partly).is_err());
            assert!(names(dir.path()).is_empty());
        }
        std::fs::write(&path, "the last report").unwrap();
        assert!(super::replace(&path, true, partly).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the last report");
        assert_eq!(names(dir.path()), ["report.html"]);
    }

    #[test]
    fn a_file_made_while_writing_is_not_replaced_without_force() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.html");
        let write = |file: &mut std::fs::File| {
            std::fs::write(&path, "theirs")?;
            file.write_all(b"ours")
        };
        let error = super::replace(&path, false, write).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
        assert_eq!(names(dir.path()), ["report.html"]);
        super::replace(&path, true, |file| file.write_all(b"ours")).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "ours");
        assert_eq!(names(dir.path()), ["report.html"]);
    }

    #[test]
    fn a_file_written_over_is_still_the_same_file() {
        // So it keeps its permissions, which another name for it shows.
        let dir = tempfile::tempdir().unwrap();
        let (path, name) = (dir.path().join("report.html"), dir.path().join("other-name.html"));
        std::fs::write(&path, "a longer report than the next").unwrap();
        std::fs::hard_link(&path, &name).unwrap();
        super::replace(&path, true, |file| file.write_all(b"ours")).unwrap();
        assert_eq!(std::fs::read_to_string(&name).unwrap(), "ours");
        let longer = |file: &mut std::fs::File| {
            file.write_all(b"longer than what was there")?;
            Err(std::io::Error::other("the disk is full"))
        };
        assert!(super::replace(&path, true, longer).is_err());
        assert_eq!(std::fs::read_to_string(&name).unwrap(), "ours");
    }

    #[test]
    fn a_link_to_a_missing_file_is_kept_and_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.html");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink("missing.html", &path);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file("missing.html", &path);
        if cfg!(windows) && made.is_err() {
            // Windows lets only some accounts make links.
            return;
        }
        made.unwrap();
        for force in [false, true] {
            assert!(super::write_output(&path, "ours", force).is_err());
            assert!(path.is_symlink());
            assert_eq!(names(dir.path()), ["report.html"]);
        }
    }

    #[test]
    fn a_read_only_file_is_kept_even_with_force() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.html");
        std::fs::write(&path, "kept").unwrap();
        let open = std::fs::metadata(&path).unwrap().permissions();
        let mut closed = open.clone();
        closed.set_readonly(true);
        std::fs::set_permissions(&path, closed).unwrap();
        let failure = super::write_output(&path, "ours", true).unwrap_err();
        assert_eq!(failure.code, "io_error");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
        assert_eq!(names(dir.path()), ["report.html"]);
        std::fs::set_permissions(&path, open).unwrap();
    }
}
