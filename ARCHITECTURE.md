# Architecture

`docdif` is one Rust implementation of document reading and comparison,
shipped as a standalone executable. [README.md](README.md) owns commands
and building; [PLAN.md](PLAN.md) owns the design decisions and milestones.
This file describes what exists now and the boundaries new code must
respect. As of M0 the workspace, the shared modules, the process contract,
and the fixtures exist; no document is read yet.

## Boundaries

```text
skills/docdif ──(docdif …; JSON on stdout)──► crates/docdif-cli ──► crates/docdif
  routing, judgment (M5)                        process contract     document rules
```

- [`crates/docdif`](crates/docdif/src/lib.rs) owns every document rule and
  has no process I/O. Format-neutral modules sit at the top; Word-specific
  ones will live under `docx/` (reader, model, revisions, numbering, diff,
  html, views; PLAN.md, "Architecture").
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
  changed to name Word documents. Until the M1 reader calls them, the private ones carry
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

## Invariants

- **No writes to inputs.** docdif only reads documents and never writes
  one.
- **No Word in results.** JSON results never depend on Word being
  installed; Word converts inputs and serves as a test oracle only.
- **Bounded reads.** Every archive read is capped (`Limits`), so a hostile
  file fails with `invalid_archive`.
- **Confidentiality.** Nothing derived from `fixtures/private/` reaches a
  committed file or check output beyond counts.

## Process contract

Contract version 1, shared in shape with xldif and pptdif:

- One newline-terminated document on stdout per invocation: the JSON
  envelope `{ok, command, result, warnings, error, metadata}`, or plain
  text for help and `--version`. stderr stays empty, even on a panic.
- `ok` is true exactly when the exit status is 0. Exit 1 is a failure, 2 an
  invalid invocation (`error.code` `invalid_invocation`).
- `metadata` is `{tool: "docdif", version, contract: "1"}`.
- `error.code` values are stable: `file_not_found`, `invalid_archive`,
  `unsupported_format`, `invalid_xml`, `invalid_argument`,
  `output_exists`, `io_error`, `invalid_invocation`, `internal_error`;
  `word_failed` and `format_mismatch` arrive with the commands that raise
  them.
