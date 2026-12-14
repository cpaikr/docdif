# Architecture

`docdif` is one Rust implementation of document reading and comparison,
shipped as a standalone executable. [README.md](README.md) owns commands
and building; [PLAN.md](PLAN.md) owns the design decisions and milestones.
This file describes what exists now and the boundaries new code must
respect. As of M5 docdif reads a Word document's body (paragraphs and
tables, tracked changes in either view), footnotes and endnotes, headers
and footers, text boxes, pictures, fields, and sections, computes the
label of every numbered paragraph, compares two documents across all of
them, and writes the comparison as JSON, text, or an HTML report.

## Boundaries

```text
skills/docdif ──(docdif …; JSON on stdout)──► crates/docdif-cli ──► crates/docdif
  routing, judgment                             process contract     document rules
```

- [`skills/docdif`](skills/docdif/SKILL.md) is the agent skill: which
  command answers which question and how to judge the result. It holds no
  document rule of its own; `scripts/check.py` has the CLI parse every
  command it names, looks up every code and status, and runs what its evals
  expect on the invented contracts that the `write_demo` example of
  `docdif-fixtures` writes.
- [`crates/docdif`](crates/docdif/src/lib.rs) owns every document rule and
  has no process I/O. Format-neutral modules sit at the top; Word-specific
  ones live under [`docx/`](crates/docdif/src/docx/mod.rs):
  - [reader.rs](crates/docdif/src/docx/reader.rs): the package into the
    model, resolving tracked changes into one view as it reads (accept
    keeps insertions and move targets, reject keeps deletions and move
    sources; a paragraph mark removed in the view joins two paragraphs).
    Notes, headers, and footers are read as stories of blocks, each
    header or footer part once, in the order sections first name it. A
    text box (the first `mc:Choice`, or a VML fallback only when there is
    no choice) and a picture (by an FNV-1a hash of its image part, or a
    linked picture by its target) hang off the paragraph that holds them,
    outside its text. A field keeps its instruction; the result of a
    computed field (`COMPUTED_FIELDS`: page numbers, tables of contents,
    cross-references, dates) is recorded as a computed range of the text.
    A field's structure is read as written in both views; a field nested
    in another's instruction belongs to that instruction; a field that
    never ends is read as no field (the story is read again without it).
    A section break or a note goes with a paragraph mark or reference
    removed in the view.
    Charts, SmartArt, embedded objects, other shapes, comments, and macros
    are counted for the `not_compared` warning;
  - [numbering.rs](crates/docdif/src/docx/numbering.rs): the label Word
    shows for each numbered paragraph, computed once a view is read, so
    paragraphs the view drops do not count. Its module doc states the
    rules: which list and level a paragraph is in, what shares a counter,
    what counts, and which stories count apart. A number format it does
    not know leaves the paragraph without a label and is counted in a
    `numbering_unknown` warning;
  - [model.rs](crates/docdif/src/docx/model.rs): the immutable document:
    blocks (paragraphs, tables of rows of cells of blocks), sections with
    their page setup and header and footer slots, header and footer
    stories, notes, styles with outline levels, revisions with their
    location (body, note, or header and footer), counts of content not
    compared, and reader warnings. `Paragraph::content` is the text with
    each computed result replaced by its field's instruction, which is
    what comparison sees. `Paragraph::emphasis` and `indent`, and
    `Document::images` (the small raster pictures themselves), are kept
    for the report alone and never compared;
  - [diff.rs](crates/docdif/src/docx/diff.rs): body comparison. Blocks
    align as one sequence keyed by heading text with typed labels (제3조,
    1.1, (a)) dropped; paired tables align columns, then rows by their
    cells in aligned columns (so a column reorder is one moved column),
    then cells; changed text carries word marks. A pair whose content is equal but
    whose text differs (only computed results changed) counts under
    `summary.computed` and is not listed (cells, text boxes, notes,
    headers, and footers too). Pictures and text boxes compare on paired
    paragraphs and cells, and are listed with a block, row, column, or
    cell only one file has; notes pair through references in
    paired paragraphs, cells, and text boxes, then by content; headers and footers by section
    and type in use; sections by index. A paired paragraph's list level,
    number format, or label text that differs, or numbering on one side
    only, is a `numbering` change next to any change of its text. So is,
    in the body, a paragraph put in another list, the first of a list
    split or merged, a restart the other side goes straight past, and the
    first label a level's changed start or restart rule shows in. A label
    that differs for any other reason follows from the paragraphs before
    it and counts as computed. Labels
    take no part in alignment. Ids are built from locations
    (`body:p3:p3:i1-1`, `note:f1:f1:note`,
    `header:s1.default:s1.default:header`, `section:s2:s2:section`,
    `body:p3:p4:numbering`), never
    from text. Each pairing runs in a fixed orientation and is turned
    round, so swapping inputs mirrors the result. `Comparison::pairing`
    keeps the lines of the body and of each paired table as they align, for
    the report, with the changes `--kind` and `--limit` left out, so that
    the report never calls their places the same, and which paragraphs each
    numbering change is of. It is not in the JSON;
  - [html.rs](crates/docdif/src/docx/html.rs): the HTML report, from the
    two documents and the comparison. It finds each change on the page by
    the change's place and numbers it by its index in `changes`
    (`data-c`), which is all its script works from. The style and script
    are files beside it, compiled in; `html.rs` holds their hashes for the
    page's policy, and a test prints the new ones after an edit.
    [DESIGN.md](DESIGN.md) owns its look and its limits;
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
  changed to name Word documents, and the review fixes marked "Not in
  pptdif" (listed in [TODO.md](TODO.md) for the siblings). `xml` keeps
  helpers only pptdif uses, hence its `dead_code` allowance in `lib.rs`.
