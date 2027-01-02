//! GitHub Releases update checker, verified downloader, and in-place updater.
//!
//! Fetches the latest release metadata from GitHub over HTTPS/TLS 1.2+ (`ureq` + `rustls`),
//! verifies the downloaded package's SHA-256 checksum against the release checksum manifest,
//! stages files strictly inside the OS temporary directory, and applies updates without
//! touching user preferences or application data directories.
//!
//! Traceability:
//! - EI-01.8 (Progress reporting for long-running operations)
//! - EI-04.1, EI-04.3 (HTTPS with TLS 1.2+ via `rustls`)
//! - NFR-04.2 (Strict URL host allowlist, size limits, and path traversal sanitization)
//! - NFR-04.7 (Audited cryptography via `sha2` and `rustls`)
//! - NFR-06.1, NFR-06.5 (Cross-platform Windows/macOS/Linux packages matching CI release artifacts)
//! - NFR-06.4 (Preserves platform-appropriate user config and app data paths)

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// GitHub REST API endpoint for the latest published non-prerelease release.
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/Ravi-Wijerathne/rav_pdf/releases/latest";

/// Human-readable GitHub releases page used as fallback link.
pub const RELEASES_PAGE_URL: &str = "https://github.com/Ravi-Wijerathne/rav_pdf/releases";

/// Strict HTTPS host allowlist for GitHub API calls and release asset redirects (NFR-04.2).
const ALLOWED_GITHUB_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

const MAX_API_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB
const MAX_CHECKSUM_BYTES: u64 = 1024 * 1024; // 1 MiB
const MAX_ASSET_BYTES: u64 = 250 * 1024 * 1024; // 250 MiB
const MAX_REDIRECTS: usize = 5;
const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(60);

/// Returns the running application's version string.
///
/// Official CI release builds inject `RAVPDF_RELEASE_VERSION` from the git tag so the
/// compiled binary matches the installer version even if `Cargo.toml` remains unchanged.
pub fn current_version() -> &'static str {
    option_env!("RAVPDF_RELEASE_VERSION")
        .filter(|v| !v.is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// Preferred Linux native package format matching the host system's package manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxPackageKind {
    Deb,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Rpm,
}

/// Parsed Semantic Version (`major.minor.patch[-prerelease][+build]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<PreReleaseId>,
}

/// Single dot-separated prerelease identifier under SemVer 2.0.0 rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreReleaseId {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PreReleaseId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreReleaseId::Numeric(a), PreReleaseId::Numeric(b)) => a.cmp(b),
            (PreReleaseId::Numeric(_), PreReleaseId::AlphaNum(_)) => Ordering::Less,
            (PreReleaseId::AlphaNum(_), PreReleaseId::Numeric(_)) => Ordering::Greater,
            (PreReleaseId::AlphaNum(a), PreReleaseId::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreReleaseId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.prerelease.cmp(&other.prerelease),
            },
            ord => ord,
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl SemVer {
    /// Parses a version string with an optional leading `v`/`V`, prerelease, and build metadata.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        // Build metadata does not affect precedence (SemVer 2.0.0 section 10).
        let without_build = without_v.split('+').next()?;
        let (core, pre_opt) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next()?.parse::<u64>().ok()?;
        let patch = parts.next()?.parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let mut prerelease = Vec::new();
        if let Some(pre) = pre_opt {
            if pre.is_empty() {
                return None;
            }
            for ident in pre.split('.') {
                if ident.is_empty()
                    || !ident
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                if ident.bytes().all(|b| b.is_ascii_digit()) {
                    let num = ident.parse::<u64>().ok()?;
                    prerelease.push(PreReleaseId::Numeric(num));
                } else {
                    prerelease.push(PreReleaseId::AlphaNum(ident.to_string()));
                }
            }
        }
        Some(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }
}

/// Returns `true` if `candidate` parses cleanly as a strictly newer SemVer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (SemVer::parse(current), SemVer::parse(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Metadata for a release asset matched to the current OS/architecture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

/// Parsed summary of a GitHub release returned by `/releases/latest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub published_at: String,
    pub html_url: String,
    pub asset: Option<UpdateAsset>,
    pub checksums_url: Option<String>,
    pub asset_checksum_url: Option<String>,
}

/// Download artifact verified against its published SHA-256 checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDownload {
    pub path: PathBuf,
    pub asset_name: String,
    pub sha256_hex: String,
    pub size_bytes: u64,
}

/// Result of attempting to apply a verified update package on the current platform.
#[derive(Debug, Clone)]
pub enum UpdateApplyOutcome {
    /// Installer launched detached; app should flush preferences and exit immediately so it can finish and relaunch.
    RestartAndInstall { message: String },
    /// Package or bundle was installed cleanly in place; user can restart to run the new version.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    InstalledNeedsRestart { message: String },
    /// Automatic privileged/bundle replacement was unavailable or cancelled; manual step provided.
    ManualActionRequired {
        message: String,
        command: Option<String>,
        path: PathBuf,
    },
    /// Applying the update failed safely without modifying user data or settings.
    Failed { message: String },
}

