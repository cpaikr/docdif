# Repository instructions

## Scope

- This repository owns the `docdif` CLI, which compares two documents
  (Word `.docx` first; PDF, HWP, and HWPX later) with content-aligned
  paragraphs, and the `docdif` agent skill that drives it.
- `crates/docdif` owns every document rule and has no process I/O.
  `crates/docdif-cli` adapts it to the process contract.
  `crates/docdif-fixtures` writes synthetic test documents and is used only
  by tests.
- `skills/docdif/` is the published skill: `SKILL.md`, its `references/`,
  `agents/openai.yaml`, and `evals/`. It describes what the CLI does now,
  so a change to a command, option, kind, warning, or error it names
  changes the skill too.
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
- `package.rs`, `xml.rs`, `align.rs`, `textdiff.rs` and `error.rs` are local
  copies from pptdif. The CLI is local too. Until the [migration](TODO.md#shared-modules),
  check common fixes in both docdif and xldif's shared crates. For an affected
  Word path, fix the local copy and add a synthetic Word regression here.
  Check whether pptdif needs to update its pinned xldif revision.
- A file-format fact is verified only after it has been observed in a
  Word-saved document. Until then, mark it as unverified in `TODO.md` and
  the code.
- A behavior change needs a test: CLI behavior in
  `crates/docdif-cli/tests/cli.rs`, library behavior next to the code.
- No test or script makes a real network request: each run of the CLI sets
  `DOCDIF_NO_UPDATE_CHECK` or a local `DOCDIF_RELEASE_ORIGIN`. `docdif
  upgrade` ignores the first, so run it only against a local origin, or as a
  source build without `DOCDIF_FIXTURE_ARCHIVE_TARGET`, which refuses it.
  Nothing about a compared document goes into a request or the update cache.

## Release

- `.github/workflows/release.yml` builds and publishes the Windows x64
  archive when `sjunepark` (the maintainer) pushes a tag
  `v<major>.<minor>.<patch>`, for a commit on `main`, matching the workspace
  version in `Cargo.toml`, the version authority. Never push a
  tag, create a release, or run that workflow as part of ordinary work.
- For an authorized release, set the version in `Cargo.toml`, run
  `cargo update --workspace` and land both files on `main`. Confirm the
  intended commit and version before the maintainer tags it. The release
  runs [CI](.github/workflows/ci.yml) on that commit on Linux and Windows.
  Both must pass along with the Windows archive build and smoke checks.
  Publication stops if the tag changes. Retry transient failures on the
  same revision. For code fixes, use a new version and tag.
- Released docdifs upgrade themselves to the new archive by the rules they
  shipped with. Before changing the archive, the manifest, or `--version`,
  read PLAN.md, "Upgrade", "What later releases must keep".

## Validation

- `python scripts/check.py` runs `cargo fmt`, `clippy` (pedantic, warnings
  denied), `test`, a CLI smoke run, a check of the skill against the CLI's
  help, the release archive's licence notices, and a package-structure
  check of the synthetic and Word-saved fixtures (also opened with
  python-docx when it is installed).
- Run it after any change to code, the skill, or fixtures.
