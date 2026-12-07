# Architecture

`docdif` is one Rust implementation of document reading and comparison,
shipped as a standalone executable. [README.md](README.md) owns commands
and building; [PLAN.md](PLAN.md) owns the design decisions and milestones.
This file describes what exists now and the boundaries new code must
respect. As of M1 docdif reads a Word document's body (paragraphs and
tables, tracked changes in either view) and compares two bodies.

## Boundaries

```text
skills/docdif ──(docdif …; JSON on stdout)──► crates/docdif-cli ──► crates/docdif
  routing, judgment (M5)                        process contract     document rules
```

- [`crates/docdif`](crates/docdif/src/lib.rs) owns every document rule and
  has no process I/O. Format-neutral modules sit at the top; Word-specific
  ones live under [`docx/`](crates/docdif/src/docx/mod.rs):
  - [reader.rs](crates/docdif/src/docx/reader.rs): the package into the
    model, resolving tracked changes into one view as it reads (accept
    keeps insertions and move targets, reject keeps deletions and move
    sources; a paragraph mark removed in the view joins two paragraphs);
  - [model.rs](crates/docdif/src/docx/model.rs): the immutable document:
    blocks (paragraphs, tables of rows of cells of blocks), sections,
    styles with outline levels, revisions with their location, counts of
    content not compared, and reader warnings;
  - [diff.rs](crates/docdif/src/docx/diff.rs): body comparison. Blocks
    align as one sequence keyed by heading text with typed labels (제3조,
    1.1, (a)) dropped; paired tables align columns, then rows by their
    cells in aligned columns (so a column reorder is one moved column),
    then cells;
    changed text carries word marks. Each pairing runs in a fixed
    orientation and is turned round, so swapping inputs mirrors the result;
  - [views.rs](crates/docdif/src/docx/views.rs): the `inspect`, `text`,
    and `revisions` results and every command's `--format text` listing.

  [format.rs](crates/docdif/src/format.rs) tells formats apart by their
  bytes, so two inputs of different formats fail as `format_mismatch`.
  The shared modules:
  - [package.rs](crates/docdif/src/package.rs): the bounded ZIP archive,
    member lookup, content types, and relationships;
  - [xml.rs](crates/docdif/src/xml.rs): a pull parser with local names,
    resolved references, and a depth cap;
  - [align.rs](crates/docdif/src/align.rs): sequence alignment (anchors on
    unique content, similarity in the gaps, moves);
  - [textdiff.rs](crates/docdif/src/textdiff.rs): word-level change marks
    inside two texts;
  - [error.rs](crates/docdif/src/error.rs): stable error categories.

  All five were copied from pptdif at `4403b1b` (which took them from
  xldif at `8b272fd`) and say so in their headers; only their wording was
  changed to name Word documents, and the M0 review fixes marked "Not in
  pptdif" (listed in [TODO.md](TODO.md) for the siblings). Parts M2 will
  read still leave some of `package` and `xml` unused, hence their
  `dead_code` allowances in `lib.rs`.
- [`crates/docdif-cli`](crates/docdif-cli/src/main.rs) parses arguments
  (clap), runs one command, and writes one stdout document
  ([envelope.rs](crates/docdif-cli/src/envelope.rs)). It will own the one
  place docdif starts another program: Word, converting inputs the reader
  rejects (PLAN.md, "Word's role").
- [`crates/docdif-fixtures`](crates/docdif-fixtures/src/lib.rs) assembles
  synthetic documents from hand-written XML parts (body, styles,
  numbering, notes, comments, headers, footers). No shipped crate depends
  on it. `cargo run -p docdif-fixtures --example write_fixtures -- DIR`
  writes them out for checks run outside Rust.
- [`scripts/word_fixture.py`](scripts/word_fixture.py) has Word (COM, on
  Windows) save the invented documents in [`fixtures/word/`](fixtures/word),
  the evidence for file-format facts.
- Two oracles check the reader from outside, both run by `check.py`:
  [`scripts/parity.py`](scripts/parity.py) compares `docdif text` with
  python-docx, and [`scripts/revision_parity.py`](scripts/revision_parity.py)
  compares the accepted and rejected views with Word's own Accept All and
  Reject All (Windows with Word only).

## Invariants

- **No writes to inputs.** docdif only reads documents and never writes
  one.
- **No Word in results.** JSON results never depend on Word being
  installed; Word converts inputs and serves as a test oracle only.
- **Bounded reads.** Every archive read is capped (`Limits`), so a hostile
  file fails with `invalid_archive`; the reader caps records too.
- **One view per read.** A document is read with its tracked changes all
  accepted or all rejected; nothing downstream sees revision markup, only
  the revision list.
- **Symmetry.** `compare(a, b)` and `compare(b, a)` mirror each other:
  ties break by index, never by hash order.
- **Confidentiality.** Nothing derived from `fixtures/private/` reaches a
  committed file or check output beyond counts.

## Process contract

Contract version 1, shared in shape with xldif and pptdif:

- One newline-terminated document on stdout per invocation: the JSON
  envelope `{ok, command, result, warnings, error, metadata}`, or plain
  text for help, `--version`, and `--format text`. stderr stays empty, even on a panic.
- `ok` is true exactly when the exit status is 0. Exit 1 is a failure, 2 an
  invalid invocation (`error.code` `invalid_invocation`).
- `metadata` is `{tool: "docdif", version, contract: "1"}`.
- A `compare` warning about one input carries `side` (`base` or
  `other`), and its message names the file with `(base)` or `(other)`
  when both inputs have one file name.
- `error.code` values are stable: `file_not_found`, `invalid_archive`,
  `unsupported_format`, `invalid_xml`, `invalid_argument`,
  `output_exists`, `io_error`, `format_mismatch`, `invalid_invocation`,
  `internal_error`; `word_failed` arrives with the Word converter.
- `--format text` prints a plain listing instead of the envelope.
- `compare -o FILE` writes the result alone (indented JSON, or the text
  listing) to the file, and stdout carries the envelope with a summary
  and the output path as given. The output is never an input, even with
  `--force`.
- A PDF or HWPX input is `unsupported_format` until its reader exists;
  two inputs of different formats are `format_mismatch`.
