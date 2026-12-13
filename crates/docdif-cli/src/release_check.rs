//! Cached, advisory comparison of the running docdif with its latest GitHub
//! release.
//!
//! Ported from pptdif at `716fa69`, whose own came from darty v0.6.3. What
//! differs: docdif has no `upgrade`, so the request is made here rather
//! than in a shared `http` module, and an advisory names the release page
//! or the cargo command. A check never installs anything and never changes
//! command success or the primary result. Nothing about the compared
//! documents is in the request or the cache. Release evidence is cached;
//! the comparison is recomputed from the running version on every check, so
//! a replaced executable is compared correctly at once.

use std::{
    fmt,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const CURRENT_VERSION: &str = crate::VERSION;

/// The release archive target of this build: the Rust target triple the
/// release workflow builds (`TARGET` in `.github/workflows/release.yml`).
/// Other platforms have no archive and update from source.
pub const TARGET: Option<&str> = if cfg!(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")) {
    Some("x86_64-pc-windows-msvc")
} else {
    None
};

const RELEASE_ORIGIN: &str = "https://github.com";
const REPOSITORY: &str = "https://github.com/cpaikr/docdif";
// GitHub's documented latest-release asset link. It is served by github.com
// and the release asset host, not the REST API, so the unauthenticated API
// limit (60 requests an hour per address) does not apply. GitHub's latest
// release is never a draft or a prerelease.
const LATEST_MANIFEST_PATH: &str = "/cpaikr/docdif/releases/latest/download/release-manifest.json";
const RELEASE_PAGE_PREFIX: &str = "https://github.com/cpaikr/docdif/releases/tag/";
/// Replaces the release origin in debug builds only, so tests can serve
/// release data locally; release builds always ask GitHub over HTTPS.
const ORIGIN_OVERRIDE: &str = "DOCDIF_RELEASE_ORIGIN";
const OPT_OUT: &str = "DOCDIF_NO_UPDATE_CHECK";
const CACHE_OVERRIDE: &str = "DOCDIF_CACHE_DIR";
const CACHE_FILE: &str = "release-check-v1.json";
// Agents may run docdif many times an hour; a daily interval keeps release
// traffic negligible even when many processes share one address.
const REFRESH_INTERVAL_SECONDS: u64 = 24 * 60 * 60;
const RETRY_COOLDOWN_SECONDS: u64 = 60 * 60;
// How long another process's attempt may still be running: the budget below,
// with room for a slow start. Until then its result is not missing, only
// not in yet.
const ATTEMPT_SECONDS: u64 = 5;
// One budget for connecting, redirecting, and reading the manifest. A
// comparison takes well under a second, so this is the most a check can add.
const REFRESH_BUDGET: Duration = Duration::from_millis(1_500);
const MAX_MANIFEST_BYTES: u64 = 64 << 10;
// docdif writes well under 1 KiB; anything larger is not its cache.
const MAX_CACHE_BYTES: u64 = 64 << 10;

/// A plain `MAJOR.MINOR.PATCH` release version. Prerelease and build
/// identities are deliberately unrepresentable: they are not stable releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut component = || {
            parts
                .next()
                .filter(|part| {
                    !part.is_empty()
                        && part.bytes().all(|byte| byte.is_ascii_digit())
                        && (part.len() == 1 || !part.starts_with('0'))
                })
                .and_then(|part| part.parse().ok())
        };
        let version = Self { major: component()?, minor: component()?, patch: component()? };
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl TryFrom<String> for Version {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or_else(|| format!("invalid release version {value:?}"))
    }
}

impl From<Version> for String {
    fn from(value: Version) -> Self {
        value.to_string()
    }
}

/// Whole seconds since the Unix epoch, written as RFC 3339 UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Timestamp(u64);

impl Timestamp {
    fn now() -> Self {
        Self(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs()))
    }
}

impl TryFrom<String> for Timestamp {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        humantime::parse_rfc3339(&value)
            .ok()
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|since| Self(since.as_secs()))
            .ok_or_else(|| format!("invalid timestamp {value:?}"))
    }
}

impl From<Timestamp> for String {
    fn from(value: Timestamp) -> Self {
        humantime::format_rfc3339_seconds(SystemTime::UNIX_EPOCH + Duration::from_secs(value.0)).to_string()
    }
}

/// The fields docdif needs from a release's `release-manifest.json`.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    tag: String,
    targets: Vec<ManifestTarget>,
}