/// Current state machine driving the GUI "Check for Updates" dialog.
#[derive(Debug, Clone)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate(ReleaseInfo),
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded: u64,
        total: u64,
    },
    Downloaded {
        info: ReleaseInfo,
        download: VerifiedDownload,
    },
    Applying {
        info: ReleaseInfo,
    },
    InstalledNeedsRestart {
        info: ReleaseInfo,
        message: String,
    },
    ManualActionRequired {
        info: ReleaseInfo,
        message: String,
        command: Option<String>,
        path: PathBuf,
    },
    Error {
        message: String,
        release_url: Option<String>,
    },
}

/// Message emitted from background updater worker threads to the GUI thread.
#[derive(Debug, Clone)]
pub enum UpdateEvent {
    CheckCompleted(Result<UpdateCheckResult, String>),
    DownloadProgress { downloaded: u64, total: u64 },
    DownloadCompleted(Result<VerifiedDownload, String>),
    ApplyCompleted(UpdateApplyOutcome),
}

/// Outcome of checking GitHub's latest release against the running version.
#[derive(Debug, Clone)]
pub enum UpdateCheckResult {
    UpToDate(ReleaseInfo),
    UpdateAvailable(ReleaseInfo),
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Validates that `url` uses HTTPS and points exclusively to an allowed GitHub host (NFR-04.2).
pub fn validate_https_github_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return Err("Invalid URL format.".into());
    }
    let rest = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| "Refusing non-HTTPS update URL.".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("Invalid update URL authority.".into());
    }
    let host = if let Some((h, port)) = authority.rsplit_once(':') {
        if port != "443" {
            return Err(format!("Disallowed port in update URL: {}", port));
        }
        h
    } else {
        authority
    };
    let host_lower = host.to_ascii_lowercase();
    if !ALLOWED_GITHUB_HOSTS.contains(&host_lower.as_str()) {
        return Err(format!("Disallowed update host '{}'.", host_lower));
    }
    Ok(())
}

/// Validates and returns a path-safe release tag segment (NFR-04.2).
pub fn sanitize_tag_for_path(tag: &str) -> Result<String, String> {
    let trimmed = tag.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err("Invalid release tag.".into());
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err("Release tag contains disallowed characters.".into());
    }
    Ok(trimmed.to_string())
}

/// Validates that a release asset filename is a bare single-segment name free of path traversal (NFR-04.2).
pub fn sanitize_filename(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("Invalid asset filename.".into());
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.bytes().any(|b| b.is_ascii_control())
    {
        return Err("Asset filename contains path separators or invalid characters.".into());
    }
    let path = Path::new(trimmed);
    let mut comps = path.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed.to_string()),
        _ => Err("Asset filename is not a single path segment.".into()),
    }
}

/// Parses a `sha256sum`-compatible manifest and extracts the expected lowercase 64-hex digest.
pub fn parse_sha256_manifest(manifest: &str, target_filename: &str) -> Option<String> {
    let target_norm = target_filename.trim().trim_start_matches("./");
    let mut single_hash_fallback: Option<String> = None;
    let mut non_empty_lines = 0usize;

    for line in manifest.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        non_empty_lines += 1;
        let mut parts = line.splitn(2, |c: char| c.is_ascii_whitespace());
        let hash = parts.next()?.trim();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let hash_lower = hash.to_ascii_lowercase();
        match parts.next() {
            Some(rest) => {
                let name = rest.trim().trim_start_matches('*').trim_start_matches("./");
                if name == target_norm {
                    return Some(hash_lower);
                }
            }
            None => {
                single_hash_fallback = Some(hash_lower);
            }
        }
    }

    if non_empty_lines == 1 {
        single_hash_fallback
    } else {
        None
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

/// Formats a byte count into a human-readable MiB / KiB string.
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{} B", bytes)
    }
}

