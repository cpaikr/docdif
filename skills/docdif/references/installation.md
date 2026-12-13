# Installing docdif

`docdif` is a single executable with no runtime dependencies. It does not
need Word.

## From a release

Releases carry one archive, for Windows x64:
`docdif-v<version>-x86_64-pc-windows-msvc.zip`, on
<https://github.com/cpaikr/docdif/releases>. Extract `docdif.exe` and put it
on `PATH`. When the page lists no release, or on another platform, build
from source.

## From source

With Rust 1.88 or later and a C compiler (on Windows, the Visual Studio
build tools Rust needs anyway):

```sh
cargo install --locked --git https://github.com/cpaikr/docdif docdif-cli
```

or, in a checkout, `cargo build --release`, which writes
`target/release/docdif` (`docdif.exe` on Windows).

## Updating

docdif never updates itself. `docdif version --check` reports whether a
newer release exists (`result.releaseCheck.comparison`: `newer`, `equal`,
`ahead`, or `no_stable_release`). To update, the way it was installed:

- from a release: download the newer archive and replace `docdif.exe`;
- from source: `cargo install --locked --git
  https://github.com/cpaikr/docdif --tag v<version> docdif-cli`.

A JSON `compare` makes the same check and adds an `update_available`
advisory when there is a newer release. It asks `github.com` at most once a
day (after a failed request, once an hour), takes at most 1.5 seconds, and
sends nothing but docdif's version. What it learned is kept in
`%LOCALAPPDATA%\docdif\cache` (Windows), `~/Library/Caches/docdif` (macOS),
or `$XDG_CACHE_HOME/docdif` or `~/.cache/docdif` (elsewhere);
`DOCDIF_CACHE_DIR` moves it. `DOCDIF_NO_UPDATE_CHECK=1` turns checks off.

## After installing

Run `docdif --version`, then resume the task. A comparison that fails with
an `error.code` is not an installation problem; read its `hint`.
