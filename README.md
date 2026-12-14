# docdif

`docdif` compares two documents and reports what changed: paragraphs,
tables, footnotes, headers and footers, pictures, and page setup.
Paragraphs are matched by content, so an inserted or moved clause is one
change, not every paragraph after it. Agents read its JSON; people read
its side-by-side HTML report. Word (`.docx`, `.docm`) comes first, then
PDF, HWP, and HWPX. It does not need Word. A legacy `.doc`, an `.rtf`, or
a password-protected file is refused: save it from Word as `.docx` first.

**Status:** the planned v1 (M0 to M5) is built; no release is published
yet. The body of a Word document (paragraphs, tables, tracked changes), its
footnotes and endnotes, headers and footers, text boxes, pictures, and
sections are read and compared, numbered paragraphs carry the label Word
shows (제3조, 1.1, (a)), and what Word recomputes (page numbers, tables of
contents, cross-references, dates, and the labels after an inserted clause)
is counted apart. Formatting and comments are not compared. See
[PLAN.md](PLAN.md).

## Installing

Releases carry one archive, for Windows x64: download it from the
[Releases page](https://github.com/cpaikr/docdif/releases), extract
`docdif.exe`, and put it on `PATH`. `docdif upgrade` then keeps it current.
When that page lists no release, and on other platforms, build from source
with Rust 1.89 or later and a C compiler:

```sh
cargo install --locked --git https://github.com/cpaikr/docdif docdif-cli
```

The agent skill is [`skills/docdif/`](skills/docdif/SKILL.md): copy the
folder to where your agent reads skills. It teaches an agent which command
to run and how to judge the result.

## Commands

Every command prints one JSON envelope on stdout (`--pretty` indents it)
unless `--format text` asks for a plain listing; `docdif <command> --help`
has the details and examples.

- `docdif inspect DOC`: counts of paragraphs, headings, numbered
  paragraphs, tables, sections, headers, footers, notes, comments, pictures, text boxes, fields, and
  tracked changes, and the styles in use. No document text.
- `docdif text DOC [--heading TEXT] [--paragraph N[-M]]`: the body's
  blocks with index, style, list label, the headings above them, and
  their pictures and text boxes.
- `docdif revisions DOC`: the document's tracked changes with kind,
  author, date, text, and place.
- `docdif compare BASE OTHER`: what changed between two documents, with
  differences only in computed field results, or only in labels that
  follow from the paragraphs before them, counted as `computed`. Options:
  `--kind KIND,...` (`paragraph`, `text`, `table`, `note`, `header`,
  `footer`, `picture`, `textbox`, `section`, `numbering`), `--limit N`
  (default 500; 0 for all), `--all` (every block pair), `--revisions accept|reject` (default
  accept), `--base-revisions`/`--other-revisions`, `--align
  content|position`, and `-o FILE [--force]`.
- `docdif compare BASE OTHER --format html -o report.html`: the side-by-side
  report for people, one file that opens in a browser and fetches nothing.
  `N` and `P` (or `J` and `K`) step through the changes. It shows every
  change whatever `--limit` says. It holds the documents' text and changed
  pictures, so it is as confidential as they are. [DESIGN.md](DESIGN.md)
  describes it.
- `docdif version` prints the version, the contract, and how docdif was
  installed, and with `--check` how it compares with the latest release;
  `docdif --version` prints the version.
- `docdif upgrade` replaces a release archive's `docdif.exe` with the latest
  release; `--check` only reports what it would do.

`inspect`, `text`, and `compare` read tracked changes accepted by default;
`--revisions reject` reads the text before them.

### Update checks

A `compare` that prints JSON asks GitHub for the latest release, at most
once a day, and when it has something to report, such as a newer release,
adds an `advisories` list to the envelope. The result and exit status never
change, and a check never installs anything. Set `DOCDIF_NO_UPDATE_CHECK=1`
to turn checks off. What is contacted, sent, and cached:
["Network use"](skills/docdif/references/installation.md#network-use).

### Upgrading

`docdif upgrade` runs only when asked. It downloads the latest archive,
checks it against the SHA-256 in the release manifest, runs the new
executable to confirm its version, and swaps it in. When the swap fails, it
puts the old executable back; if it cannot, or is killed halfway, one rename
brings docdif back. A build from source fails with `unmanaged_installation`
before any request: update it with cargo.
["Updating"](skills/docdif/references/installation.md#updating) has the
details, recovery included.

### Files

| Path | Purpose |
|---|---|
| `crates/docdif` | Library: document rules, no process I/O |
| `crates/docdif-cli` | The `docdif` executable and the process contract |
| `crates/docdif-fixtures` | Synthetic test documents from hand-written XML |
| `skills/docdif/` | The agent skill and its evals |
| `fixtures/word/` | Word-saved documents with invented content |
| `fixtures/private/` | Real documents for local checks; git-ignored |
| `scripts/check.py` | All repository checks |
| `scripts/notices.py` | Writes the linked crates' licence notices for the release archive |
| `scripts/word_fixture.py` | Has Word write `fixtures/word/` (Windows, Word, pywin32) |
| `scripts/parity.py`, `scripts/revision_parity.py`, `scripts/numbering_parity.py` | Oracles: python-docx text, Word's Accept and Reject All, Word's list labels |

## Building

Rust 1.89 or later, and a C compiler for the TLS library:

```sh
cargo build --release
python scripts/check.py
```

`scripts/check.py` needs only the Python standard library and makes no
network request of docdif's. With
python-docx installed it also opens every fixture with it and checks
`docdif text` against it; on Windows with Word and pywin32 it checks
the accepted and rejected views, and the list labels, against Word's
own.

## Licence

[Elastic License 2.0](LICENSE.md). A release archive also holds the licence
notices of the libraries `docdif.exe` links: `THIRD-PARTY-NOTICES.txt`, and
`RUST-NOTICES.html` for the Rust standard library.