/// Detects whether the current Linux system uses `.deb` or `.rpm` packages.
pub fn detect_linux_package_kind() -> LinuxPackageKind {
    #[cfg(target_os = "linux")]
    {
        if std::process::Command::new("dpkg")
            .args(["-s", "ravpdf"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return LinuxPackageKind::Deb;
        }
        if std::process::Command::new("rpm")
            .args(["-q", "ravpdf"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return LinuxPackageKind::Rpm;
        }
        if command_exists("apt-get") || command_exists("dpkg") {
            return LinuxPackageKind::Deb;
        }
        if command_exists("dnf") || command_exists("rpm") {
            return LinuxPackageKind::Rpm;
        }
    }
    LinuxPackageKind::Deb
}

/// Selects the release installer/package matching `os`, `arch`, and (on Linux) package preference.
///
/// Asset suffixes match `.github/workflows/release.yml` exactly:
/// - Windows x86_64: `*-windows-x86_64-setup.exe`
/// - Windows aarch64: `*-windows-arm64-setup.exe`
/// - Linux x86_64: `*-linux-x86_64.deb` / `*-linux-x86_64.rpm`
/// - macOS x86_64: `*-macos-x86_64.dmg`
/// - macOS aarch64: `*-macos-arm64.dmg`
pub fn select_asset_for_platform(
    assets: &[UpdateAsset],
    os: &str,
    arch: &str,
    linux_pkg_pref: LinuxPackageKind,
) -> Option<UpdateAsset> {
    let candidates: &[&str] = match (os, arch) {
        ("windows", "x86_64") => &["-windows-x86_64-setup.exe"],
        ("windows", "aarch64") => &["-windows-arm64-setup.exe"],
        ("macos", "x86_64") => &["-macos-x86_64.dmg"],
        ("macos", "aarch64") => &["-macos-arm64.dmg"],
        ("linux", "x86_64") => match linux_pkg_pref {
            LinuxPackageKind::Deb => &["-linux-x86_64.deb", "-linux-x86_64.rpm"],
            LinuxPackageKind::Rpm => &["-linux-x86_64.rpm", "-linux-x86_64.deb"],
        },
        _ => return None,
    };

    for suffix in candidates {
        if let Some(asset) = assets.iter().find(|a| a.name.ends_with(suffix)) {
            return Some(asset.clone());
        }
    }
    None
}

/// Root staging directory for update downloads, strictly isolated from user config/data directories.
pub fn updates_staging_root() -> PathBuf {
    std::env::temp_dir().join("ravpdf-updates")
}

/// Per-release staging directory inside `updates_staging_root()`.
pub fn staging_dir_for_tag(tag: &str) -> Result<PathBuf, String> {
    let safe_tag = sanitize_tag_for_path(tag)?;
    Ok(updates_staging_root().join(safe_tag))
}

fn cleanup_other_staged_updates(keep_tag: &str) {
    let root = updates_staging_root();
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy() != keep_tag {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn build_agent(connect_secs: u64, read_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(connect_secs))
        .timeout_read(Duration::from_secs(read_secs))
        .redirects(0)
        .build()
}

fn get_github_with_validated_redirects(
    agent: &ureq::Agent,
    initial_url: &str,
    accept: &str,
    include_api_version: bool,
) -> Result<ureq::Response, String> {
    let user_agent = format!("RavPDF/{}", current_version());
    let mut url = initial_url.to_string();

    for _ in 0..=MAX_REDIRECTS {
        validate_https_github_url(&url)?;
        let mut req = agent
            .get(&url)
            .set("User-Agent", &user_agent)
            .set("Accept", accept);
        if include_api_version && url.starts_with("https://api.github.com/") {
            req = req.set("X-GitHub-Api-Version", "2022-11-28");
        }

        match req.call() {
            Ok(resp) => {
                let status = resp.status();
                if matches!(status, 301 | 302 | 303 | 307 | 308) {
                    let loc = resp
                        .header("location")
                        .ok_or_else(|| "Redirect response missing Location header.".to_string())?;
                    validate_https_github_url(loc)?;
                    url = loc.to_string();
                    continue;
                }
                if (200..300).contains(&status) {
                    return Ok(resp);
                }
                return Err(format!("Unexpected HTTP status {} from GitHub.", status));
            }
            Err(ureq::Error::Status(code, resp)) => {
                if code == 404 {
                    return Err(
                        "No published release was found on GitHub (or the repository is private)."
                            .into(),
                    );
                }
                if code == 403 || code == 429 {
                    let exhausted = resp
                        .header("x-ratelimit-remaining")
                        .is_some_and(|v| v.trim() == "0");
                    if exhausted || code == 429 {
                        return Err(
                            "GitHub API rate limit reached. Please try again in a few minutes."
                                .into(),
                        );
                    }
                    return Err("Access to GitHub release endpoint was denied (HTTP 403).".into());
                }
                return Err(format!("GitHub returned HTTP {}.", code));
            }
            Err(ureq::Error::Transport(t)) => {
                return Err(format!("Network request failed: {}", t));
            }
        }
    }

    Err("Too many redirects while contacting GitHub.".into())
}

fn read_bounded_bytes(
    resp: ureq::Response,
    max_bytes: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let mut reader = resp.into_reader().take(max_bytes + 1);
    reader
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed reading {}: {}", label, e))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!("{} exceeded maximum allowed size.", label));
    }
    Ok(buf)
}

/// Checks GitHub's latest release endpoint over HTTPS and compares it to `current_version()`.
pub fn check_latest_release() -> Result<UpdateCheckResult, String> {
    let agent = build_agent(15, 25);
    let resp = get_github_with_validated_redirects(
        &agent,
        LATEST_RELEASE_API_URL,
        "application/vnd.github+json",
        true,
    )?;
    let body_bytes = read_bounded_bytes(resp, MAX_API_BYTES, "GitHub release metadata")?;
    let release: GitHubRelease = serde_json::from_slice(&body_bytes)
        .map_err(|e| format!("Failed parsing GitHub release JSON: {}", e))?;

    if release.draft || release.prerelease {
        return Err("Latest GitHub release is a draft or prerelease and was skipped.".into());
    }

    let safe_tag = sanitize_tag_for_path(&release.tag_name)?;
    let version = safe_tag
        .strip_prefix('v')
        .or_else(|| safe_tag.strip_prefix('V'))
        .unwrap_or(&safe_tag)
        .to_string();

    let mut matched_assets = Vec::new();
    let mut checksums_url = None;
    for a in release.assets {
        if a.name == "checksums.sha256"
            && validate_https_github_url(&a.browser_download_url).is_ok()
        {
            checksums_url = Some(a.browser_download_url);
            continue;
        }
        if sanitize_filename(&a.name).is_ok()
            && validate_https_github_url(&a.browser_download_url).is_ok()
        {
            matched_assets.push(UpdateAsset {
                name: a.name,
                download_url: a.browser_download_url,
                size: a.size,
            });
        }
    }

    let asset = select_asset_for_platform(
        &matched_assets,
        std::env::consts::OS,
        std::env::consts::ARCH,
        detect_linux_package_kind(),
    );
    let asset_checksum_url = asset.as_ref().and_then(|sel| {
        let wanted = format!("{}.sha256", sel.name);
        matched_assets
            .iter()
            .find(|a| a.name == wanted)
            .map(|a| a.download_url.clone())
    });

    let html_url = if validate_https_github_url(&release.html_url).is_ok() {
        release.html_url
    } else {
        RELEASES_PAGE_URL.to_string()
    };

    let info = ReleaseInfo {
        tag_name: safe_tag,
        version,
        name: release
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| release.tag_name.clone()),
        body: release.body.unwrap_or_default(),
        published_at: release
            .published_at
            .unwrap_or_default()
            .chars()
            .take(10)
            .collect(),
        html_url,
        asset,
        checksums_url,
        asset_checksum_url,
    };

    if is_newer_version(current_version(), &info.tag_name) {
        Ok(UpdateCheckResult::UpdateAvailable(info))
    } else {
        Ok(UpdateCheckResult::UpToDate(info))
    }
}

fn fetch_expected_sha256(
    agent: &ureq::Agent,
    info: &ReleaseInfo,
    asset_name: &str,
) -> Result<String, String> {
    let urls = [
        info.checksums_url.as_deref(),
        info.asset_checksum_url.as_deref(),
    ];
    let mut last_err = "Release does not include a SHA-256 checksum file.".to_string();

    for url in urls.into_iter().flatten() {
        match get_github_with_validated_redirects(agent, url, "text/plain, */*", false) {
            Ok(resp) => {
                let bytes = read_bounded_bytes(resp, MAX_CHECKSUM_BYTES, "SHA-256 manifest")?;
                let text = String::from_utf8_lossy(&bytes);
                if let Some(hash) = parse_sha256_manifest(&text, asset_name) {
                    return Ok(hash);
                }
                last_err = format!(
                    "Checksum entry for '{}' was not found in manifest.",
                    asset_name
                );
            }
            Err(e) => last_err = e,
        }
    }

    Err(format!("Cannot verify update integrity: {}", last_err))
}

/// Downloads the matched release asset into a temp staging directory and verifies its SHA-256 digest.
pub fn download_and_verify_release(
    info: &ReleaseInfo,
    cancel: &Arc<AtomicBool>,
    progress_tx: &Sender<UpdateEvent>,
    on_progress_repaint: impl Fn(),
) -> Result<VerifiedDownload, String> {
    let asset = info
        .asset
        .as_ref()
        .ok_or_else(|| "No compatible package found for this OS/architecture.".to_string())?;
    let safe_name = sanitize_filename(&asset.name)?;
    validate_https_github_url(&asset.download_url)?;

    if asset.size > MAX_ASSET_BYTES {
        return Err("Update package exceeds the maximum permitted download size.".into());
    }

    let agent = build_agent(20, 60);
    let expected_sha256 = fetch_expected_sha256(&agent, info, &safe_name)?;

    cleanup_other_staged_updates(&info.tag_name);
    let staging_dir = staging_dir_for_tag(&info.tag_name)?;
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("Failed creating update staging directory: {}", e))?;

    let final_path = staging_dir.join(&safe_name);
    if final_path.parent() != Some(staging_dir.as_path()) {
        return Err("Resolved download path escaped staging directory.".into());
    }
    let part_path = staging_dir.join(format!("{}.part", safe_name));

    let resp = get_github_with_validated_redirects(
        &agent,
        &asset.download_url,
        "application/octet-stream",
        false,
    )?;

    let content_len = resp
        .header("content-length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let total_expected = if content_len > 0 {
        content_len
    } else {
        asset.size
    };
    if total_expected > MAX_ASSET_BYTES {
        return Err("Update download Content-Length exceeds maximum permitted size.".into());
    }

    let mut file = File::create(&part_path)
        .map_err(|e| format!("Failed creating temporary download file: {}", e))?;
    let mut reader = resp.into_reader();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; DOWNLOAD_CHUNK_BYTES];
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();

    let result = loop {
        if cancel.load(AtomicOrdering::Relaxed) {
            break Err("Update download cancelled.".to_string());
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(e) => break Err(format!("Download interrupted: {}", e)),
        };
        downloaded = downloaded.saturating_add(n as u64);
        if downloaded > MAX_ASSET_BYTES {
            break Err("Download exceeded maximum permitted size.".to_string());
        }
        hasher.update(&buf[..n]);
        if let Err(e) = file.write_all(&buf[..n]) {
            break Err(format!("Failed writing update file: {}", e));
        }
        if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
            let _ = progress_tx.send(UpdateEvent::DownloadProgress {
                downloaded,
                total: total_expected,
            });
            on_progress_repaint();
            last_emit = Instant::now();
        }
    };

    if let Err(err) = result {
        drop(file);
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    if let Err(e) = file.flush().and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&part_path);
        return Err(format!("Failed finalizing update file: {}", e));
    }
    drop(file);

    let _ = progress_tx.send(UpdateEvent::DownloadProgress {
        downloaded,
        total: total_expected.max(downloaded),
    });
    on_progress_repaint();

    if asset.size > 0 && downloaded != asset.size {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "Downloaded size mismatch (expected {} bytes, got {} bytes).",
            asset.size, downloaded
        ));
    }

    let actual_sha256 = bytes_to_hex(&hasher.finalize());
    if actual_sha256 != expected_sha256 {
        let _ = fs::remove_file(&part_path);
        return Err(
            "SHA-256 checksum verification failed! The downloaded file was deleted for safety."
                .into(),
        );
    }

    if let Err(e) = fs::rename(&part_path, &final_path) {
        let _ = fs::remove_file(&part_path);
        return Err(format!("Failed saving verified update package: {}", e));
    }

    Ok(VerifiedDownload {
        path: final_path,
        asset_name: safe_name,
        sha256_hex: actual_sha256,
        size_bytes: downloaded,
    })
}

