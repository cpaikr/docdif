//! `docdif upgrade`: replaces a release archive's docdif executable with the
//! latest release.
//!
//! Ported from pptdif at `206b5c0`, whose own came from darty v0.7.0. There
//! is no installer, so the build itself records whether it came from a
//! release archive. The release workflow sets `DOCDIF_ARCHIVE_TARGET` when
//! it builds the archive; a source build lacks it and is updated through
//! cargo instead, so `upgrade` never replaces an executable cargo manages.
//!
//! Trust rests on the release manifest: its SHA-256 for this target must
//! match the downloaded archive, and the new executable must report the
//! manifest's version before it is swapped in. Not in pptdif: the archive
//! need not hold exactly today's files ([`executable_from_archive`]), so a
//! later release can add a document.
//!
//! Every released docdif upgrades with the rules it shipped with. What a
//! later release must keep for them is in PLAN.md, "Upgrade".

use std::{
    env::consts::EXE_SUFFIX,
    fs::{self, File, TryLockError},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    envelope::Failure,
    http::{self, GetError},
    release_check::{self, Version},
};

/// The release archive target this executable was built for: set by the
/// release workflow, absent from source builds.
const ARCHIVE_TARGET: Option<&str> = option_env!("DOCDIF_ARCHIVE_TARGET");
/// Debug builds only: run as a release archive build for this target, so
/// the subprocess tests can upgrade a copied test executable.
const FIXTURE_ARCHIVE_TARGET: &str = "DOCDIF_FIXTURE_ARCHIVE_TARGET";
/// Debug builds only: the version the running executable claims to be.
const FIXTURE_VERSION: &str = "DOCDIF_FIXTURE_VERSION";

/// The executable's name inside every release archive, whatever the
/// installed copy is called.
const ARCHIVE_EXECUTABLE: &str = "docdif.exe";
/// The kinds of file that may stand beside it: documents, which an upgrade
/// can leave out because docdif runs without them.
const DOCUMENT_EXTENSIONS: [&str; 3] = ["md", "txt", "html"];
/// Six today: the directory and five files.
const MAX_ARCHIVE_ENTRIES: usize = 32;
const LOCK_FILE: &str = ".docdif-upgrade.lock";
const STAGED_PREFIX: &str = ".docdif-new-";
const BACKUP_PREFIX: &str = ".docdif-old-";
const MAX_MANIFEST_BYTES: u64 = 64 << 10;
const MAX_ARCHIVE_BYTES: u64 = 64 << 20;
const MAX_EXECUTABLE_BYTES: u64 = 128 << 20;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(300);
// Antivirus checks a new executable before its first run: 2 to 7 seconds
// were observed on Windows 11. Not in pptdif, which allows 10.
const STAGED_VERSION_TIMEOUT: Duration = Duration::from_secs(60);

/// The release archive target of this executable, or `None` for a source
/// build.
pub fn archive_target() -> Option<String> {
    if cfg!(debug_assertions)
        && let Ok(target) = std::env::var(FIXTURE_ARCHIVE_TARGET)
        && !target.is_empty()
    {
        return Some(target);
    }
    ARCHIVE_TARGET.map(str::to_owned)
}

/// How this docdif was installed, as `docdif version` reports it.
pub fn installation() -> &'static str {
    if archive_target().is_some() { "release_archive" } else { "source" }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    UpToDate,
    /// This executable is newer than the latest release.
    Ahead,
    /// `--check` only: an upgrade would install the latest release.
    UpdateAvailable,
    /// `--check` only: the latest release lacks this target's archive.
    IncompleteDistribution,
    Upgraded,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    status: Status,
    /// The version that was running.
    current_version: Version,
    latest_version: Version,
    target: String,
    release_url: String,
    executable: String,
}