#[derive(Debug, Deserialize)]
struct ManifestTarget {
    target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Distribution {
    /// The release has this build's archive, or this platform builds from
    /// source, which every tagged release supports.
    Complete,
    /// The release lacks the archive this platform installs from.
    IncompleteDistribution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Comparison {
    Newer,
    Equal,
    Ahead,
    NoStableRelease,
    Uncomparable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Freshness {
    Fresh,
    Stale,
    Unavailable,
}

/// The latest stable release observed at `observed_at`, assessed for this
/// target; `latest` is `None` when no published release has a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    observed_at: Timestamp,
    latest: Option<LatestRelease>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatestRelease {
    version: Version,
    url: String,
    distribution: Distribution,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheRecord {
    target: Option<String>,
    /// The release origin a debug build was pointed at, absent for GitHub:
    /// a test origin's evidence must not answer for the real one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    evidence: Option<Evidence>,
    last_failure_at: Option<Timestamp>,
}

/// The release report shared by `docdif version --check` and incidental
/// advisories.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseCheck {
    current_version: &'static str,
    target: Option<&'static str>,
    comparison: Option<Comparison>,
    latest_version: Option<Version>,
    release_url: Option<String>,
    distribution: Option<Distribution>,
    freshness: Freshness,
    observed_at: Option<Timestamp>,
    age_seconds: Option<u64>,
    last_refresh_failed_at: Option<Timestamp>,
    problems: Vec<String>,
    /// Another process began asking GitHub seconds ago, so what is missing
    /// here may be about to arrive.
    #[serde(skip)]
    attempt_under_way: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Incidental,
    Explicit,
}

struct Settings {
    disabled: Option<String>,
    manifest_url: String,
    /// False only for a debug build's local test origin.
    https_only: bool,
    /// That test origin, recorded with the evidence it produced.
    origin: Option<String>,
    cache_directory: Result<PathBuf, String>,
}

impl Settings {
    fn from_environment() -> Self {
        let opted_out = std::env::var_os(OPT_OUT).is_some_and(|value| !value.is_empty() && value != "0");
        let origin = origin_override();
        Self {
            disabled: opted_out.then(|| format!("Release checks are disabled by {OPT_OUT}.")),
            https_only: origin.is_none(),
            manifest_url: format!("{}{LATEST_MANIFEST_PATH}", origin.as_deref().unwrap_or(RELEASE_ORIGIN)),
            origin,
            cache_directory: cache_directory(),
        }
    }
}

/// A debug build's local release origin, which replaces github.com and
/// may be plain HTTP; always `None` in release builds.
fn origin_override() -> Option<String> {
    std::env::var(ORIGIN_OVERRIDE)
        .ok()
        .filter(|origin| cfg!(debug_assertions) && !origin.is_empty())
        .map(|origin| origin.trim_end_matches('/').to_owned())
}

fn cache_directory() -> Result<PathBuf, String> {
    if let Some(directory) = std::env::var_os(CACHE_OVERRIDE).filter(|value| !value.is_empty()) {
        let directory = PathBuf::from(directory);
        return if directory.is_absolute() {
            Ok(directory)
        } else {
            Err(format!("{CACHE_OVERRIDE} must be an absolute directory path."))
        };
    }
    default_cache_directory().ok_or_else(|| format!("No user cache directory is available; set {CACHE_OVERRIDE}."))
}

fn default_cache_directory() -> Option<PathBuf> {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    if cfg!(windows) {
        absolute("LOCALAPPDATA").map(|root| root.join("docdif").join("cache"))
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|root| root.join("Library/Caches/docdif"))
    } else {
        absolute("XDG_CACHE_HOME")
            .map(|root| root.join("docdif"))
            .or_else(|| absolute("HOME").map(|root| root.join(".cache/docdif")))
    }
}

/// The advisory to attach to a successful comparison, if any. `files` are
/// the files the command read or wrote: when one of them is the cache file
/// (a cache directory override pointed at the user's files), the check
/// stays away rather than replace it.
pub fn incidental_advisory(files: &[PathBuf]) -> Option<Value> {
    let settings = Settings::from_environment();
    if settings.disabled.is_some() {
        return None;
    }
    if let Ok(directory) = &settings.cache_directory {
        let cache = directory.join(CACHE_FILE);
        // Comparing identities opens the cache, so only a regular file is
        // compared; `load` reports anything else without opening it.
        let regular = std::fs::metadata(&cache).is_ok_and(|metadata| metadata.is_file());
        if files
            .iter()
            .any(|file| file == &cache || (regular && same_file::is_same_file(file, &cache).unwrap_or(false)))
        {
            return None;
        }
    }
    run_check(&settings, Mode::Incidental, Timestamp::now()).advisory()
}

/// The report for `docdif version --check`, which asks GitHub whatever the
/// cache holds; evidence problems are part of it.
pub fn explicit_check() -> ReleaseCheck {
    run_check(&Settings::from_environment(), Mode::Explicit, Timestamp::now())
}

fn run_check(settings: &Settings, mode: Mode, now: Timestamp) -> ReleaseCheck {
    if let Some(reason) = &settings.disabled {
        return report(None, now, vec![reason.clone()]);
    }
    let mut problems = Vec::new();
    let directory = match &settings.cache_directory {
        Ok(directory) => Some(directory.as_path()),
        Err(problem) => {
            problems.push(problem.clone());
            None
        }
    };
    let mut record = directory
        .map(|directory| {
            load(directory, settings.origin.as_deref()).unwrap_or_else(|problem| {
                problems.push(problem);
                CacheRecord::default()
            })
        })
        .unwrap_or_default();
    if mode == Mode::Explicit || refresh_due(&record, now) {
        // Record the attempt before any network work. It doubles as the
        // failure cooldown if this process dies mid-refresh and proves the
        // cache persists: incidental checks refresh only then, so a missing,
        // unreadable, or unwritable cache cannot turn every comparison into a
        // GitHub request.
        let attempt = CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: settings.origin.clone(),
            evidence: record.evidence.clone(),
            last_failure_at: Some(now),
        };
        let persisted = directory
            .is_some_and(|directory| save(directory, &attempt).map_err(|problem| add(&mut problems, problem)).is_ok());
        if persisted || mode == Mode::Explicit {
            record = attempt;
            refresh(settings, directory.filter(|_| persisted), &mut record, &mut problems, now);
            // The request took time, in which evidence may have become
            // stale or another process may have saved newer evidence.
            return report(Some(&record), now.max(Timestamp::now()), problems);
        }
    }
    let attempted = record.last_failure_at.filter(|attempt| within(*attempt, now, RETRY_COOLDOWN_SECONDS));
    if let (None, Some(attempt)) = (&record.evidence, attempted) {
        problems.push(format!(
            "The last request, at {}, got no usable answer; a comparison asks again an hour after it, and `docdif version --check` at once.",
            String::from(attempt)
        ));
    }
    let mut check = report(Some(&record), now, problems);
    check.attempt_under_way = attempted.is_some_and(|attempt| within(attempt, now, ATTEMPT_SECONDS));
    check
}

fn refresh(
    settings: &Settings,
    directory: Option<&Path>,
    record: &mut CacheRecord,
    problems: &mut Vec<String>,
    now: Timestamp,
) {
    match fetch_within_budget(settings, now) {
        Ok(evidence) => {
            record.evidence = Some(evidence);
            record.last_failure_at = None;
        }
        Err(problem) => {
            problems.push(problem);
            // A concurrent process may have saved fresh evidence since this
            // one loaded the cache; keep it rather than overwrite it. It was
            // observed after `now`, so judge it as of the time it was read.
            if let Some(directory) = directory
                && let Ok(current) = load(directory, settings.origin.as_deref())
            {
                let read_at = now.max(Timestamp::now());
                if current
                    .evidence
                    .as_ref()
                    .is_some_and(|evidence| within(evidence.observed_at, read_at, REFRESH_INTERVAL_SECONDS))
                {
                    *record = current;
                    return;
                }
            }
            // Otherwise the attempt already recorded `now` as the last failure.
        }
    }
    if let Some(directory) = directory
        && let Err(problem) = save(directory, record)
    {
        add(problems, problem);
    }
}

/// Adds a problem not already there: reading and writing the cache can fail
/// for the same reason.
fn add(problems: &mut Vec<String>, problem: String) {
    if !problems.contains(&problem) {
        problems.push(problem);
    }
}

fn refresh_due(record: &CacheRecord, now: Timestamp) -> bool {
    let evidence_fresh =
        record.evidence.as_ref().is_some_and(|evidence| within(evidence.observed_at, now, REFRESH_INTERVAL_SECONDS));
    let cooling_down = record.last_failure_at.is_some_and(|failure| within(failure, now, RETRY_COOLDOWN_SECONDS));
    !evidence_fresh && !cooling_down
}

// A timestamp in the future is not trusted; it would otherwise suppress
// refreshes.
fn within(then: Timestamp, now: Timestamp, seconds: u64) -> bool {
    then <= now && now.0 - then.0 < seconds
}

fn report(record: Option<&CacheRecord>, now: Timestamp, problems: Vec<String>) -> ReleaseCheck {
    let evidence = record.and_then(|record| record.evidence.as_ref());
    let latest = evidence.and_then(|evidence| evidence.latest.as_ref());
    let freshness = match evidence {
        None => Freshness::Unavailable,
        Some(evidence) if within(evidence.observed_at, now, REFRESH_INTERVAL_SECONDS) => Freshness::Fresh,
        Some(_) => Freshness::Stale,
    };
    let comparison = match Version::parse(CURRENT_VERSION) {
        None => Some(Comparison::Uncomparable),
        Some(current) => evidence.map(|evidence| match &evidence.latest {
            None => Comparison::NoStableRelease,
            Some(latest) => match latest.version.cmp(&current) {
                std::cmp::Ordering::Greater => Comparison::Newer,
                std::cmp::Ordering::Equal => Comparison::Equal,
                std::cmp::Ordering::Less => Comparison::Ahead,
            },
        }),
    };
    ReleaseCheck {
        current_version: CURRENT_VERSION,
        target: TARGET,
        comparison,
        latest_version: latest.map(|latest| latest.version),
        release_url: latest.map(|latest| latest.url.clone()),
        distribution: latest.map(|latest| latest.distribution),
        freshness,
        observed_at: evidence.map(|evidence| evidence.observed_at),
        // A future observation has no meaningful age.
        age_seconds: evidence
            .filter(|evidence| evidence.observed_at <= now)
            .map(|evidence| now.0 - evidence.observed_at.0),
        last_refresh_failed_at: record.and_then(|record| record.last_failure_at),
        problems,
        attempt_under_way: false,
    }
}

/// The command that builds `version` from source.
fn cargo_install(version: Version) -> String {
    format!("cargo install --locked --git {REPOSITORY} --tag v{version} docdif-cli")
}

impl ReleaseCheck {
    /// How to move to the latest release. A build does not know whether it
    /// came from an archive, so a platform that has one is told both ways.
    /// The installation guide owns the details.
    fn update_help(&self, latest: Version) -> String {
        let cargo = cargo_install(latest);
        match (self.target, &self.release_url) {
            (Some(_), Some(page)) => {
                format!(
                    "Download its archive from {page} and replace this executable, or, if built from source, run `{cargo}`."
                )
            }
            _ => format!("Rebuild it from source: `{cargo}`."),
        }
    }

