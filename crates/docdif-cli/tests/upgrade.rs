//! `docdif upgrade` as an external process: a copied test executable,
//! posing as an older release archive build, upgrades itself from a local
//! release origin.
//!
//! The origin and the pose (`DOCDIF_RELEASE_ORIGIN`,
//! `DOCDIF_FIXTURE_ARCHIVE_TARGET`, `DOCDIF_FIXTURE_VERSION`) are honored by
//! debug builds only, so these tests run only in debug builds.
#![cfg(debug_assertions)]

use std::{
    collections::HashMap,
    env::consts::EXE_SUFFIX,
    io::{Cursor, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const TARGET: &str = "x86_64-pc-windows-msvc";
const OLDER: &str = "0.0.0";
const LATEST_MANIFEST_PATH: &str = "/cpaikr/docdif/releases/latest/download/release-manifest.json";

type Routes = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A local release origin and a copied docdif in a scratch directory.
struct Fixture {
    origin: String,
    directory: tempfile::TempDir,
    routes: Routes,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_docdif"), directory.path().join(format!("docdif{EXE_SUFFIX}"))).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let routes = Routes::default();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let server = {
            let (routes, requests, stop) = (routes.clone(), requests.clone(), stop.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            let (routes, requests) = (routes.clone(), requests.clone());
                            thread::spawn(move || serve(socket, &routes, &requests));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => panic!("fixture accept: {error}"),
                    }
                }
            })
        };
        Self { origin, directory, routes, requests, stop, server: Some(server) }
    }

    fn executable(&self) -> PathBuf {
        self.directory.path().join(format!("docdif{EXE_SUFFIX}"))
    }

    /// Publishes `version` with an archive for `target` holding `executable`;
    /// `sha256` replaces the archive's true digest when given.
    fn publish(&self, version: &str, target: Option<&str>, executable: &[u8], sha256: Option<&str>) {
        let tag = format!("v{version}");
        let mut targets = Vec::new();
        let mut routes = self.routes.lock().unwrap();
        if let Some(target) = target {
            let name = format!("docdif-{tag}-{target}");
            let bytes = archive(&name, executable);
            let digest = sha256.map_or_else(|| sha256_hex(&bytes), str::to_owned);
            targets.push(json!({"target": target, "archive": format!("{name}.zip"), "sha256": digest}));
            routes.insert(format!("/cpaikr/docdif/releases/download/{tag}/{name}.zip"), bytes);
        }
        let manifest = json!({"version": version, "tag": tag, "sourceRevision": "0", "targets": targets});
        routes.insert(LATEST_MANIFEST_PATH.to_owned(), manifest.to_string().into_bytes());
    }

    /// Runs the copied docdif posing as `version` of a release archive
    /// build, or as a source build when `version` is `None`.
    fn run(&self, version: Option<&str>, args: &[&str]) -> Output {
        self.run_as(&self.executable(), version, args)
    }

    /// As [`Self::run`], started by the name `executable`.
    fn run_as(&self, executable: &Path, version: Option<&str>, args: &[&str]) -> Output {
        let mut command = Command::new(executable);
        command
            .args(args)
            .current_dir(self.directory.path())
            .env("DOCDIF_RELEASE_ORIGIN", &self.origin)
            .env("DOCDIF_CACHE_DIR", self.directory.path().join("cache"))
            .env("DOCDIF_NO_UPDATE_CHECK", "1")
            // The local origin is asked directly; nothing listens here.
            .env("ALL_PROXY", "http://127.0.0.1:9")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env_remove("DOCDIF_FIXTURE_ARCHIVE_TARGET")
            .env_remove("DOCDIF_FIXTURE_VERSION");
        if let Some(version) = version {
            command.env("DOCDIF_FIXTURE_ARCHIVE_TARGET", TARGET).env("DOCDIF_FIXTURE_VERSION", version);
        }
        // Linux refuses to run a file while another test's child, forked
        // as it was being copied, still holds it open for writing (ETXTBSY);
        // that clears within moments.
        for _ in 0..50 {
            match command.output() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    thread::sleep(Duration::from_millis(100));
                }
                result => return result.unwrap(),
            }
        }
        command.output().unwrap()
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn archive_requests(&self) -> usize {
        self.requests().iter().filter(|path| path.contains("/releases/download/")).count()
    }

    /// The scratch files upgrades leave beside the executable.
    fn leftovers(&self, prefix: &str) -> usize {
        std::fs::read_dir(self.directory.path())
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with(prefix))
            .count()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // A panic here, while a failed test unwinds, would abort the process.
        let _ = self.server.take().unwrap().join();
    }
}

