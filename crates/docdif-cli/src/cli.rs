//! The command model. Help text here is the CLI's only command inventory.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

const ROOT_AFTER: &str = "\
Typical flow:
  1. docdif inspect contract.docx                counts and styles (no text)
  2. docdif compare old.docx new.docx            what changed, paragraphs aligned
  3. docdif compare old.docx new.docx --kind text --format text
  4. docdif text new.docx --heading Fees --format text
  5. docdif revisions new.docx                   the file's own tracked changes

Output:
  Commands print one JSON object to stdout: {ok, command, result, warnings,
  error, metadata}. Exit status 0 = ok, 1 = failure, 2 = invalid invocation.
  Views accept --format text for a compact listing; failures stay JSON.
  --pretty indents JSON. Help and --version are plain text.

docdif reads .docx and .docm files (and their templates) as saved; it
needs no Word. A file with tracked changes is read with all of them
accepted (--revisions reject reads the original text), and a
tracked_changes warning says so. In this version only the body's
paragraphs and tables are compared; a not_compared warning names what else
a file holds (notes, headers and footers, pictures, text boxes, comments).
Formatting is not compared.";

#[derive(Debug, Parser)]
#[command(
    name = "docdif",
    bin_name = "docdif",
    version,
    about = "Compare Word documents, with paragraphs and tables paired by content.",
    after_help = ROOT_AFTER
)]
pub struct Cli {
    /// Indent JSON output.
    #[arg(long, global = true, display_order = 100)]
    pub pretty: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Json,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Kind {
    /// A paragraph inserted, deleted, or moved.
    Paragraph,
    /// A paired paragraph's text.
    Text,
    /// A table inserted, deleted, or moved, or its rows, columns, and cells.
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Revisions {
    /// Every tracked change accepted (what Word shows).
    Accept,
    /// Every tracked change rejected (the original text).
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Align {
    /// Pair paragraphs and tables by their text.
    Content,
    /// Pair block n with block n.
    Position,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Document structure without its text.
    ///
    /// Counts of paragraphs, headings, tables, sections, notes, comments,
    /// pictures, and tracked changes, and the paragraph styles in use.
    #[command(after_help = "\
Examples:
  docdif inspect contract.docx
  docdif inspect contract.docx --format text")]
    Inspect {
        /// The document (.docx or .docm).
        doc: PathBuf,
        /// How tracked changes are read.
        #[arg(long, value_enum, default_value_t = Revisions::Accept)]
        revisions: Revisions,
        /// JSON envelope, or a compact text listing.
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// The body's paragraphs and tables, with the headings above each.
    ///
    /// Each paragraph or table comes with its index and its style.
    #[command(after_help = "\
Examples:
  docdif text contract.docx
  docdif text contract.docx --heading Fees --format text
  docdif text contract.docx --paragraph 40-45

Paragraphs and tables are numbered separately, from 1, in the view read
(--revisions). Tabs are \\t and line breaks \\n. Field results (page
numbers, cross-references) show the text Word saved.")]
    Text {
        /// The document (.docx or .docm).
        doc: PathBuf,
        /// Only blocks under a heading containing this text (case ignored).
        #[arg(long)]
        heading: Option<String>,
        /// Only paragraph N, or paragraphs N-M (1-based); tables are left out.
        #[arg(long, value_name = "N[-M]")]
        paragraph: Option<String>,
        /// How tracked changes are read.
        #[arg(long, value_enum, default_value_t = Revisions::Accept)]
        revisions: Revisions,
        /// JSON envelope, or a compact text listing.
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// The document's own tracked changes.
    ///
    /// Each change with its kind, author, date, text, and where it is.
    #[command(after_help = "\
Examples:
  docdif revisions contract.docx
  docdif revisions contract.docx --format text

Kinds: insert, delete, moveFrom, moveTo, paragraphInsert and
paragraphDelete (a paragraph mark), rowInsert, rowDelete, and format
(changed formatting). paragraph counts the body's paragraphs as written,
every change shown; table, row, and column likewise.")]
    Revisions {
        /// The document (.docx or .docm).
        doc: PathBuf,
        /// JSON envelope, or a compact text listing.
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// What changed between two documents' bodies.
    ///
    /// Paragraphs and tables pair by content, so an inserted or moved clause
    /// is one change.
    #[command(after_help = "\
Examples:
  docdif compare v1.docx v2.docx
  docdif compare v1.docx v2.docx --kind text --format text
  docdif compare v1.docx v2.docx --revisions reject
  docdif compare draft.docx draft.docx --base-revisions reject

Reading the result:
  Each change has a stable id, a kind, a status (changed, onlyBase,
  onlyOther, moved), the headings above it, and base and other sides with
  the paragraph, or the table, row, and column (1-based), and the text.
  Kinds: paragraph (inserted, deleted, moved), text (a paired paragraph's
  text, with the changed words as UTF-16 ranges in marks; marks are left
  out when the texts share too little to mark), and table (a
  table inserted, deleted, or moved, or a row, column, or cell). Blank
  paragraphs are not compared. summary counts block pairs by status and
  every change by kind; listed and omitted say what --kind and --limit
  left out. Comparing a file with itself under --base-revisions reject
  lists its tracked changes as differences.")]
    Compare {
        /// The earlier document (left side).
        base: PathBuf,
        /// The later document (right side).
        other: PathBuf,
        /// Only these kinds of change.
        #[arg(long, value_enum, value_delimiter = ',')]
        kind: Vec<Kind>,
        /// The most changes to list; 0 lists every change.
        #[arg(long, default_value_t = 500)]
        limit: usize,
        /// Also list every block pair, unchanged ones included.
        #[arg(long)]
        all: bool,
        /// How both files' tracked changes are read.
        #[arg(long, value_enum, default_value_t = Revisions::Accept)]
        revisions: Revisions,
        /// How the base file's tracked changes are read (overrides --revisions).
        #[arg(long, value_enum)]
        base_revisions: Option<Revisions>,
        /// How the other file's tracked changes are read (overrides --revisions).
        #[arg(long, value_enum)]
        other_revisions: Option<Revisions>,
        /// How blocks are paired.
        #[arg(long, value_enum, default_value_t = Align::Content)]
        align: Align,
        /// JSON envelope, or a compact text listing.
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
        /// Write the result here; stdout then carries a summary envelope.
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Replace an existing output file (never a compared document).
        #[arg(long)]
        force: bool,
    },
    /// This docdif's version and the process contract it speaks.
    #[command(after_help = "Examples:
  docdif version")]
    Version,
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Inspect { .. } => "inspect",
            Self::Text { .. } => "text",
            Self::Revisions { .. } => "revisions",
            Self::Compare { .. } => "compare",
            Self::Version => "version",
        }
    }
}
