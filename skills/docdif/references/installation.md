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

With Rust 1.89 or later and a C compiler (on Windows, the Visual Studio
build tools Rust needs anyway):

```sh
cargo install --locked --git https://github.com/cpaikr/docdif docdif-cli
```

or, in a checkout, `cargo build --release`, which writes
`target/release/docdif` (`docdif.exe` on Windows).

## Updating

docdif changes itself only when `docdif upgrade` is run; run that only when
the user asks for the update, since it replaces the executable.

`docdif version` says how docdif was installed, in `result.installation`:

- `release_archive`: run `docdif upgrade`. It downloads the latest archive,
  verifies its SHA-256 and the new executable's version, and replaces the
  executable in place, wherever it was put and whatever it is called. Only
  the executable is replaced, not documents extracted beside it.
  `docdif upgrade --check` only reports what it would do.
- `source`: run `cargo install --locked --force --git
  https://github.com/cpaikr/docdif --tag v<version> docdif-cli`.
  `docdif upgrade` refuses with `unmanaged_installation`.

`result.status` of an upgrade is `upgraded`, `up_to_date`, or `ahead` (this
docdif is newer than the latest release); with the check alone also
`update_available` or `incomplete_distribution`.

When an upgrade fails, `error.message` says whether the installation was
left as it was. `release_unavailable` is usually the connection, and
`upgrade_in_progress` another upgrade in the same folder. `upgrade_failed`
in a folder the user may not write to (such as one under Program Files)
needs a terminal that may, or docdif moved to another folder; when another
program, such as an antivirus, held the file, run it again.
`upgrade_recovery_required` names the one rename that restores docdif. When
an upgrade was killed and the executable is missing, rename the
`.docdif-old-<pid>.exe` in its folder to the name it had (`docdif.exe`,
unless the user renamed it). Otherwise leave that file alone: the next
upgrade removes it.

`docdif version --check` asks GitHub for the latest release and reports on
it in `result.releaseCheck`:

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

## Network use

docdif reads and compares documents without the network. It uses it only to
check for a newer release and, when asked, to install it, and nothing about
a document, its name, or the result is sent or cached.

- **When.** `docdif version --check` asks every time. A `docdif compare BASE
  OTHER` that prints JSON asks when its last answer is a day old, or an hour
  after a failed request, and adds an `update_available` advisory when there
  is a newer release. `docdif upgrade` asks each time it is run, and
  downloads the archive when it is newer. No other command uses the network.
- **What is contacted.** `github.com`, and the host it redirects release
  files to (under `githubusercontent.com`), over HTTPS. The request carries
  docdif's version as its User-Agent; like any request, it shows the sender's
  network address. The certificate is checked by the operating system, and
  Windows may ask the certificate's issuer whether it was revoked.
- **Through a proxy** when `ALL_PROXY`, `HTTPS_PROXY`, or `HTTP_PROXY` (or
  their lower-case forms) names one; `NO_PROXY` exempts hosts. Windows' own
  proxy setting is not read.
- **Limits.** A check adds at most 1.5 seconds to a command. An upgrade
  waits up to 15 seconds for the release and 5 minutes for its archive.
- **Cache.** What it learned of the latest release, in
  `%LOCALAPPDATA%\docdif\cache` (Windows), `~/Library/Caches/docdif`
  (macOS), or `$XDG_CACHE_HOME/docdif` or `~/.cache/docdif` (elsewhere);
  `DOCDIF_CACHE_DIR` moves it.
- **Off.** `DOCDIF_NO_UPDATE_CHECK=1` turns every check off, but not
  `docdif upgrade`, which runs only when asked.

## After installing

Run `docdif version`, then resume the task. A comparison that fails with
an `error.code` is not an installation problem; read its `hint`.