/// Applies a SHA-256-verified update package without modifying user preferences or app data.
pub fn apply_verified_update(download: &VerifiedDownload) -> UpdateApplyOutcome {
    if !download.path.is_file() {
        return UpdateApplyOutcome::Failed {
            message: "Downloaded update package is missing. Please download it again.".into(),
        };
    }

    #[cfg(target_os = "windows")]
    {
        apply_windows_update(&download.path)
    }
    #[cfg(target_os = "linux")]
    {
        apply_linux_update(&download.path, &download.asset_name)
    }
    #[cfg(target_os = "macos")]
    {
        apply_macos_update(&download.path)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        UpdateApplyOutcome::ManualActionRequired {
            message: "Automatic installation is not supported on this platform. Please install the verified package manually.".into(),
            command: None,
            path: download.path.clone(),
        }
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_update(installer_path: &Path) -> UpdateApplyOutcome {
    // Inno Setup upgrades in-place using the fixed AppId in packaging/windows/ravpdf.iss,
    // preserving %APPDATA%\RavPDF\preferences.json and all user data.
    match std::process::Command::new(installer_path)
        .args([
            "/SP-",
            "/SILENT",
            "/CLOSEAPPLICATIONS",
            "/NORESTART",
            "/RAVPDF_RELAUNCH=1",
        ])
        .spawn()
    {
        Ok(_child) => UpdateApplyOutcome::RestartAndInstall {
            message: "Installer started. RAV PDF will close to apply the update and relaunch."
                .into(),
        },
        Err(e) => UpdateApplyOutcome::ManualActionRequired {
            message: format!(
                "Could not launch the installer automatically ({}). You can run it directly from the folder below.",
                e
            ),
            command: None,
            path: installer_path.to_path_buf(),
        },
    }
}

#[cfg(target_os = "linux")]
fn command_exists(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(name).is_file())
}

#[cfg(target_os = "linux")]
fn apply_linux_update(package_path: &Path, asset_name: &str) -> UpdateApplyOutcome {
    let is_rpm = asset_name.ends_with(".rpm");
    let path_str = package_path.to_string_lossy().into_owned();
    let manual_cmd = if is_rpm {
        if command_exists("dnf") {
            format!("sudo dnf install -y '{}'", path_str.replace('\'', "'\\''"))
        } else {
            format!("sudo rpm -Uvh '{}'", path_str.replace('\'', "'\\''"))
        }
    } else if command_exists("apt-get") {
        format!(
            "sudo apt-get install -y '{}'",
            path_str.replace('\'', "'\\''")
        )
    } else {
        format!("sudo dpkg -i '{}'", path_str.replace('\'', "'\\''"))
    };

    if !command_exists("pkexec") {
        return UpdateApplyOutcome::ManualActionRequired {
            message: "Verified package downloaded. Run the command below to install it (your settings in ~/.config/ravpdf will be preserved).".into(),
            command: Some(manual_cmd),
            path: package_path.to_path_buf(),
        };
    }

    let (mgr, args): (&str, Vec<&str>) = if is_rpm {
        if command_exists("dnf") {
            ("dnf", vec!["install", "-y", path_str.as_str()])
        } else {
            ("rpm", vec!["-Uvh", path_str.as_str()])
        }
    } else if command_exists("apt-get") {
        ("apt-get", vec!["install", "-y", path_str.as_str()])
    } else {
        ("dpkg", vec!["-i", path_str.as_str()])
    };

    let mut cmd = std::process::Command::new("pkexec");
    cmd.arg(mgr).args(&args);
    match cmd.output() {
        Ok(out) if out.status.success() => UpdateApplyOutcome::InstalledNeedsRestart {
            message: "Update installed successfully. Your settings and app data were preserved. Restart RAV PDF to use the new version.".into(),
        },
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let detail = if stderr.is_empty() {
                format!("exit code {:?}", out.status.code())
            } else {
                stderr
            };
            UpdateApplyOutcome::ManualActionRequired {
                message: format!(
                    "Automatic installation did not complete ({}). You can install the verified package manually with the command below.",
                    detail
                ),
                command: Some(manual_cmd),
                path: package_path.to_path_buf(),
            }
        }
        Err(e) => UpdateApplyOutcome::ManualActionRequired {
            message: format!(
                "Could not launch package installer ({}). Run the command below manually.",
                e
            ),
            command: Some(manual_cmd),
            path: package_path.to_path_buf(),
        },
    }
}