fn unmanaged() -> Failure {
    Failure::new(
        "unmanaged_installation",
        "This docdif was built from source, not installed from a release archive, so it cannot replace itself.",
        Some(format!(
            "Update it the way it was built: `cargo install --locked --force --git {} --tag v<version> docdif-cli`, with the version `docdif version --check` reports.",
            release_check::REPOSITORY
        )),
    )
}

fn unchanged(code: &'static str, message: &str) -> Failure {
    Failure::new(code, format!("{message}; the installation was not changed."), None)
}

fn get_failure(what: &str, error: GetError) -> Failure {
    let cause = match error {
        GetError::Request => format!("The {what} request failed"),
        GetError::Status(status) => format!("The {what} request returned HTTP {status}"),
        GetError::TooLarge => format!("The {what} is larger than any docdif release should be"),
        GetError::Interrupted => format!("The {what} download was interrupted"),
    };
    let mut failure = unchanged("release_unavailable", &cause);
    if matches!(error, GetError::Request | GetError::Interrupted) {
        failure.hint = Some("Check the connection to github.com and run docdif upgrade again.".to_owned());
    }
    failure
}

/// The fields `upgrade` needs from `release-manifest.json`.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    tag: String,
    targets: Vec<ManifestTarget>,
}

#[derive(Debug, Deserialize)]
struct ManifestTarget {
    target: String,
    #[serde(default)]
    archive: String,
    #[serde(default)]
    sha256: String,
}

/// The latest release and, when it has one, this target's archive.
#[derive(Debug, PartialEq, Eq)]
struct Release {
    version: Version,
    tag: String,
    archive: Option<Archive>,
}

#[derive(Debug, PartialEq, Eq)]
struct Archive {
    name: String,
    sha256: String,
}

impl Release {
    fn url(&self) -> String {
        format!("{}{}", release_check::RELEASE_PAGE_PREFIX, self.tag)
    }

    /// The directory the release workflow packs the files under.
    fn archive_root(&self, target: &str) -> String {
        format!("docdif-{}-{target}", self.tag)
    }
}

fn parse_release(body: &[u8], target: &str) -> Result<Release, Failure> {
    let invalid = |detail: &str| unchanged("release_invalid", &format!("The latest release manifest {detail}"));
    let manifest: Manifest = serde_json::from_slice(body).map_err(|_| invalid("is not valid release-manifest JSON"))?;
    let version = Version::parse(&manifest.version)
        .filter(|version| manifest.tag == format!("v{version}"))
        .ok_or_else(|| invalid("does not name a stable v<version> release"))?;
    let archive = match manifest.targets.iter().find(|entry| entry.target == target) {
        None => None,
        Some(entry) => {
            // The name becomes part of the download URL, so it must be exactly
            // what the release workflow writes.
            if entry.archive != format!("docdif-{}-{target}.zip", manifest.tag) {
                return Err(invalid(&format!("names an unexpected archive for {target}")));
            }
            if !is_sha256(&entry.sha256) {
                return Err(invalid(&format!("has no SHA-256 for the {target} archive")));
            }
            Some(Archive { name: entry.archive.clone(), sha256: entry.sha256.clone() })
        }
    };
    Ok(Release { version, tag: manifest.tag, archive })
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The executable from a release archive. Beside it, directly under `root`,
/// may stand documents of any name, so a later release can add or drop one
/// and this docdif still upgrades to it. Anything else is refused: a
/// library or a second program would mean the release needs more than the
/// one file an upgrade installs, and a file elsewhere that this is not a
/// docdif release. Only the executable is read or written.
// `7z a` writes a root directory entry and the files, with `/` separators
// (observed in pptdif's v0.0.2 archive). `\` is still accepted in case a
// later 7-Zip writes it.
fn executable_from_archive(archive: &[u8], root: &str) -> Result<Vec<u8>, Failure> {
    let invalid = |detail: &str| unchanged("release_invalid", &format!("The release archive {detail}"));
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|_| invalid("is not a readable zip archive"))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(invalid("holds more files than any docdif release should"));
    }
    let mut executable = None;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|_| invalid("has an unreadable entry"))?;
        let name = entry.name().map_err(|_| invalid("has an entry with an unreadable name"))?.replace('\\', "/");
        if entry.is_dir() && name.trim_end_matches('/') == root {
            continue;
        }
        if !entry.is_file() || entry.is_symlink() {
            return Err(invalid(&format!("holds {name}, which is not a regular file")));
        }
        if entry.size() > MAX_EXECUTABLE_BYTES {
            return Err(invalid(&format!("holds {name}, which is larger than any file of a docdif release should be")));
        }
        // A file directly under the root has no further `/`.
        let file = name.strip_prefix(root).and_then(|rest| rest.strip_prefix('/')).filter(|file| !file.contains('/'));
        let document = |file: &str| {
            file.rsplit_once('.').is_some_and(|(stem, kind)| !stem.is_empty() && DOCUMENT_EXTENSIONS.contains(&kind))
        };
        match file {
            Some(ARCHIVE_EXECUTABLE) if executable.is_none() => {
                // The size above is only what the archive claims.
                let mut bytes = Vec::new();
                entry
                    .take(MAX_EXECUTABLE_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| invalid("holds an executable that cannot be extracted"))?;
                if bytes.len() as u64 > MAX_EXECUTABLE_BYTES {
                    return Err(invalid("holds an executable larger than any docdif release should be"));
                }
                executable = Some(bytes);
            }
            Some(file) if document(file) => {}
            _ => return Err(invalid(&format!("holds an unexpected entry {name}"))),
        }
    }
    executable.ok_or_else(|| invalid(&format!("has no {root}/{ARCHIVE_EXECUTABLE}")))
}