- [`crates/docdif-cli`](crates/docdif-cli/src/main.rs) parses arguments
  (clap), runs one command, and writes one stdout document
  ([envelope.rs](crates/docdif-cli/src/envelope.rs)). docdif reaches
  the network only through [http.rs](crates/docdif-cli/src/http.rs), for
  GitHub release files: the cached, advisory update check in
  [release_check.rs](crates/docdif-cli/src/release_check.rs) (ported from
  pptdif at `716fa69`), and the explicit self-replacement in
  [upgrade.rs](crates/docdif-cli/src/upgrade.rs) (from `206b5c0`), which
  only a release archive's build performs (PLAN.md, "Update checks" and
  "Upgrade"). The one other program docdif starts is the new executable an
  upgrade downloaded, to read its version. Converting a `.doc` through Word is planned, not built
  ([TODO.md](TODO.md)).
- [`crates/docdif-fixtures`](crates/docdif-fixtures/src/lib.rs) assembles
  synthetic documents from hand-written XML parts (body, styles,
  numbering, notes, comments, headers, footers). No shipped crate depends
  on it. `cargo run -p docdif-fixtures --example write_fixtures -- DIR`
  writes them out for checks run outside Rust.
- [`scripts/word_fixture.py`](scripts/word_fixture.py) has Word (COM, on
  Windows) save the invented documents in [`fixtures/word/`](fixtures/word),
  the evidence for file-format facts.
- [`scripts/word_app.py`](scripts/word_app.py) starts and ends Word for
  the scripts that need one. It closes only documents in the script's own
  folder, and leaves a Word that holds any other open, shown to the user.
- Three oracles check the reader from outside, all run by `check.py`:
  [`scripts/parity.py`](scripts/parity.py) compares `docdif text` with
  python-docx; on Windows with Word,
  [`scripts/revision_parity.py`](scripts/revision_parity.py) compares the
  accepted and rejected views with Word's own Accept All and Reject All,
  and [`scripts/numbering_parity.py`](scripts/numbering_parity.py) the
  body's list labels with the ones Word shows.

## Invariants

- **No writes to inputs.** docdif only reads documents and never writes
  one.
- **No Word in results.** JSON results never depend on Word being
  installed; it serves as a test oracle only.
- **Upgrades are explicit and checked first.** Only `docdif upgrade` writes
  an executable, only in a release archive's build, and only after the
  archive's SHA-256 and the new executable's version check out. A failed
  swap puts the old one back. If that fails too
  (`upgrade_recovery_required`), or the process is killed between the two
  renames on Windows, the old one is still beside its place under another
  name, and the user renames it back. `tests/upgrade.rs` upgrades a running
  executable; the failed swaps are unit tests.
