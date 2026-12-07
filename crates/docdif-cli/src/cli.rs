//! The command model. Help text here is the CLI's only command inventory.

use clap::{Parser, Subcommand};

const ROOT_AFTER: &str = "\
Output:
  Commands print one JSON object to stdout: {ok, command, result, warnings,
  error, metadata}. Exit status 0 = ok, 1 = failure, 2 = invalid invocation.
  --pretty indents JSON. Help and --version are plain text.

docdif is in development: inspect, text, revisions, and compare arrive
with the Word reader (PLAN.md, milestone M1).";

#[derive(Debug, Parser)]
#[command(
    name = "docdif",
    bin_name = "docdif",
    version,
    about = "Compare Word documents: paragraphs, tables, notes, headers and footers.",
    after_help = ROOT_AFTER
)]
pub struct Cli {
    /// Indent JSON output.
    #[arg(long, global = true)]
    pub pretty: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// This docdif's version and the process contract it speaks.
    #[command(after_help = "Examples:
  docdif version")]
    Version,
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Version => "version",
        }
    }
}