/// The running executable and what it knows about itself.
struct Installation {
    target: String,
    version: Version,
    executable: PathBuf,
    directory: PathBuf,
}

impl Installation {
    fn current() -> Result<Self, Failure> {
        let target = archive_target().ok_or_else(unmanaged)?;
        let version = running_version()?;
        let executable = std::env::current_exe()
            .map_err(|_| unchanged("upgrade_failed", "docdif cannot tell where its own executable is"))?;
        let directory = executable
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| unchanged("upgrade_failed", "docdif cannot tell which directory its executable is in"))?;
        Ok(Self { target, version, executable, directory })
    }

    fn report(&self, status: Status, release: &Release) -> Report {
        Report {
            status,
            current_version: self.version,
            latest_version: release.version,
            target: self.target.clone(),
            release_url: release.url(),
            executable: self.executable.display().to_string(),
        }
    }

    /// Excludes concurrent upgrades in this directory; released when the
    /// file is dropped or the process exits. The lock file itself stays.
    fn lock(&self) -> Result<File, Failure> {
        let file =
            File::options().create(true).truncate(false).write(true).open(self.directory.join(LOCK_FILE)).map_err(
                |_| unchanged("upgrade_failed", "Could not lock the installation directory for the upgrade"),
            )?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => {
                let mut failure =
                    unchanged("upgrade_in_progress", "Another docdif upgrade is running in this directory");
                failure.hint = Some("Wait for it to finish, then run docdif --version.".to_owned());
                Err(failure)
            }
            Err(TryLockError::Error(_)) => {
                Err(unchanged("upgrade_failed", "Could not lock the installation directory for the upgrade"))
            }
        }
    }

    /// Removes what earlier upgrades left behind. Runs under the lock, so no
    /// other upgrade still needs them; an old executable that is still
    /// running cannot be removed on Windows and stays until a later upgrade.
    fn remove_leftovers(&self) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            // A user may be running the old executable itself, to recover.
            if entry.path() == self.executable {
                continue;
            }
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(STAGED_PREFIX) || name.starts_with(BACKUP_PREFIX))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Stages `executable` beside the installed one, confirms it is
    /// `version`, and swaps it in.
    fn replace(&self, executable: &[u8], version: Version) -> Result<(), Failure> {
        let staged = self.directory.join(format!("{STAGED_PREFIX}{}{EXE_SUFFIX}", std::process::id()));
        let result = self.stage(&staged, executable, version).and_then(|()| self.publish(&staged));
        // Publication moves the staged file; anything left is unused.
        let _ = fs::remove_file(&staged);
        result
    }

    fn stage(&self, staged: &Path, executable: &[u8], version: Version) -> Result<(), Failure> {
        write_new(staged, executable)
            .map_err(|_| unchanged("upgrade_failed", "Could not write the new executable beside the installed one"))?;
        // A shell started by a packaged Windows app can redirect writes to
        // private storage that other programs cannot see; refuse to replace
        // an executable they would still find unchanged.
        if fs::canonicalize(staged).ok().as_deref().and_then(Path::parent)
            != fs::canonicalize(&self.directory).ok().as_deref()
        {
            let mut failure = unchanged(
                "upgrade_failed",
                "The new executable was written somewhere other programs cannot see, so they would keep running the old one",
            );
            failure.hint = Some("Run docdif upgrade from an independently started terminal.".to_owned());
            return Err(failure);
        }
        verify_staged_version(staged, version)
    }

    /// Swaps the staged executable in, restoring the installed one on
    /// failure.
    fn publish(&self, staged: &Path) -> Result<(), Failure> {
        let backup = self.directory.join(format!("{BACKUP_PREFIX}{}{EXE_SUFFIX}", std::process::id()));
        set_aside(&self.executable, &backup)
            .map_err(|_| unchanged("upgrade_failed", "Could not move the installed executable aside"))?;
        if fs::rename(staged, &self.executable).is_err() {
            return Err(self.restore(&backup, "Could not move the new executable into place"));
        }
        if sync_directory(&self.directory).is_err() {
            return Err(self.restore(&backup, "Could not make the replacement durable"));
        }
        // Windows cannot delete the running image until this process exits;
        // a later upgrade removes it.
        let _ = fs::remove_file(&backup);
        Ok(())
    }

    fn restore(&self, backup: &Path, cause: &str) -> Failure {
        if fs::rename(backup, &self.executable).is_ok() {
            // Renaming a hard link over another link to the same file
            // succeeds without removing it.
            let _ = fs::remove_file(backup);
            return Failure::new("upgrade_failed", format!("{cause}; the previous executable was restored."), None);
        }
        Failure::new(
            "upgrade_recovery_required",
            format!("{cause}, and the previous executable could not be put back."),
            Some(format!(
                "To recover, rename {} to {}, or download the release archive again.",
                backup.display(),
                self.executable.display()
            )),
        )
    }
}