- **No document leaves the machine.** Nothing about a document is in the
  update check's request or its cache; `tests/release_check.rs` checks
  both. An upgrade reads no document. The whole of docdif's network behaviour is described in one place,
  ["Network use"](skills/docdif/references/installation.md#network-use).
- **Bounded reads.** Every archive read is capped (`Limits`), so a hostile
  file fails with `invalid_archive`; the reader caps records too, and the
  label text a document may hold.
- **One view per read.** A document is read with its tracked changes all
  accepted or all rejected; nothing downstream sees revision markup, only
  the revision list.
- **Symmetry.** `compare(a, b)` and `compare(b, a)` mirror each other:
  ties break by index, never by hash order.
- **One pairing.** The report draws the comparison's pairing and compares
  nothing itself. Every listed change is on the page, with a button, and
  what the page leaves out it names.
- **The report is inert.** One file, no request to anywhere; document text
  is escaped wherever it stands and never becomes an id, a style, or
  script; a content security policy with hashes holds if an escape is
  missed. `tests/html.rs` checks this of every report it makes, those of
  generated document pairs included.
- **Confidentiality.** Nothing derived from `fixtures/private/` reaches a
  committed file or check output beyond counts.

## Process contract

Contract version 1, shared in shape with xldif and pptdif:

- One newline-terminated document on stdout per invocation: the JSON
  envelope `{ok, command, result, warnings, error, metadata}`, or plain
  text for help, `--version`, and `--format text`. stderr stays empty,
  even on a panic; a command runs on a 16 MB stack, so input nested up to
  the parser's depth limit cannot overflow it.
- `ok` is true exactly when the exit status is 0. Exit 1 is a failure, 2 an
  invalid invocation (`error.code` `invalid_invocation`).
- `metadata` is `{tool: "docdif", version, contract: "1"}`.
- A `compare` warning about one input carries `side` (`base` or
  `other`), and its message names the file with `(base)` or `(other)`
  when both inputs have one file name.
- `error.code` values are stable: `file_not_found`, `invalid_archive`,
  `unsupported_format`, `invalid_xml`, `invalid_argument`,
  `output_exists`, `io_error`, `format_mismatch`, `invalid_invocation`,
  `internal_error`. `upgrade` alone adds `unmanaged_installation`,
  `release_unavailable`, `release_invalid`, `release_incomplete`,
  `verification_failed`, `version_uncomparable`, `upgrade_in_progress`,
  `upgrade_failed`, and `upgrade_recovery_required`.
- A success may carry `advisories`, a list of `{code, message, check}`
  notices about docdif itself (a newer release, or a problem checking for
  one), apart from `result` and `warnings`. The key is omitted when there
  are none, and an advisory never changes `ok`, the result, or the exit
  status. Only a `compare` that prints an envelope has them.
- `--format text` prints a plain listing instead of the envelope.
- M2 added fields without a contract change: `compare`'s
  `summary.computed`, the kinds `note`, `header`, `footer`, `picture`,
  `textbox`, and `section` (also for `--kind`), and places with
  `footnote`, `endnote`, `section`, `type`, `textbox`, `picture`, and
  `image`; `inspect`'s `headers`, `footers`, `textBoxes`, `fields`, and
  `computedFields`; and `text`'s per-block `pictures` and `textBoxes`.
- M3 added, also without one: the kind `numbering` (also for `--kind`);
  `label` and, on a `numbering` change or a text box, note, header, or
  footer of labels alone, `numbering` in a change's places;
  `inspect`'s `numbered`; `text`'s `label`, `rowLabels`, and
  `textBoxLabels`; and the warning `numbering_unknown`. Heading paths,
  and so `text --heading`, hold a numbered heading's label.
- M4 added, also without one: `--format html` for `compare`. Without `-o`
  it is `invalid_argument`, as in the siblings. `--limit` does not apply to
  it, so `listed` then counts every change of the kinds asked for.
- M5 added, also without one: `advisories`, and `version --check` with
  `result.releaseCheck`. With `upgrade` came the command's own result
  (`status`, `currentVersion`, `latestVersion`, `target`, `releaseUrl`,
  `executable`) and `version`'s `target` and `installation`.
- `compare -o FILE` writes the result alone (indented JSON, the text
  listing, or the report) to the file, and stdout carries the envelope with a summary
  and the output path as given. The output is never an input, even with
  `--force`. A new file is written beside its place and moved there whole;
  without `--force` one that appears meanwhile stays. `--force` writes over
  an existing file, which so keeps its permissions, and puts the old text
  back if that fails; only a process killed in between leaves it partly
  written.
- A PDF or HWPX input is `unsupported_format` until its reader exists;
  two inputs of different formats are `format_mismatch`.