    /// One advisory entry, omitted for fresh equal, ahead, and no-release
    /// results.
    fn advisory(&self) -> Option<Value> {
        let stale_note = match (self.freshness, self.age_seconds) {
            (Freshness::Stale, Some(age)) => {
                format!(" Release evidence is stale: observed {} ago and not refreshed.", describe_age(age))
            }
            (Freshness::Stale, None) => " Release evidence is stale: its observation time is in the future.".to_owned(),
            _ => String::new(),
        };
        let (code, message) = match (self.comparison, self.distribution, self.latest_version) {
            (Some(Comparison::Uncomparable), ..) => (
                "version_uncomparable",
                format!(
                    "Running version {CURRENT_VERSION} is not a plain release version and cannot be compared with published releases."
                ),
            ),
            (Some(Comparison::Newer), Some(Distribution::Complete), Some(latest)) => (
                "update_available",
                format!(
                    "docdif {latest} is available; this is {CURRENT_VERSION}. {}{stale_note}",
                    self.update_help(latest)
                ),
            ),
            (Some(Comparison::Newer), _, Some(latest)) => (
                "update_incomplete_distribution",
                format!(
                    "docdif {latest} is published at {}, but it has no {} archive. Keep {CURRENT_VERSION} until the release is complete, or build it from source: `{}`.{stale_note}",
                    self.release_url.as_deref().unwrap_or_default(),
                    TARGET.unwrap_or("platform"),
                    cargo_install(latest)
                ),
            ),
            _ if self.attempt_under_way && self.freshness != Freshness::Fresh => return None,
            // Evidence problems carry the cause and next step, such as
            // setting DOCDIF_CACHE_DIR.
            _ if self.freshness == Freshness::Stale => {
                ("update_check_stale", self.with_problems(stale_note.trim_start()))
            }
            _ if self.freshness == Freshness::Unavailable => (
                "update_check_unavailable",
                self.with_problems(
                    "No usable release evidence is available; docdif cannot tell whether a newer release exists.",
                ),
            ),
            _ if !self.problems.is_empty() => ("update_check_problem", self.problems.join(" ")),
            _ => return None,
        };
        Some(json!({"code": code, "message": message, "check": self}))
    }