fn serve(mut socket: std::net::TcpStream, routes: &Mutex<HashMap<String, Vec<u8>>>, requests: &Mutex<Vec<String>>) {
    // Windows inherits the listener's nonblocking mode on accepted sockets.
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut request = Vec::new();
    let mut byte = [0];
    while !request.ends_with(b"\r\n\r\n") {
        if socket.read_exact(&mut byte).is_err() {
            return;
        }
        request.push(byte[0]);
    }
    let headers = String::from_utf8(request).unwrap();
    let path = headers.split_whitespace().nth(1).unwrap_or_default().to_owned();
    requests.lock().unwrap().push(path.clone());
    let (status, body) = routes.lock().unwrap().get(&path).map_or((404, Vec::new()), |body| (200, body.clone()));
    let headers = format!(
        "HTTP/1.1 {status} Fixture\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = socket.write_all(headers.as_bytes());
    let _ = socket.write_all(&body);
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, byte| {
        write!(hex, "{byte:02x}").unwrap();
        hex
    })
}

/// A release archive as the release workflow packs it, with a document no
/// release has yet: a later one may add it.
fn archive(root: &str, executable: &[u8]) -> Vec<u8> {
    let workflow = include_str!("../../../.github/workflows/release.yml");
    let files = workflow.lines().find_map(|line| line.trim().strip_prefix("files=(")?.strip_suffix(')')).unwrap();
    let options = zip::write::SimpleFileOptions::default();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.add_directory(format!("{root}/"), options).unwrap();
    for name in files.split_whitespace().chain(["CHANGELOG.md"]) {
        let bytes = if name == "docdif.exe" { executable } else { b"document" };
        writer.start_file(format!("{root}/{name}"), options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The test executable with bytes appended, which still runs and reports
/// this version but is distinguishable from the installed copy.
fn new_executable() -> Vec<u8> {
    let mut bytes = std::fs::read(env!("CARGO_BIN_EXE_docdif")).unwrap();
    bytes.extend_from_slice(b"docdif-upgrade-fixture");
    bytes
}

fn envelope(output: &Output, ok: bool) -> Value {
    assert_eq!(output.status.success(), ok, "{}", String::from_utf8_lossy(&output.stdout));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let value: Value = serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!(value["ok"], ok);
    assert_eq!(value["command"], "upgrade");
    value
}

#[test]
fn upgrade_replaces_the_running_executable_after_verifying_it() {
    let fixture = Fixture::new();
    let installed = std::fs::read(fixture.executable()).unwrap();
    let new = new_executable();
    fixture.publish(CURRENT, Some(TARGET), &new, None);

    let check = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), true);
    assert_eq!(check["result"]["status"], "update_available");
    assert_eq!(check["result"]["currentVersion"], OLDER);
    assert_eq!(check["result"]["latestVersion"], CURRENT);
    assert_eq!(check["result"]["target"], TARGET);
    assert_eq!(fixture.archive_requests(), 0, "--check downloads no archive");
    assert_eq!(std::fs::read(fixture.executable()).unwrap(), installed);

    let upgraded = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
    assert_eq!(upgraded["result"]["releaseUrl"], format!("https://github.com/cpaikr/docdif/releases/tag/v{CURRENT}"));
    assert_eq!(std::fs::read(fixture.executable()).unwrap(), new);
    assert_eq!(fixture.leftovers(".ddnew"), 0);
    // Windows keeps the replaced image until a later upgrade removes it.
    assert!(fixture.leftovers(".docdif-old-") <= 1);

    // The replaced executable runs, and a later upgrade removes leftovers.
    let again = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(again["result"]["status"], "upgraded");
    assert!(fixture.leftovers(".docdif-old-") <= 1);

    let current = envelope(&fixture.run(Some(CURRENT), &["upgrade"]), true);
    assert_eq!(current["result"]["status"], "up_to_date");
    // The replaced image no longer runs, so even an upgrade with nothing to
    // install removes it.
    assert_eq!(fixture.leftovers(".docdif-old-"), 0);
    let ahead = envelope(&fixture.run(Some("999.0.0"), &["upgrade"]), true);
    assert_eq!(ahead["result"]["status"], "ahead");
}

#[test]
fn an_upgrade_started_through_a_link_replaces_the_file_it_leads_to() {
    let fixture = Fixture::new();
    let new = new_executable();
    fixture.publish(CURRENT, Some(TARGET), &new, None);
    let elsewhere = tempfile::tempdir().unwrap();
    let link = elsewhere.path().join(format!("docdif{EXE_SUFFIX}"));
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(fixture.executable(), &link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(fixture.executable(), &link);
    if cfg!(windows) && made.is_err() {
        eprintln!("skipped: this account may not create symbolic links");
        return;
    }
    made.unwrap();
    let upgraded = envelope(&fixture.run_as(&link, Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink(), "the link stays");
    assert_eq!(std::fs::read(fixture.executable()).unwrap(), new);
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 1, "nothing is left beside the link");
}

#[test]
fn a_failed_verification_leaves_the_installation_unchanged() {
    let fixture = Fixture::new();
    let installed = std::fs::read(fixture.executable()).unwrap();

    fixture.publish(CURRENT, Some(TARGET), &new_executable(), Some(&"0".repeat(64)));
    let digest = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
    assert_eq!(digest["error"]["code"], "verification_failed");

    // The archive's executable reports this version, not the release's.
    fixture.publish("999.0.0", Some(TARGET), &new_executable(), None);
    let version = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
    assert_eq!(version["error"]["code"], "verification_failed");
    assert!(version["error"]["message"].as_str().unwrap().contains("999.0.0"));

    // The digest matches, but the file is no program.
    fixture.publish(CURRENT, Some(TARGET), b"not a program", None);
    let program = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
    assert_eq!(program["error"]["code"], "verification_failed");

    assert_eq!(std::fs::read(fixture.executable()).unwrap(), installed);
    assert_eq!(fixture.leftovers(".ddnew") + fixture.leftovers(".docdif-old-"), 0);
}

#[test]
fn a_second_upgrade_in_the_same_directory_is_refused_before_any_request() {
    let fixture = Fixture::new();
    let installed = std::fs::read(fixture.executable()).unwrap();
    fixture.publish(CURRENT, Some(TARGET), &new_executable(), None);
    let lock = std::fs::File::create(fixture.directory.path().join(".docdif-upgrade.lock")).unwrap();
    lock.lock().unwrap();
    let refused = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
    assert_eq!(refused["error"]["code"], "upgrade_in_progress");
    assert!(fixture.requests().is_empty());
    assert_eq!(std::fs::read(fixture.executable()).unwrap(), installed);
    // --check changes nothing, so it needs no lock.
    let check = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), true);
    assert_eq!(check["result"]["status"], "update_available");
    // The lock goes with its holder; the file it left does not block.
    drop(lock);
    let upgraded = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
}

