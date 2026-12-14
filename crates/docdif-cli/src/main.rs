//! `docdif`: the process boundary. Parses arguments, runs one command, and
//! writes exactly one stdout document: a JSON envelope, or plain text for
//! help, `--version`, and `--format text` views. stderr stays empty, even when a command panics.

mod cli;
mod commands;
mod envelope;
mod http;
mod release_check;
mod upgrade;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::Mutex;

use clap::error::ErrorKind;
use clap::{CommandFactory as _, Parser as _};

use crate::cli::Cli;
use crate::envelope::{Envelope, Failure};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Writes the one stdout document. A closed pipe is fine (the reader
/// stopped listening); any other failure means the document was lost, which
/// only the exit status can still say.
fn write_stdout(text: &str) -> Result<(), ()> {
    write_document(&mut std::io::stdout().lock(), text)
}

fn write_document(out: &mut impl std::io::Write, text: &str) -> Result<(), ()> {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(()),
        _ => Ok(()),
    }
}

/// The exit status, or 1 when stdout could not take the document.
fn finish(text: &str, code: ExitCode) -> ExitCode {
    if write_stdout(text).is_ok() { code } else { ExitCode::from(1) }
}

fn command_name(argv: &[String]) -> String {
    argv.iter().skip(1).find(|a| !a.starts_with('-')).cloned().unwrap_or_default()
}

static PANIC: Mutex<Option<String>> = Mutex::new(None);

/// Replaces the default panic hook, which writes to stderr, for the whole
/// process (the release check's helper thread included). The hook keeps
/// the message and source location for `guarded` instead.
fn capture_panics() {
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut slot) = PANIC.lock() {
            *slot = Some(info.to_string());
        }
    }));
}

/// Runs `run`, turning a panic into its message with whitespace collapsed.
fn guarded<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    // Nothing the closure touched is used again after a panic.
    catch_unwind(AssertUnwindSafe(run)).map_err(|_| {
        let detail = PANIC.lock().ok().and_then(|mut slot| slot.take()).unwrap_or_default();
        detail.split_whitespace().collect::<Vec<_>>().join(" ")
    })
}

/// The stack a command runs on. Reading a document recurses about once per
/// nested element, and the XML parser lets a part nest up to
/// `xml::MAX_DEPTH` elements: deeper than the 1 MB main thread of Windows
/// holds in a debug build (62 nested text boxes, 125 nested content
/// controls). Sixteen times that leaves room in any build.
const COMMAND_STACK: usize = 16 * 1024 * 1024;

/// Runs `run` on a thread with [`COMMAND_STACK`]; a thread that cannot
/// start becomes its error's message.
fn on_command_stack<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let thread = std::thread::Builder::new().name("command".to_owned()).stack_size(COMMAND_STACK).spawn(run);
    let handle = thread.map_err(|e| format!("cannot start the command: {e}"))?;
    // `run` catches its own panics; a join error is one that escaped.
    handle.join().map_err(|_| "the command stopped unexpectedly".to_owned())
}

/// The files a successful run of `command` read or wrote, when it is one
/// that checks for updates; the check never touches one of them. Only a
/// comparison checks: help, `--version`, `version`, invalid invocations,
/// and failures stay local, as do `inspect`, `text`, and `revisions`, which
/// agents run in bulk while reading a document. `--format text` without
/// `-o` prints plain text, which has no place for an advisory.
fn update_check_files(command: &cli::Command) -> Option<Vec<std::path::PathBuf>> {
    match command {
        cli::Command::Compare { base, other, output, .. } => {
            Some([Some(base), Some(other), output.as_ref()].into_iter().flatten().cloned().collect())
        }
        _ => None,
    }
}

/// The update advisories to attach. A bug in the check costs the advisory,
/// never the command.
fn update_advisories(files: &[std::path::PathBuf]) -> Vec<serde_json::Value> {
    guarded(|| release_check::incidental_advisory(files)).ok().flatten().into_iter().collect()
}

fn main() -> ExitCode {
    capture_panics();
    // Paths stay OS strings: a document's name need not be valid Unicode.
    // The lossy form only names the command in messages.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let lossy: Vec<String> = argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let pretty = lossy.iter().any(|a| a == "--pretty");
    // Bare `docdif` is exactly `docdif --help`: the same parser renders both.
    let parse_args = if argv.len() == 1 { vec![argv[0].clone(), "--help".into()] } else { argv.clone() };
    let cli = match Cli::try_parse_from(&parse_args) {
        Ok(cli) => cli,
        Err(e) if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            return finish(&e.to_string(), ExitCode::SUCCESS);
        }
        Err(e) => {
            let rendered = e.to_string();
            let message =
                rendered.lines().next().unwrap_or("invalid arguments").trim_start_matches("error: ").to_owned();
            let command = command_name(&lossy);
            // A name that is not a command (a typo) gets the root help.
            let known = Cli::command().get_subcommands().any(|c| c.get_name() == command);
            let hint = if !known || e.kind() == ErrorKind::InvalidSubcommand {
                "run `docdif --help` for commands".to_owned()
            } else {
                format!("run `docdif {command} --help` for options and examples")
            };
            let failure = Failure::usage(message, hint);
            return finish(&Envelope::failure(&command, &failure).render(pretty), ExitCode::from(failure.exit_code()));
        }
    };
    let name = cli.command.name();
    let pretty = cli.pretty;
    let checks = update_check_files(&cli.command);
    match on_command_stack(move || guarded(|| commands::run(cli.command)))
        .and_then(|result| result)
        .unwrap_or_else(|detail| Err(Failure::internal(&detail)))
    {
        Ok(commands::Output::Text(text)) => finish(&text, ExitCode::SUCCESS),
        Ok(commands::Output::Json { result, warnings }) => {
            let envelope = Envelope::success(name, result, &warnings)
                .with_advisories(checks.map_or_else(Vec::new, |files| update_advisories(&files)));
            finish(&envelope.render(pretty), ExitCode::SUCCESS)
        }
        Err(failure) => finish(&Envelope::failure(name, &failure).render(pretty), ExitCode::from(failure.exit_code())),
    }
}

#[cfg(test)]
mod tests {
    /// A stdout that fails every write with `kind`.
    struct Failing(std::io::ErrorKind);

    impl std::io::Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_closed_pipe_is_fine_and_other_write_failures_are_not() {
        assert_eq!(super::write_document(&mut Failing(std::io::ErrorKind::BrokenPipe), "{}\n"), Ok(()));
        assert_eq!(super::write_document(&mut Failing(std::io::ErrorKind::StorageFull), "{}\n"), Err(()));
        assert_eq!(super::write_document(&mut Vec::new(), "{}\n"), Ok(()));
    }

    #[test]
    fn a_panic_becomes_its_message() {
        let default_hook = std::panic::take_hook();
        super::capture_panics();
        let detail = super::guarded(|| -> () { panic!("boom") });
        // Other tests in this binary keep libtest's panic reporting.
        std::panic::set_hook(default_hook);
        let detail = detail.expect_err("a panic");
        assert!(detail.contains("boom") && detail.contains("main.rs"), "{detail}");
        let failure = crate::envelope::Failure::internal(&detail);
        assert_eq!((failure.code, failure.exit_code()), ("internal_error", 1));
    }
}