    fn with_problems(&self, message: &str) -> String {
        std::iter::once(message).chain(self.problems.iter().map(String::as_str)).collect::<Vec<_>>().join(" ")
    }
}

fn describe_age(seconds: u64) -> String {
    match seconds {
        ..7_200 => format!("{} minutes", seconds / 60),
        7_200..172_800 => format!("{} hours", seconds / 3_600),
        _ => format!("{} days", seconds / 86_400),
    }
}

/// Fetches on a helper thread and waits at most the refresh budget. A
/// blocking DNS lookup cannot be cancelled, so a fetch past the budget is
/// abandoned; the process exits after writing its document regardless.
fn fetch_within_budget(settings: &Settings, now: Timestamp) -> Result<Evidence, String> {
    let (sender, receiver) = mpsc::channel();
    let (url, https_only) = (settings.manifest_url.clone(), settings.https_only);
    std::thread::Builder::new()
        .name("release-check".to_owned())
        .spawn(move || {
            let _ = sender.send(fetch_evidence(&url, https_only, now));
        })
        .map_err(|_| "Could not start the release refresh.".to_owned())?;
    receiver.recv_timeout(REFRESH_BUDGET).unwrap_or_else(|error| {
        Err(match error {
            mpsc::RecvTimeoutError::Timeout => {
                format!("Release refresh exceeded its {} ms budget.", REFRESH_BUDGET.as_millis())
            }
            mpsc::RecvTimeoutError::Disconnected => "The release refresh stopped unexpectedly.".to_owned(),
        })
    })
}

fn fetch_evidence(url: &str, https_only: bool, now: Timestamp) -> Result<Evidence, String> {
    // GitHub answers 404 when no published release provides a manifest.
    let Some(body) = fetch_manifest(url, https_only)? else {
        return Ok(Evidence { observed_at: now, latest: None });
    };
    let manifest: Manifest = serde_json::from_slice(&body)
        .map_err(|_| "The latest release manifest is not valid release-manifest JSON.".to_owned())?;
    Ok(Evidence { observed_at: now, latest: Some(assess_release(&manifest, TARGET)?) })
}

/// GETs the manifest, following GitHub's redirect to its asset host;
/// `None` when it answers 404. The request says nothing but docdif's
/// version. Only a debug build's local test origin passes
/// `https_only: false`, and it is asked directly: through a proxy the
/// request would leave the machine.
fn fetch_manifest(url: &str, https_only: bool) -> Result<Option<Vec<u8>>, String> {
    let tls = ureq::tls::TlsConfig::builder()
        // The operating system's trust store, so TLS-inspecting proxies
        // trusted there work too.
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::config_builder()
        .proxy(if https_only { ureq::Proxy::try_from_env() } else { None })
        .user_agent(concat!("docdif/", env!("CARGO_PKG_VERSION")))
        // Never follow a redirect off TLS.
        .https_only(https_only)
        .http_status_as_error(false)
        .timeout_global(Some(REFRESH_BUDGET))
        .tls_config(tls)
        .build()
        .new_agent();
    let mut response = agent.get(url).call().map_err(|_| "The release manifest request failed.".to_owned())?;
    match response.status().as_u16() {
        404 => Ok(None),
        200..=299 => {
            let body = response.body_mut().with_config().limit(MAX_MANIFEST_BYTES).read_to_vec();
            body.map(Some).map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(_) => {
                    format!("The release manifest exceeds {MAX_MANIFEST_BYTES} bytes.")
                }
                _ => "The release manifest response was interrupted.".to_owned(),
            })
        }
        status => Err(format!("The release manifest request returned HTTP {status}.")),
    }
}

