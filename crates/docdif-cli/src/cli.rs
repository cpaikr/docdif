//! The command model. Help text here is the CLI's only command inventory.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

const ROOT_AFTER: &str = "\
Typical flow:
  1. docdif inspect contract.docx                counts and styles (no text)
  2. docdif compare old.docx new.docx            what changed, paragraphs aligned
  3. docdif compare old.docx new.docx --kind text --format text
  4. docdif text new.docx --heading Fees --format text
  5. docdif compare old.docx new.docx --format html -o report.html
                                                 side by side, for people
  6. docdif revisions new.docx                   the file's own tracked changes

Output:
  Commands print one JSON object to stdout: {ok, command, result, warnings,
  error, metadata}. Exit status 0 = ok, 1 = failure, 2 = invalid invocation.
  Views accept --format text for a compact listing; failures stay JSON.
  --pretty indents JSON. Help and --version are plain text.

docdif reads .docx and .docm files (and their templates) as saved; it
needs no Word. A file with tracked changes is read with all of them
accepted (--revisions reject reads the original text), and a
tracked_changes warning says so. compare covers the body's paragraphs and
tables, footnotes and endnotes, headers and footers, pictures, text boxes,
page setup, and list numbering. List labels (1.1, (a), 제3조) are shown
as Word computes them. Page numbers, tables of contents, cross-references,
and dates Word recomputes, and labels that only count differently because
of the paragraphs before them, are counted apart as computed. A not_compared
warning names what else a file holds (comments, charts, SmartArt, embedded
objects, other shapes). Formatting is not compared.

docdif upgrade installs the latest release over a release archive's
executable; nothing else does.";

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