/// Resolves the enclosing `.app` bundle path when running from `<bundle>.app/Contents/MacOS/<bin>`.
#[cfg(any(target_os = "macos", test))]
pub fn resolve_macos_app_bundle(exe_path: &Path) -> Option<PathBuf> {
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let app_bundle = contents_dir.parent()?;
    if app_bundle.extension()?.to_str()? != "app" {
        return None;
    }
    Some(app_bundle.to_path_buf())
}

#[cfg(target_os = "macos")]
struct DmgMountGuard {
    mount_point: PathBuf,
    mounted: bool,
}

#[cfg(target_os = "macos")]
impl Drop for DmgMountGuard {
    fn drop(&mut self) {
        if self.mounted {
            let _ = std::process::Command::new("hdiutil")
                .args(["detach", "-quiet"])
                .arg(&self.mount_point)
                .status();
        }
        let _ = fs::remove_dir(&self.mount_point);
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_update(dmg_path: &Path) -> UpdateApplyOutcome {
    let current_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => {
            let _ = std::process::Command::new("open").arg(dmg_path).spawn();
            return UpdateApplyOutcome::ManualActionRequired {
                message: "Opened the verified disk image. Drag RAV PDF.app into Applications to finish updating (your settings are preserved).".into(),
                command: None,
                path: dmg_path.to_path_buf(),
            };
        }
    };
    let Some(app_bundle) = resolve_macos_app_bundle(&current_exe) else {
        let _ = std::process::Command::new("open").arg(dmg_path).spawn();
        return UpdateApplyOutcome::ManualActionRequired {
            message: "Not running inside a .app bundle. Opened the verified disk image so you can install RAV PDF.app manually.".into(),
            command: None,
            path: dmg_path.to_path_buf(),
        };
    };
    let Some(parent_dir) = app_bundle.parent() else {
        let _ = std::process::Command::new("open").arg(dmg_path).spawn();
        return UpdateApplyOutcome::ManualActionRequired {
            message:
                "Opened the verified disk image. Drag RAV PDF.app into Applications to update."
                    .into(),
            command: None,
            path: dmg_path.to_path_buf(),
        };
    };

    let mount_point = std::env::temp_dir().join(format!("ravpdf-dmg-mount-{}", std::process::id()));
    let _ = fs::remove_dir(&mount_point);
    if fs::create_dir_all(&mount_point).is_err() {
        let _ = std::process::Command::new("open").arg(dmg_path).spawn();
        return UpdateApplyOutcome::ManualActionRequired {
            message: "Could not create mount directory. Opened the verified disk image for manual installation.".into(),
            command: None,
            path: dmg_path.to_path_buf(),
        };
    }

    let mut guard = DmgMountGuard {
        mount_point: mount_point.clone(),
        mounted: false,
    };

    let attach_ok = std::process::Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"])
        .arg(&mount_point)
        .arg(dmg_path)
        .status()
        .is_ok_and(|s| s.success());
    if !attach_ok {
        let _ = std::process::Command::new("open").arg(dmg_path).spawn();
        return UpdateApplyOutcome::ManualActionRequired {
            message: "Could not mount disk image automatically. Opened it in Finder for manual installation.".into(),
            command: None,
            path: dmg_path.to_path_buf(),
        };
    }
    guard.mounted = true;

    let source_app = mount_point.join("RAV PDF.app");
    if !source_app.is_dir() {
        return UpdateApplyOutcome::Failed {
            message: "The downloaded disk image does not contain RAV PDF.app.".into(),
        };
    }

    let bundle_name = app_bundle
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("RAV PDF.app");
    let staged_new = parent_dir.join(format!(".{}.new", bundle_name));
    let backup_old = parent_dir.join(format!(".{}.bak", bundle_name));
    let _ = fs::remove_dir_all(&staged_new);
    let _ = fs::remove_dir_all(&backup_old);

    let ditto_ok = std::process::Command::new("ditto")
        .arg(&source_app)
        .arg(&staged_new)
        .status()
        .is_ok_and(|s| s.success());
    if !ditto_ok {
        let _ = fs::remove_dir_all(&staged_new);
        let _ = std::process::Command::new("open").arg(dmg_path).spawn();
        return UpdateApplyOutcome::ManualActionRequired {
            message: "Could not write to the application directory (may need admin rights). Opened the verified disk image so you can drag RAV PDF.app into Applications.".into(),
            command: None,
            path: dmg_path.to_path_buf(),
        };
    }

    if let Err(e) = fs::rename(&app_bundle, &backup_old) {
        let _ = fs::remove_dir_all(&staged_new);
        return UpdateApplyOutcome::Failed {
            message: format!("Failed swapping existing app bundle: {}", e),
        };
    }
    if let Err(e) = fs::rename(&staged_new, &app_bundle) {
        let _ = fs::rename(&backup_old, &app_bundle);
        let _ = fs::remove_dir_all(&staged_new);
        return UpdateApplyOutcome::Failed {
            message: format!(
                "Failed installing new app bundle (restored previous version): {}",
                e
            ),
        };
    }
    let _ = fs::remove_dir_all(&backup_old);

    UpdateApplyOutcome::InstalledNeedsRestart {
        message: "Update installed successfully. Your preferences and app data were preserved. Restart RAV PDF to use the new version.".into(),
    }
}

/// Launches the updated executable (or `.app` bundle on macOS) as a detached process.
pub fn spawn_self_relaunch() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("Failed resolving current executable path: {}", e))?;

    #[cfg(target_os = "macos")]
    {
        if let Some(bundle) = resolve_macos_app_bundle(&exe) {
            std::process::Command::new("open")
                .arg("-n")
                .arg(bundle)
                .spawn()
                .map_err(|e| format!("Failed relaunching app bundle: {}", e))?;
            return Ok(());
        }
    }

    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| format!("Failed relaunching RAV PDF: {}", e))?;
    Ok(())
}