/// The release a manifest describes, assessed for `target`.
///
/// The release workflow uploads every asset to a draft before publishing it,
/// so a published manifest implies the archives it lists exist; a missing
/// target entry is what remains incomplete.
fn assess_release(manifest: &Manifest, target: Option<&str>) -> Result<LatestRelease, String> {
    let version = Version::parse(&manifest.version)
        .filter(|version| manifest.tag == format!("v{version}"))
        .ok_or_else(|| "The latest release manifest does not name a stable v<version> release.".to_owned())?;
    let complete = target.is_none_or(|target| manifest.targets.iter().any(|entry| entry.target == target));
    Ok(LatestRelease {
        version,
        url: format!("{RELEASE_PAGE_PREFIX}{}", manifest.tag),
        distribution: if complete { Distribution::Complete } else { Distribution::IncompleteDistribution },
    })
}

/// Unreadable or corrupt cache is reported and treated as absent.
fn load(directory: &Path, origin: Option<&str>) -> Result<CacheRecord, String> {
    let path = directory.join(CACHE_FILE);
    require_regular(&path)?;
    let mut bytes = Vec::new();
    match std::fs::File::open(&path).and_then(|file| file.take(MAX_CACHE_BYTES + 1).read_to_end(&mut bytes)) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(CacheRecord::default()),
        Err(_) => return Err(format!("Could not read the release check cache {}.", path.display())),
    }
    let record = if bytes.len() as u64 > MAX_CACHE_BYTES { None } else { serde_json::from_slice(&bytes).ok() };
    let record: CacheRecord = record
        .ok_or_else(|| format!("Ignored a corrupt release check cache {}; it will be replaced.", path.display()))?;
    // Evidence assessed for another target or origin says nothing about this
    // one.
    Ok(if record.target.as_deref() == TARGET && record.origin.as_deref() == origin {
        record
    } else {
        CacheRecord::default()
    })
}

/// Atomic replace: concurrent processes may refresh redundantly but never
/// read a partial file. The temporary file's name is always a new one, so
/// nothing else in the directory is overwritten.
fn save(directory: &Path, record: &CacheRecord) -> Result<(), String> {
    let path = directory.join(CACHE_FILE);
    require_regular(&path)?;
    let bytes = serde_json::to_vec(record).expect("cache record serializes");
    let replace = || {
        std::fs::create_dir_all(directory)?;
        let mut temporary = tempfile::Builder::new().prefix(".docdif-").tempfile_in(directory)?;
        temporary.write_all(&bytes)?;
        // Not `persist`: on Windows it fails while another process has the
        // cache open, which a rename does not.
        let temporary = temporary.into_temp_path();
        std::fs::rename(&temporary, &path)
    };
    replace().map_err(|_: std::io::Error| format!("Could not write the release check cache {}.", path.display()))
}