fn running_version() -> Result<Version, Failure> {
    let claimed = std::env::var(FIXTURE_VERSION).ok().filter(|_| cfg!(debug_assertions));
    let version = claimed.as_deref().unwrap_or(release_check::CURRENT_VERSION);
    Version::parse(version).ok_or_else(|| {
        Failure::new(
            "version_uncomparable",
            format!("Running version {version} is not a plain release version and cannot be compared with releases."),
            None,
        )
    })
}

/// Runs `docdif upgrade`, or with `check`, reports what it would do without
/// downloading the archive.
pub fn run(check: bool) -> Result<Report, Failure> {
    let installation = Installation::current()?;
    // A real upgrade reads the manifest under the lock, so one that waited
    // on another never installs an older release than that one did.
    let _lock = if check { None } else { Some(installation.lock()?) };
    // Leftovers go even when no upgrade follows; `--check` changes nothing.
    if !check {
        installation.remove_leftovers();
    }
    let (origin, https_only) = release_check::release_origin();
    let manifest_url = format!("{origin}{}", release_check::LATEST_MANIFEST_PATH);
    let body = http::get(&manifest_url, https_only, MANIFEST_TIMEOUT, MAX_MANIFEST_BYTES)
        .map_err(|error| get_failure("release manifest", error))?
        .ok_or_else(|| unchanged("release_unavailable", "No published docdif release has a release manifest"))?;
    let release = parse_release(&body, &installation.target)?;
    match release.version.cmp(&installation.version) {
        std::cmp::Ordering::Less => return Ok(installation.report(Status::Ahead, &release)),
        std::cmp::Ordering::Equal => return Ok(installation.report(Status::UpToDate, &release)),
        std::cmp::Ordering::Greater => {}
    }
    let Some(archive) = &release.archive else {
        if check {
            return Ok(installation.report(Status::IncompleteDistribution, &release));
        }
        let mut failure = unchanged(
            "release_incomplete",
            &format!("docdif {} has no {} archive", release.version, installation.target),
        );
        failure.hint = Some(format!("Keep {} until {} is complete.", installation.version, release.url()));
        return Err(failure);
    };
    if check {
        return Ok(installation.report(Status::UpdateAvailable, &release));
    }

    let archive_url = format!("{origin}{}{}/{}", release_check::DOWNLOAD_PATH_PREFIX, release.tag, archive.name);
    let bytes = http::get(&archive_url, https_only, ARCHIVE_TIMEOUT, MAX_ARCHIVE_BYTES)
        .map_err(|error| get_failure("release archive", error))?
        .ok_or_else(|| {
            unchanged("release_invalid", &format!("The release lists {}, but it is missing", archive.name))
        })?;
    if sha256_hex(&bytes) != archive.sha256 {
        return Err(unchanged(
            "verification_failed",
            &format!("The downloaded {} does not match the release's SHA-256", archive.name),
        ));
    }
    let executable = executable_from_archive(&bytes, &release.archive_root(&installation.target))?;
    installation.replace(&executable, release.version)?;
    Ok(installation.report(Status::Upgraded, &release))
}