/// Opens the OS file manager highlighting or showing the downloaded update file.
pub fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let target = path.parent().unwrap_or(path);
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs;

    #[test]
    fn test_semver_parse_and_comparison() {
        assert!(is_newer_version("0.1.0", "v2.1.2"));
        assert!(is_newer_version("v2.1.2", "v2.1.3"));
        assert!(is_newer_version("2.1.2", "2.2.0"));
        assert!(is_newer_version("2.1.2", "3.0.0"));
        assert!(!is_newer_version("2.1.2", "v2.1.2"));
        assert!(!is_newer_version("2.1.3", "v2.1.2"));
        assert!(!is_newer_version("2.1.2", "2.1.2+build.1"));
        // Prerelease precedence (SemVer 2.0.0)
        assert!(is_newer_version("2.2.0-alpha.1", "2.2.0-alpha.2"));
        assert!(is_newer_version("2.2.0-alpha.2", "2.2.0-alpha.10"));
        assert!(is_newer_version("2.2.0-alpha.1", "2.2.0-beta.1"));
        assert!(is_newer_version("2.2.0-rc.1", "2.2.0"));
        assert!(!is_newer_version("2.2.0", "2.2.0-rc.1"));
        // Invalid versions never report newer
        assert!(!is_newer_version("2.1.2", "not-a-version"));
        assert!(!is_newer_version("2.1.2", "2.1"));
    }

    #[test]
    fn test_validate_https_github_url() {
        assert!(validate_https_github_url(LATEST_RELEASE_API_URL).is_ok());
        assert!(validate_https_github_url(
            "https://github.com/Ravi-Wijerathne/rav_pdf/releases/download/v2.1.2/ravpdf-v2.1.2-windows-x86_64-setup.exe"
        )
        .is_ok());
        assert!(validate_https_github_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/123"
        )
        .is_ok());
        assert!(validate_https_github_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        )
        .is_ok());
        assert!(validate_https_github_url(
            "http://api.github.com/repos/Ravi-Wijerathne/rav_pdf/releases/latest"
        )
        .is_err());
        assert!(validate_https_github_url("https://evil.example.com/setup.exe").is_err());
        assert!(validate_https_github_url("https://api.github.com@evil.com/setup.exe").is_err());
        assert!(validate_https_github_url("https://github.com:8443/x").is_err());
        assert!(validate_https_github_url("https://github.com/x\nEvil").is_err());
    }

    #[test]
    fn test_sanitize_tag_and_filename() {
        assert_eq!(sanitize_tag_for_path("v2.1.2").unwrap(), "v2.1.2");
        assert_eq!(sanitize_tag_for_path("v2.2.0-rc.1").unwrap(), "v2.2.0-rc.1");
        assert!(sanitize_tag_for_path("../etc").is_err());
        assert!(sanitize_tag_for_path("v2/1").is_err());
        assert!(sanitize_tag_for_path("").is_err());

        assert_eq!(
            sanitize_filename("ravpdf-v2.1.2-windows-x86_64-setup.exe").unwrap(),
            "ravpdf-v2.1.2-windows-x86_64-setup.exe"
        );
        assert!(sanitize_filename("../evil.exe").is_err());
        assert!(sanitize_filename("sub/evil.exe").is_err());
        assert!(sanitize_filename("C:\\evil.exe").is_err());
        assert!(sanitize_filename("..").is_err());
    }

    #[test]
    fn test_parse_sha256_manifest() {
        let h1 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let h2 = "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        let manifest = format!(
            "{}  ravpdf-v2.1.2-windows-x86_64-setup.exe\n{} *./ravpdf-v2.1.2-linux-x86_64.deb\n",
            h1, h2
        );
        assert_eq!(
            parse_sha256_manifest(&manifest, "ravpdf-v2.1.2-windows-x86_64-setup.exe").as_deref(),
            Some(h1)
        );
        assert_eq!(
            parse_sha256_manifest(&manifest, "ravpdf-v2.1.2-linux-x86_64.deb").as_deref(),
            Some(h2.to_ascii_lowercase().as_str())
        );
        assert!(parse_sha256_manifest(&manifest, "ravpdf-v2.1.2-macos-arm64.dmg").is_none());
        // Single bare hash file fallback
        assert_eq!(
            parse_sha256_manifest(h1, "any-asset.exe").as_deref(),
            Some(h1)
        );
    }

    #[test]
    fn test_select_asset_for_platform() {
        let assets = vec![
            UpdateAsset {
                name: "ravpdf-v2.1.2-windows-x86_64-setup.exe".into(),
                download_url: "https://github.com/a".into(),
                size: 100,
            },
            UpdateAsset {
                name: "ravpdf-v2.1.2-windows-arm64-setup.exe".into(),
                download_url: "https://github.com/b".into(),
                size: 100,
            },
            UpdateAsset {
                name: "ravpdf-v2.1.2-linux-x86_64.deb".into(),
                download_url: "https://github.com/c".into(),
                size: 100,
            },
            UpdateAsset {
                name: "ravpdf-v2.1.2-linux-x86_64.rpm".into(),
                download_url: "https://github.com/d".into(),
                size: 100,
            },
            UpdateAsset {
                name: "ravpdf-v2.1.2-macos-x86_64.dmg".into(),
                download_url: "https://github.com/e".into(),
                size: 100,
            },
            UpdateAsset {
                name: "ravpdf-v2.1.2-macos-arm64.dmg".into(),
                download_url: "https://github.com/f".into(),
                size: 100,
            },
        ];

        assert_eq!(
            select_asset_for_platform(&assets, "windows", "x86_64", LinuxPackageKind::Deb)
                .unwrap()
                .name,
            "ravpdf-v2.1.2-windows-x86_64-setup.exe"
        );
        assert_eq!(
            select_asset_for_platform(&assets, "windows", "aarch64", LinuxPackageKind::Deb)
                .unwrap()
                .name,
            "ravpdf-v2.1.2-windows-arm64-setup.exe"
        );
        assert_eq!(
            select_asset_for_platform(&assets, "linux", "x86_64", LinuxPackageKind::Deb)
                .unwrap()
                .name,
            "ravpdf-v2.1.2-linux-x86_64.deb"
        );
        assert_eq!(
            select_asset_for_platform(&assets, "linux", "x86_64", LinuxPackageKind::Rpm)
                .unwrap()
                .name,
            "ravpdf-v2.1.2-linux-x86_64.rpm"
        );
        assert_eq!(
            select_asset_for_platform(&assets, "macos", "x86_64", LinuxPackageKind::Deb)
                .unwrap()
                .name,
            "ravpdf-v2.1.2-macos-x86_64.dmg"
        );
        assert_eq!(
            select_asset_for_platform(&assets, "macos", "aarch64", LinuxPackageKind::Deb)
                .unwrap()
                .name,
            "ravpdf-v2.1.2-macos-arm64.dmg"
        );
        assert!(
            select_asset_for_platform(&assets, "freebsd", "x86_64", LinuxPackageKind::Deb)
                .is_none()
        );
    }

    #[test]
    fn test_staging_dir_is_isolated_from_preferences_dir() {
        let staging = staging_dir_for_tag("v2.1.2").expect("staging dir");
        assert!(staging.ends_with("v2.1.2"));
        if let Some(cfg_file) = prefs::config_file_path() {
            if let Some(cfg_dir) = cfg_file.parent() {
                assert!(!staging.starts_with(cfg_dir));
                assert!(!cfg_dir.starts_with(&staging));
            }
        }
    }

    #[test]
    fn test_resolve_macos_app_bundle() {
        assert_eq!(
            resolve_macos_app_bundle(Path::new(
                "/Applications/RAV PDF.app/Contents/MacOS/ravpdf-gui"
            )),
            Some(PathBuf::from("/Applications/RAV PDF.app"))
        );
        assert!(resolve_macos_app_bundle(Path::new("/usr/local/bin/ravpdf-gui")).is_none());
    }
}