/// Refuses a cache entry docdif did not make: opening a named pipe would
/// block, and saving would replace it. A missing entry is fine.
fn require_regular(path: &Path) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => {
            Err(format!("Ignored the release check cache {}: it is not a regular file.", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str, tag: &str, target: &str) -> Manifest {
        Manifest {
            version: version.to_owned(),
            tag: tag.to_owned(),
            targets: vec![ManifestTarget { target: target.to_owned() }],
        }
    }

    fn time(text: &str) -> Timestamp {
        Timestamp::try_from(text.to_owned()).unwrap()
    }

    fn evidence(observed_at: &str, version: Option<&str>) -> Evidence {
        Evidence {
            observed_at: time(observed_at),
            latest: version.map(|version| LatestRelease {
                version: Version::parse(version).unwrap(),
                url: format!("{RELEASE_PAGE_PREFIX}v{version}"),
                distribution: Distribution::Complete,
            }),
        }
    }

    fn temporary_directory(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("docdif-release-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory
    }

    fn settings(cache_directory: Result<PathBuf, String>) -> Settings {
        Settings {
            disabled: None,
            // Nothing listens on port 9 (discard): the request fails, at once
            // or, where Windows retries a refused connection, at the budget.
            manifest_url: "http://127.0.0.1:9/unreachable".to_owned(),
            https_only: false,
            origin: None,
            cache_directory,
        }
    }

    #[test]
    fn versions_order_numerically_and_reject_non_release_identities() {
        let parse = |text| Version::parse(text).unwrap();
        assert!(parse("0.10.0") > parse("0.9.9"));
        assert!(parse("1.0.0") > parse("0.99.99"));
        assert_eq!(parse("0.0.1").to_string(), "0.0.1");
        for invalid in ["", "1.2", "1.2.3.4", "01.2.3", "1.2.3-rc.1", "1.2.3+build", "v1.2.3", "1..3"] {
            assert_eq!(Version::parse(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn timestamps_round_trip_as_rfc3339() {
        let stamp = time("2026-09-30T12:34:56Z");
        assert_eq!(String::from(stamp), "2026-09-30T12:34:56Z");
        assert!(Timestamp::try_from("yesterday".to_owned()).is_err());
    }

    #[test]
    fn manifest_must_name_a_stable_release_with_a_matching_tag() {
        let target = Some("x86_64-pc-windows-msvc");
        let release = assess_release(&manifest("1.0.0", "v1.0.0", "x86_64-pc-windows-msvc"), target).unwrap();
        assert_eq!(release.version.to_string(), "1.0.0");
        assert_eq!(release.url, "https://github.com/cpaikr/docdif/releases/tag/v1.0.0");
        for (version, tag) in
            [("1.0.0", "v0.9.0"), ("1.0.0", "1.0.0"), ("1.0.0-rc.1", "v1.0.0-rc.1"), ("latest", "vlatest")]
        {
            assert!(
                assess_release(&manifest(version, tag, "x86_64-pc-windows-msvc"), target).is_err(),
                "{version} {tag}"
            );
        }
    }

    #[test]
    fn distribution_requires_this_targets_archive_and_source_builds_need_none() {
        let listed = manifest("1.0.0", "v1.0.0", "x86_64-pc-windows-msvc");
        let distribution = |target| assess_release(&listed, target).unwrap().distribution;
        assert_eq!(distribution(Some("x86_64-pc-windows-msvc")), Distribution::Complete);
        assert_eq!(distribution(Some("aarch64-apple-darwin")), Distribution::IncompleteDistribution);
        assert_eq!(distribution(None), Distribution::Complete, "a source build updates from the tag");
    }

    #[test]
    fn the_workflows_manifest_shape_parses() {
        let published = r#"{"version":"0.0.1","tag":"v0.0.1","sourceRevision":"0123abc",
            "targets":[{"target":"x86_64-pc-windows-msvc","archive":"docdif-v0.0.1-x86_64-pc-windows-msvc.zip","sha256":"00"}]}"#;
        let manifest: Manifest = serde_json::from_str(published).unwrap();
        let release = assess_release(&manifest, Some("x86_64-pc-windows-msvc")).unwrap();
        assert_eq!(release.distribution, Distribution::Complete);
    }

    #[test]
    fn the_archive_target_is_the_one_the_release_workflow_builds() {
        let workflow = include_str!("../../../.github/workflows/release.yml");
        assert!(workflow.contains("TARGET: x86_64-pc-windows-msvc"), "update TARGET with the release workflow");
        assert!(workflow.contains("release-manifest.json"));
    }

    #[test]
    fn freshness_and_comparison_are_reported_separately() {
        let now = time("2026-09-30T12:00:00Z");
        let current = Version::parse(CURRENT_VERSION).unwrap();
        let newer = Version { major: current.major + 1, ..current }.to_string();
        let older = Version { major: 0, minor: 0, patch: 0 }.to_string();
        let record =
            |evidence| CacheRecord { target: TARGET.map(str::to_owned), origin: None, evidence, last_failure_at: None };
        let check = |evidence, problems| report(Some(&record(evidence)), now, problems);

        let fresh_equal = check(Some(evidence("2026-09-30T00:00:00Z", Some(CURRENT_VERSION))), vec![]);
        assert_eq!((fresh_equal.comparison, fresh_equal.freshness), (Some(Comparison::Equal), Freshness::Fresh));
        assert_eq!(fresh_equal.age_seconds, Some(43_200));
        assert!(fresh_equal.advisory().is_none());

        let ahead = check(Some(evidence("2026-09-30T00:00:00Z", Some(&older))), vec![]);
        assert_eq!(ahead.comparison, Some(Comparison::Ahead));
        assert!(ahead.advisory().is_none());

        let none = check(Some(evidence("2026-09-30T00:00:00Z", None)), vec![]);
        assert_eq!(none.comparison, Some(Comparison::NoStableRelease));
        assert!(none.advisory().is_none());

        let stale = check(Some(evidence("2026-09-28T00:00:00Z", Some(CURRENT_VERSION))), vec![]);
        assert_eq!((stale.comparison, stale.freshness), (Some(Comparison::Equal), Freshness::Stale));
        assert_eq!(stale.advisory().unwrap()["code"], "update_check_stale");

        let stale_update = check(Some(evidence("2026-09-28T00:00:00Z", Some(&newer))), vec![]);
        let advisory = stale_update.advisory().unwrap();
        assert_eq!(advisory["code"], "update_available");
        let message = advisory["message"].as_str().unwrap();
        assert!(message.contains("stale") && message.contains(&format!("--tag v{newer}")), "{message}");

        let unavailable = check(None, vec![]);
        assert_eq!((unavailable.comparison, unavailable.freshness), (None, Freshness::Unavailable));
        assert_eq!(unavailable.advisory().unwrap()["code"], "update_check_unavailable");

        let problem =
            check(Some(evidence("2026-09-30T00:00:00Z", Some(CURRENT_VERSION))), vec!["cache problem".to_owned()]);
        assert_eq!(problem.advisory().unwrap()["code"], "update_check_problem");
    }

    #[test]
    fn refresh_waits_for_the_interval_and_the_failure_cooldown() {
        let now = time("2026-09-30T12:00:00Z");
        let record = |observed: Option<&str>, failed: Option<&str>| CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: None,
            evidence: observed.map(|observed| evidence(observed, None)),
            last_failure_at: failed.map(time),
        };
        assert!(refresh_due(&record(None, None), now));
        assert!(!refresh_due(&record(Some("2026-09-29T12:00:01Z"), None), now));
        assert!(refresh_due(&record(Some("2026-09-29T12:00:00Z"), None), now));
        assert!(!refresh_due(&record(None, Some("2026-09-30T11:00:01Z")), now));
        assert!(refresh_due(&record(None, Some("2026-09-30T11:00:00Z")), now));
        // Future timestamps are distrusted rather than suppressing refresh forever.
        assert!(refresh_due(&record(Some("2026-10-30T00:00:00Z"), None), now));
        assert!(refresh_due(&record(None, Some("2026-10-30T00:00:00Z")), now));
    }

    #[test]
    fn corrupt_cache_is_an_inspection_problem_and_saves_round_trip() {
        let directory = temporary_directory("cache");
        assert_eq!(load(&directory, None), Ok(CacheRecord::default()));
        let record = CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: None,
            evidence: Some(evidence("2026-09-30T00:00:00Z", Some("1.2.3"))),
            last_failure_at: Some(time("2026-09-30T01:00:00Z")),
        };
        // A refresh saves its attempt first, then replaces it with evidence.
        save(&directory, &CacheRecord::default()).unwrap();
        save(&directory, &record).unwrap();
        assert_eq!(load(&directory, None), Ok(record));
        std::fs::write(directory.join(CACHE_FILE), b"{\"evidence\":").unwrap();
        assert!(load(&directory, None).unwrap_err().contains("corrupt"));
        std::fs::write(directory.join(CACHE_FILE), br#"{"target":"other","evidence":null,"lastFailureAt":null}"#)
            .unwrap();
        assert_eq!(load(&directory, None), Ok(CacheRecord::default()));
        // Evidence from a test origin does not answer for GitHub, or the
        // reverse.
        let tested = || CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: Some("http://127.0.0.1:1".to_owned()),
            evidence: Some(evidence("2026-09-30T00:00:00Z", Some("1.2.3"))),
            last_failure_at: None,
        };
        save(&directory, &tested()).unwrap();
        assert_eq!(load(&directory, None), Ok(CacheRecord::default()));
        assert_eq!(load(&directory, Some("http://127.0.0.1:1")), Ok(tested()));
        // A file larger than any cache is not read whole, even if it parses.
        let mut padded = serde_json::to_vec(&tested()).unwrap();
        padded.resize(usize::try_from(MAX_CACHE_BYTES).unwrap(), b' ');
        std::fs::write(directory.join(CACHE_FILE), &padded).unwrap();
        assert_eq!(load(&directory, Some("http://127.0.0.1:1")), Ok(tested()));
        padded.push(b' ');
        std::fs::write(directory.join(CACHE_FILE), &padded).unwrap();
        assert!(load(&directory, Some("http://127.0.0.1:1")).unwrap_err().contains("corrupt"));
        // A cache entry that is not a regular file is neither opened nor
        // replaced.
        std::fs::remove_file(directory.join(CACHE_FILE)).unwrap();
        std::fs::create_dir(directory.join(CACHE_FILE)).unwrap();
        assert!(load(&directory, None).unwrap_err().contains("not a regular file"));
        assert!(save(&directory, &tested()).unwrap_err().contains("not a regular file"));
        assert!(directory.join(CACHE_FILE).is_dir());
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn saving_touches_only_the_cache_and_replaces_one_being_read() {
        let directory = temporary_directory("staging");
        std::fs::create_dir_all(&directory).unwrap();
        // The name a process id alone would give the temporary file.
        let theirs = directory.join(format!("{CACHE_FILE}.{}.tmp", std::process::id()));
        std::fs::write(&theirs, "theirs").unwrap();
        save(&directory, &CacheRecord::default()).unwrap();
        // Another process may have the cache open at this moment.
        let reader = std::fs::File::open(directory.join(CACHE_FILE)).unwrap();
        let record = CacheRecord { target: TARGET.map(str::to_owned), ..CacheRecord::default() };
        save(&directory, &record).unwrap();
        drop(reader);
        assert_eq!(load(&directory, None), Ok(record));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2, "no temporary file stays");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn evidence_that_expires_during_the_request_is_reported_stale() {
        let directory = temporary_directory("expiry");
        // The check began 10 seconds ago, when the evidence had 5 left.
        let began = Timestamp(Timestamp::now().0 - 10);
        let observed_at = Timestamp(began.0 - REFRESH_INTERVAL_SECONDS + 5);
        let record = CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: None,
            evidence: Some(Evidence { observed_at, latest: None }),
            last_failure_at: None,
        };
        save(&directory, &record).unwrap();
        let check = run_check(&settings(Ok(directory.clone())), Mode::Explicit, began);
        assert_eq!(check.freshness, Freshness::Stale);
        assert_eq!(check.last_refresh_failed_at, Some(began), "the cooldown still counts from the request");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn disabled_checks_do_no_cache_or_network_work() {
        let directory = temporary_directory("disabled");
        let settings = Settings { disabled: Some(format!("disabled by {OPT_OUT}")), ..settings(Ok(directory.clone())) };
        let check = run_check(&settings, Mode::Explicit, Timestamp::now());
        assert_eq!(check.freshness, Freshness::Unavailable);
        assert_eq!(check.problems.len(), 1);
        assert!(!directory.exists());
    }

    #[test]
    fn incidental_checks_without_a_cache_do_not_refresh() {
        let check = run_check(&settings(Err("no cache".to_owned())), Mode::Incidental, Timestamp::now());
        assert_eq!(check.freshness, Freshness::Unavailable);
        assert_eq!(check.problems, ["no cache"]);
        assert!(check.last_refresh_failed_at.is_none());
    }

    #[test]
    fn evidence_advisories_carry_the_actionable_cause() {
        let problem = format!("No user cache directory is available; set {CACHE_OVERRIDE}.");
        let check = report(None, time("2026-09-30T12:00:00Z"), vec![problem]);
        let advisory = check.advisory().unwrap();
        assert_eq!(advisory["code"], "update_check_unavailable");
        assert!(advisory["message"].as_str().unwrap().ends_with("set DOCDIF_CACHE_DIR."));
    }

    #[test]
    fn failed_refresh_keeps_fresh_evidence_saved_concurrently() {
        let directory = temporary_directory("concurrent");
        let now = Timestamp::now();
        let fresh = CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: None,
            evidence: Some(Evidence { observed_at: now, latest: None }),
            last_failure_at: None,
        };
        save(&directory, &fresh).unwrap();
        // This process loaded the cache before the other one saved evidence.
        let mut attempt =
            CacheRecord { target: TARGET.map(str::to_owned), origin: None, evidence: None, last_failure_at: Some(now) };
        let mut problems = Vec::new();
        refresh(&settings(Ok(directory.clone())), Some(&directory), &mut attempt, &mut problems, now);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(attempt, fresh);
        assert_eq!(load(&directory, None), Ok(fresh));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn incidental_checks_with_an_unwritable_cache_do_not_refresh() {
        let directory = temporary_directory("unwritable");
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("not-a-directory");
        std::fs::write(&file, b"file").unwrap();
        let settings = settings(Ok(file));
        let check = run_check(&settings, Mode::Incidental, Timestamp::now());
        assert!(check.last_refresh_failed_at.is_none(), "{:?}", check.problems);
        assert!(check.problems.iter().all(|problem| problem.contains("cache")), "no request: {:?}", check.problems);
        // The explicit check still refreshes and reports the failure.
        let check = run_check(&settings, Mode::Explicit, Timestamp::now());
        assert!(check.last_refresh_failed_at.is_some());
        assert!(check.problems.iter().any(|problem| problem.contains("request") || problem.contains("budget")));
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
