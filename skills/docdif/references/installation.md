# Installing docdif

`docdif` is a single executable. It does not need Word, and the released one
needs nothing else installed.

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

docdif never updates itself. `docdif version --check` asks GitHub for the
latest release and reports on it in `result.releaseCheck`:

- `comparison`: `newer` (a newer release exists, `latestVersion` at
  `releaseUrl`), `equal`, `ahead` (this docdif is newer than the latest
  release), `no_stable_release`, `uncomparable` (this build has no plain
  version), or null when nothing is known.
- `freshness`: `fresh` (learned within a day), `stale`, or `unavailable`.
  Without an answer the report falls back on the last one, learned at
  `observedAt`.
- `distribution`: `incomplete_distribution` when the latest release lacks
  this platform's archive, otherwise `complete`.
- `problems`: what went wrong, if anything. It always explains a null
  `comparison`.

To update, the way it was installed:

- from a release: download the newer archive and replace `docdif.exe`;
- from source: `cargo install --locked --git
  https://github.com/cpaikr/docdif --tag v<version> docdif-cli`.

## Network use

docdif reads and compares documents without the network. It has one use for
it, the update check, and nothing about a document, its name, or the result
is sent or cached.

- **When.** `docdif version --check` asks every time. A `docdif compare BASE
  OTHER` that prints JSON asks when its last answer is a day old, or an hour
  after a failed request, and adds an `update_available` advisory when there
  is a newer release. No other command asks.
- **What is contacted.** `github.com`, and the host it redirects release
  files to (under `githubusercontent.com`), over HTTPS. The request carries
  docdif's version as its User-Agent; like any request, it shows the sender's
  network address. The certificate is checked by the operating system, and
  Windows may ask the certificate's issuer whether it was revoked.
- **Through a proxy** when `ALL_PROXY`, `HTTPS_PROXY`, or `HTTP_PROXY` (or
  their lower-case forms) names one; `NO_PROXY` exempts hosts. Windows' own
  proxy setting is not read.
- **Limits.** It adds at most 1.5 seconds to a command.
- **Cache.** What it learned of the latest release, in
  `%LOCALAPPDATA%\docdif\cache` (Windows), `~/Library/Caches/docdif`
  (macOS), or `$XDG_CACHE_HOME/docdif` or `~/.cache/docdif` (elsewhere);
  `DOCDIF_CACHE_DIR` moves it.
- **Off.** `DOCDIF_NO_UPDATE_CHECK=1` turns every check off.

## After installing

Run `docdif version`, then resume the task. A comparison that fails with
an `error.code` is not an installation problem; read its `hint`.