/// Creates `path` with `bytes`, flushed to disk; removes it on failure.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o755);
    }
    let result = options.open(path).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// Requires the staged executable to print exactly `docdif <version>` for
/// `--version`.
fn verify_staged_version(path: &Path, version: Version) -> Result<(), Failure> {
    let invalid = |detail: &str| unchanged("verification_failed", &format!("The downloaded executable {detail}"));
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| invalid("could not start"))?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.take(256).read_to_end(&mut output);
        output
    });
    let deadline = Instant::now() + STAGED_VERSION_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid("did not report its version in time"));
            }
        }
    };
    let output = reader.join().unwrap_or_default();
    if status.success() && String::from_utf8_lossy(&output).trim_end() == format!("docdif {version}") {
        Ok(())
    } else {
        Err(invalid(&format!("does not report docdif {version}")))
    }
}

/// Keeps the installed executable reachable at `backup` for a rollback.
#[cfg(not(windows))]
fn set_aside(executable: &Path, backup: &Path) -> std::io::Result<()> {
    // A hard link leaves the installed path in place until the rename
    // replaces it atomically.
    fs::hard_link(executable, backup)
}

/// Keeps the installed executable reachable at `backup` for a rollback.
#[cfg(windows)]
fn set_aside(executable: &Path, backup: &Path) -> std::io::Result<()> {
    // Windows cannot overwrite a running image, but it can rename it within
    // its volume.
    fs::rename(executable, backup)
}