/// What `compare` can print or write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CompareFormat {
    Json,
    Text,
    /// A side-by-side report for people, written to the file `-o` names.
    Html,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Kind {
    /// A paragraph inserted, deleted, or moved.
    Paragraph,
    /// A paired paragraph's text.
    Text,
    /// A table inserted, deleted, or moved, or its rows, columns, and cells.
    Table,
    /// A footnote or endnote inserted, deleted, or changed.
    Note,
    /// A header inserted, deleted, or changed.
    Header,
    /// A footer inserted, deleted, or changed.
    Footer,
    /// A picture inserted, deleted, or replaced.
    Picture,
    /// A text box inserted, deleted, or changed.
    Textbox,
    /// A section's page setup, or a section inserted or deleted.
    Section,
    /// A paired paragraph's list, list level, number format, or restart, or
    /// numbering added or removed.
    Numbering,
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
    /// Counts of paragraphs, headings, numbered paragraphs, tables, sections,
    /// headers and footers, notes, comments, pictures, text boxes, fields,
    /// and tracked changes, and the paragraph styles in use.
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
numbers, cross-references) show the text Word saved. The label Word shows
before a numbered paragraph is apart from its text (label, and rowLabels
for a table's cells); headings above a block, and --heading, include it. A
symbol font's bullet shows as •. A numbering_unknown warning names number
formats docdif cannot write, whose paragraphs have no label. A paragraph's text
boxes are listed apart from its text (textBoxes), and its pictures are
counted (pictures).")]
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
every change shown; table, row, and column likewise. A change in a note,
header, or footer is at that note (footnote or endnote, by its order in
the file) or at the first section naming that header or footer; one in a
text box is at the paragraph anchoring it.")]
    Revisions {
        /// The document (.docx or .docm).
        doc: PathBuf,
        /// JSON envelope, or a compact text listing.
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// What changed between two documents.
    ///
    /// Paragraphs and tables pair by content, so an inserted or moved clause
    /// is one change; notes, headers, footers, pictures, text boxes, and
    /// page setup are compared too.
    #[command(after_help = "\
Examples:
  docdif compare v1.docx v2.docx
  docdif compare v1.docx v2.docx --kind text --format text
  docdif compare v1.docx v2.docx --revisions reject
  docdif compare draft.docx draft.docx --base-revisions reject
  docdif compare v1.docx v2.docx --format html -o report.html

The HTML report:
  One file for a browser, fetching nothing: both documents side by side as
  running text, every change marked, with a stepper (keys N and P) and an
  outline. It needs -o. It shows every change whatever --limit says, since
  its reader could not tell that some are missing; with --kind it says how
  many changes of other kinds it leaves unmarked. It holds the documents'
  text and changed pictures: treat it as confidential as they are.

Reading the result:
  Each change has a stable id, a kind, a status (changed, onlyBase,
  onlyOther, moved), the headings above it, and base and other sides with
  where it is (1-based) and the text. Kinds: paragraph (inserted, deleted,
  moved), text (a paired paragraph's text, with the changed words as
  UTF-16 ranges in marks; marks are left out when the texts share too
  little to mark), table (a table inserted, deleted, or moved, or a row,
  column, or cell), note (a footnote or endnote, paired through the
  paragraphs referencing it), header and footer (by section and type:
  default, first, even), picture (by image: its bytes' hash, or a linked
  picture's target), textbox (paired through its anchoring paragraph),
  section (page size, orientation, margins, columns), and numbering (a
  paired paragraph's list, list level, number format, start, or restart,
  or numbering added or removed; numbering on each side gives the label, level, and
  format). label on a side is the list label Word shows at that paragraph
  or cell; one that differs only because of the paragraphs before it, as
  after an inserted clause, is counted in summary.computed, not listed.
  Blank paragraphs are not compared. Field results Word recomputes (PAGE, NUMPAGES, TOC,
  PAGEREF, REF, SEQ, STYLEREF, and dates) compare by the field's code: a
  difference only in such a result is counted in summary.computed, not
  listed. summary counts body block pairs by status and every change by
  kind; listed and omitted say what --kind and --limit left out. Comparing
  a file with itself under --base-revisions reject lists its tracked
  changes as differences.")]
    Compare {
        /// The earlier document (left side).
        base: PathBuf,
        /// The later document (right side).
        other: PathBuf,
        /// Only these kinds of change.
        #[arg(long, value_enum, value_delimiter = ',')]
        kind: Vec<Kind>,
        /// The most changes to list; 0 lists every change. An HTML report
        /// always shows every change.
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
        /// JSON envelope, a compact text listing, or an HTML report (needs -o).
        #[arg(long, value_enum, default_value_t = CompareFormat::Json)]
        format: CompareFormat,
        /// Write the result here (required for html); stdout then carries a
        /// summary envelope.
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Replace an existing output file (never a compared document).
        #[arg(long)]
        force: bool,
    },
    /// This docdif's version and the process contract it speaks.
    ///
    /// With --check, also how it compares with the latest release.
    #[command(after_help = "\
Examples:
  docdif version
  docdif version --check

--check asks GitHub for the latest release and adds releaseCheck: comparison
(newer, equal, ahead, no_stable_release, or uncomparable; null when nothing
is known, and problems says why), latestVersion, releaseUrl, and freshness
(fresh, stale, or unavailable). A problem is part of the result, not a
failure: without an answer the report falls back on the last one. A JSON
compare asks at most once a day, or an hour after a failed request, and
adds advisories to its envelope when there is something to say. A check
never installs anything. DOCDIF_NO_UPDATE_CHECK=1 turns checks off.

installation says how this docdif was installed: release_archive (docdif
upgrade updates it) or source (cargo install updates it). target is the
platform's release archive, or null where there is none.")]
    Version {
        /// Compare with the latest published release.
        #[arg(long)]
        check: bool,
    },
    /// Replace this docdif with the latest release.
    ///
    /// Only an executable from a release archive replaces itself.
    #[command(after_help = "\
Examples:
  docdif upgrade --check
  docdif upgrade

upgrade asks GitHub for the latest release, downloads this platform's
archive, checks it against the release's SHA-256, runs the new executable
to confirm its version, and swaps it in. On Windows the running executable
stays beside it as .docdif-old-<pid>.exe until the next upgrade removes it.
result.status is up_to_date, ahead, update_available or
incomplete_distribution (with --check), or upgraded; --check downloads no
archive and changes nothing. When an upgrade fails, the message says whether
the installation was left as it was.

A docdif built from source (cargo install) fails with
unmanaged_installation, and the hint names the cargo command that updates
it. DOCDIF_NO_UPDATE_CHECK does not apply: upgrade runs only when asked.")]
    Upgrade {
        /// Report what an upgrade would do without downloading or changing
        /// anything.
        #[arg(long)]
        check: bool,
    },
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Inspect { .. } => "inspect",
            Self::Text { .. } => "text",
            Self::Revisions { .. } => "revisions",
            Self::Compare { .. } => "compare",
            Self::Version { .. } => "version",
            Self::Upgrade { .. } => "upgrade",
        }
    }
}