#[test]
fn a_release_without_this_targets_archive_is_reported_and_refused() {
    let fixture = Fixture::new();
    fixture.publish(CURRENT, None, &[], None);
    let check = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), true);
    assert_eq!(check["result"]["status"], "incomplete_distribution");
    let upgrade = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
    assert_eq!(upgrade["error"]["code"], "release_incomplete");
    assert_eq!(fixture.archive_requests(), 0);
}

#[test]
fn a_missing_manifest_is_a_failure() {
    let fixture = Fixture::new();
    let output = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), false);
    assert_eq!(output["error"]["code"], "release_unavailable");
}

#[test]
fn a_source_build_never_replaces_itself_or_asks_github() {
    let fixture = Fixture::new();
    fixture.publish(CURRENT, Some(TARGET), &new_executable(), None);
    for args in [&["upgrade"][..], &["upgrade", "--check"]] {
        let output = envelope(&fixture.run(None, args), false);
        assert_eq!(output["error"]["code"], "unmanaged_installation");
        assert!(output["error"]["hint"].as_str().unwrap().contains("cargo install"));
    }
    assert!(fixture.requests().is_empty());

    let version: Value = serde_json::from_slice(&fixture.run(None, &["version"]).stdout).unwrap();
    assert_eq!(version["result"]["installation"], "source");
    let version: Value = serde_json::from_slice(&fixture.run(Some(OLDER), &["version"]).stdout).unwrap();
    assert_eq!(version["result"]["installation"], "release_archive");
}