/// Makes renames in `directory` durable; Windows has no directory flush.
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(directory)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = "x86_64-pc-windows-msvc";
    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn manifest(version: &str, entry: &serde_json::Value) -> Vec<u8> {
        serde_json::json!({"version": version, "tag": format!("v{version}"), "sourceRevision": "0", "targets": [entry]})
            .to_string()
            .into_bytes()
    }

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, zip::write::SimpleFileOptions::default()).unwrap();
            } else {
                writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                writer.write_all(bytes).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn a_manifest_yields_this_targets_archive_only_when_it_is_exactly_the_workflows() {
        let entry =
            |archive: &str, sha256: &str| serde_json::json!({"target": TARGET, "archive": archive, "sha256": sha256});
        let release =
            parse_release(&manifest("1.2.3", &entry("docdif-v1.2.3-x86_64-pc-windows-msvc.zip", DIGEST)), TARGET)
                .unwrap();
        assert_eq!(release.version, Version::parse("1.2.3").unwrap());
        assert_eq!(
            release.archive,
            Some(Archive { name: "docdif-v1.2.3-x86_64-pc-windows-msvc.zip".to_owned(), sha256: DIGEST.to_owned() })
        );
        assert_eq!(release.url(), "https://github.com/cpaikr/docdif/releases/tag/v1.2.3");

        let other =
            parse_release(&manifest("1.2.3", &entry("docdif-v1.2.3-x86_64-pc-windows-msvc.zip", DIGEST)), "aarch64")
                .unwrap();
        assert_eq!(other.archive, None);

        for (archive, sha256) in [
            ("../docdif-v1.2.3-x86_64-pc-windows-msvc.zip", DIGEST),
            ("docdif-v1.2.2-x86_64-pc-windows-msvc.zip", DIGEST),
            ("docdif-v1.2.3-x86_64-pc-windows-msvc.zip", "0"),
            ("docdif-v1.2.3-x86_64-pc-windows-msvc.zip", &DIGEST.to_uppercase()),
        ] {
            let failure = parse_release(&manifest("1.2.3", &entry(archive, sha256)), TARGET).unwrap_err();
            assert_eq!(failure.code, "release_invalid", "{archive} {sha256}");
        }
        let mismatched = br#"{"version": "1.2.3", "tag": "v1.2.4", "targets": []}"#;
        assert_eq!(parse_release(mismatched, TARGET).unwrap_err().code, "release_invalid");
        assert_eq!(parse_release(b"{", TARGET).unwrap_err().code, "release_invalid");
    }

    /// The files the release workflow packs, as its Package step lists and
    /// checks them.
    fn packed_files() -> Vec<&'static str> {
        include_str!("../../../.github/workflows/release.yml")
            .lines()
            .find_map(|line| line.trim().strip_prefix("files=(")?.strip_suffix(')'))
            .expect("the Package step lists its files")
            .split_whitespace()
            .collect()
    }

    #[test]
    fn the_archive_the_release_workflow_packs_is_accepted() {
        let root = "docdif-v1.2.3-x86_64-pc-windows-msvc";
        let files = packed_files();
        assert!(files.contains(&ARCHIVE_EXECUTABLE) && files.contains(&"THIRD-PARTY-NOTICES.txt"), "{files:?}");
        for separator in ["/", "\\"] {
            let names: Vec<String> = files.iter().map(|file| format!("{root}{separator}{file}")).collect();
            let directory = format!("{root}/");
            let mut entries: Vec<(&str, &[u8])> = vec![(&directory, b"")];
            for (name, file) in names.iter().zip(&files) {
                entries.push((name, if *file == ARCHIVE_EXECUTABLE { b"exe" } else { b"document" }));
            }
            assert_eq!(executable_from_archive(&zip(&entries), root).unwrap(), b"exe", "{separator}");
            assert_eq!(executable_from_archive(&zip(&entries[1..]), root).unwrap(), b"exe", "no directory entry");
        }
    }

    #[test]
    fn an_archive_may_add_or_drop_documents_and_nothing_else() {
        let root = "docdif-v1.2.3-x86_64-pc-windows-msvc";
        let with = |extra: &str| {
            zip(&[(&format!("{root}/docdif.exe"), b"exe"), (&format!("{root}/README.md"), b"readme"), (extra, b"x")])
        };
        for extra in ["CHANGELOG.md", "guide.ko.html", "NOTICE.txt"] {
            assert_eq!(executable_from_archive(&with(&format!("{root}/{extra}")), root).unwrap(), b"exe", "{extra}");
        }
        let alone = zip(&[(&format!("{root}/docdif.exe"), b"exe")]);
        assert_eq!(executable_from_archive(&alone, root).unwrap(), b"exe");

        for extra in [
            format!("{root}/other.dll"),
            format!("{root}/DOCDIF.EXE"),
            format!("{root}/tool.exe"),
            format!("{root}/LICENSE"),
            format!("{root}/.md"),
            format!("{root}/docs/guide.md"),
            format!("{root}/../README.md"),
            format!("{root}/docs/"),
            format!("{root}-other/README.md"),
            "README.md".to_owned(),
            "docdif.exe".to_owned(),
        ] {
            let failure = executable_from_archive(&with(&extra), root).unwrap_err();
            assert_eq!(failure.code, "release_invalid", "{extra}");
        }
    }

    #[test]
    fn an_archive_that_is_not_a_release_is_refused() {
        let root = "docdif-v1.2.3-x86_64-pc-windows-msvc";
        let refused = |archive: &[u8]| {
            let failure = executable_from_archive(archive, root).unwrap_err();
            assert_eq!(failure.code, "release_invalid");
            assert!(failure.message.ends_with("the installation was not changed."), "{}", failure.message);
            failure.message
        };
        assert!(refused(&zip(&[(&format!("{root}/README.md"), b"readme")])).contains("has no"));
        assert!(refused(b"not a zip").contains("not a readable zip"));
        refused(&zip(&[("docdif-v1.2.2-x86_64-pc-windows-msvc/docdif.exe", b"exe")]));

        let names: Vec<String> = (0..=MAX_ARCHIVE_ENTRIES).map(|n| format!("{root}/{n}.md")).collect();
        let many: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), b"".as_slice())).collect();
        assert!(refused(&zip(&many)).contains("more files"));

        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .add_symlink(format!("{root}/docdif.exe"), "README.md", zip::write::SimpleFileOptions::default())
            .unwrap();
        assert!(refused(&writer.finish().unwrap().into_inner()).contains("not a regular file"));
    }

    /// An installation in a new scratch directory, whose executable is not
    /// a real one.
    fn installation() -> (tempfile::TempDir, Installation) {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("docdif.exe");
        fs::write(&executable, "installed").unwrap();
        let version = Version::parse("1.2.2").unwrap();
        let installation =
            Installation { target: TARGET.to_owned(), version, executable, directory: directory.path().to_owned() };
        (directory, installation)
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(directory).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_failed_swap_restores_the_installed_executable() {
        let (directory, installation) = installation();
        // Nothing is staged, so moving it into place fails after the
        // installed executable was set aside.
        let failure = installation.publish(&directory.path().join("missing")).unwrap_err();
        assert_eq!(failure.code, "upgrade_failed");
        assert!(failure.message.ends_with("the previous executable was restored."), "{}", failure.message);
        assert_eq!(fs::read_to_string(&installation.executable).unwrap(), "installed");
        assert_eq!(files(directory.path()), ["docdif.exe"]);

        // When even that fails, the hint names the rename that recovers it.
        let failure = installation.restore(&directory.path().join("gone.exe"), "Cause");
        assert_eq!(failure.code, "upgrade_recovery_required");
        let hint = failure.hint.unwrap();
        assert!(hint.contains("gone.exe") && hint.contains("docdif.exe"), "{hint}");
    }

    #[test]
    fn leftovers_go_but_never_the_running_executable() {
        let (directory, mut installation) = installation();
        for name in [".docdif-old-1.exe", ".docdif-old-2.exe", ".docdif-new-3.exe", ".docdif-notes.txt"] {
            fs::write(directory.path().join(name), "x").unwrap();
        }
        installation.executable = directory.path().join(".docdif-old-2.exe");
        installation.remove_leftovers();
        assert_eq!(files(directory.path()), [".docdif-notes.txt", ".docdif-old-2.exe", "docdif.exe"]);
    }

    #[test]
    fn sha256_is_lowercase_hex_of_the_bytes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(is_sha256(&sha256_hex(b"")));
    }
}
