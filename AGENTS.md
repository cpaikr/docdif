# Repository instructions

## Scope

- This repository owns the `docdif` CLI, which compares two documents
  (Word `.docx` first; PDF, HWP, and HWPX later) with content-aligned
  paragraphs, and, from M5, the `docdif` agent skill that drives it.
- `crates/docdif` owns every document rule and has no process I/O.
  `crates/docdif-cli` adapts it to the process contract.
  `crates/docdif-fixtures` writes synthetic test documents and is used only
  by tests.
- Format-neutral modules sit at the top of `crates/docdif/src`;
  Word-specific code goes under `docx/`.

## Read first

- `PLAN.md` for decisions, the milestone in progress, and the next action.
- `TODO.md` for open items and facts still to verify.
- `ARCHITECTURE.md` for boundaries, invariants, and the JSON process
  contract.
- `DESIGN.md` for how the HTML report looks and what it leaves out.
- `README.md` for commands and building.

## Confidentiality

- `fixtures/private/` holds real documents and is git-ignored. Their
  contents, file names, headings, sizes, and derived values must never be
  committed, quoted in docs, tests, or commit messages, or uploaded.
- Public tests use only synthetic documents built by
  `crates/docdif-fixtures` or Word-saved files with invented content
  (`scripts/word_fixture.py`).

## Working rules

- The process contract is a compatibility surface: one newline-terminated
  stdout document per invocation, stable `error.code` values, and exit codes
  0/1/2. Add fields without removing old ones; a breaking change needs a new
  `metadata.contract`. Keep its shape aligned with `../xldif` and
  `../pptdif`.
- Modules copied from pptdif (`package.rs`, `xml.rs`, `align.rs`,
  `textdiff.rs`, `error.rs`) name their origin. When fixing one, check
  whether pptdif and xldif need the same fix.
- A file-format fact is verified only after it has been observed in a
  Word-saved document. Until then, mark it as unverified in `TODO.md` and
  the code.
- A behavior change needs a test: CLI behavior in
  `crates/docdif-cli/tests/cli.rs`, library behavior next to the code.

## Validation

- `python scripts/check.py` runs `cargo fmt`, `clippy` (pedantic, warnings
  denied), `test`, a CLI smoke run, and a package-structure check of the
  synthetic and Word-saved fixtures (also opened with python-docx when it
  is installed).
- Run it after any change to code or fixtures.
