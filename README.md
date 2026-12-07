# docdif

`docdif` compares two documents and reports what changed: paragraphs,
tables, footnotes, headers and footers, pictures, and page setup.
Paragraphs are matched by content, so an inserted or moved clause is one
change, not every paragraph after it. Agents read its JSON; people read
its side-by-side HTML report. Word (`.docx`, `.docm`) comes first, then
PDF, HWP, and HWPX. Its results never depend on Word; Word is used only
to convert inputs the reader rejects, such as `.doc`, where it is installed.

**Status:** M0 (scaffold and survey) is done; no document is read yet.
The next milestone, M1, adds the Word reader and `inspect`, `text`,
`revisions`, and `compare` over the body. See [PLAN.md](PLAN.md).

## Commands

- `docdif version` prints the version and contract as a JSON envelope.
- `docdif --help` lists commands; `docdif --version` prints the version.

The planned commands are in [PLAN.md](PLAN.md), "Commands".

| Path | Purpose |
|---|---|
| `crates/docdif` | Library: document rules, no process I/O |
| `crates/docdif-cli` | The `docdif` executable and the process contract |
| `crates/docdif-fixtures` | Synthetic test documents from hand-written XML |
| `fixtures/word/` | Word-saved documents with invented content |
| `fixtures/private/` | Real documents for local checks; git-ignored |
| `scripts/check.py` | All repository checks |
| `scripts/word_fixture.py` | Has Word write `fixtures/word/` (Windows, Word, pywin32) |

## Building

Rust 1.88 or later:

```sh
cargo build --release
python scripts/check.py
```

`scripts/check.py` needs only the Python standard library; with
python-docx installed it also opens every fixture with it.

## Licence

[Elastic License 2.0](LICENSE.md).
