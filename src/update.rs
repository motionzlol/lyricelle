//! Update check against GitHub Releases.
//!
//! On launch a background thread asks the GitHub API for the latest release.
//! If its version is newer than this build, a notice is queued for the UI (an
//! alert with an Open Release Page button) and the result is logged. The menu
//! bar item can also trigger a check on demand. `--check-update` runs the same
//! check synchronously and prints the result. Network failures are non-fatal.

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime};

use crate::config::APP_NAME;
use crate::lyrics::http;
use crate::lyrics::json::{self, Value};
use crate::sync::lock_or_recover;

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/motionzlol/lyricelle/releases/latest";
const RELEASES_PREFIX: &str = "https://github.com/motionzlol/lyricelle/releases/";
const RELEASES_PAGE: &str = "https://github.com/motionzlol/lyricelle/releases/latest";
const MAX_JSON_BYTES: usize = 512 * 1024;
const HTTP_TIMEOUT_SECS: u64 = 8;
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const OPT_OUT_ENV: &str = "LYRICELLE_NO_UPDATE_CHECK";

/// A parsed `major.minor.patch` release version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text
            .strip_prefix('v')
            .or_else(|| text.strip_prefix('V'))
            .unwrap_or(text);
        // Prerelease/build metadata (e.g. `-rc.1`, `+build`) does not change
        // the numeric ordering used for update checks.
        let core = text.split(['-', '+']).next().unwrap_or(text);
        let mut parts = core.split('.');
        let major = parse_number(parts.next()?)?;
        let minor = parse_number(parts.next()?)?;
        let patch = parse_number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

fn parse_number(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

pub(crate) fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
        major: 0,
        minor: 0,
        patch: 0,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdateInfo {
    pub(crate) version: Version,
    pub(crate) tag: String,
    pub(crate) url: String,
}

/// Outcome of an update check queued for the main thread to present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    UpdateAvailable(UpdateInfo),
    UpToDate,
    Failed(String),
}

const MAX_QUEUED_NOTICES: usize = 4;

static NOTICES: Mutex<VecDeque<Notice>> = Mutex::new(VecDeque::new());

/// Takes the oldest notice the UI has not shown yet.
pub(crate) fn take_notice() -> Option<Notice> {
    lock_or_recover(&NOTICES).pop_front()
}

fn set_notice(notice: Notice) {
    let mut notices = lock_or_recover(&NOTICES);
    if notices.len() >= MAX_QUEUED_NOTICES {
        notices.pop_front();
    }
    notices.push_back(notice);
}

fn user_agent() -> String {
    format!(
        "Lyricelle/{} (macOS Touch Bar lyrics)",
        env!("CARGO_PKG_VERSION")
    )
}

/// Extracts the release tag and page URL from a GitHub release JSON payload.
pub(crate) fn parse_latest_release(body: &[u8]) -> Result<UpdateInfo, String> {
    let value = json::parse(body).map_err(|error| format!("invalid release JSON: {error}"))?;
    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| "release JSON is missing tag_name".to_owned())?;
    let version = Version::parse(tag).ok_or_else(|| format!("unrecognized release tag `{tag}`"))?;
    let url = value
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with(RELEASES_PREFIX))
        .unwrap_or(RELEASES_PAGE)
        .to_owned();
    Ok(UpdateInfo {
        version,
        tag: tag.to_owned(),
        url,
    })
}

/// Returns `Some(info)` when a newer release exists, `None` when this build is
/// current, or an error when the check itself failed.
pub(crate) fn check() -> Result<Option<UpdateInfo>, String> {
    let response = http::get(
        LATEST_RELEASE_URL,
        &user_agent(),
        "application/vnd.github+json",
        MAX_JSON_BYTES,
        HTTP_TIMEOUT_SECS,
    )?;
    if response.status != 200 {
        return Err(format!("GitHub returned HTTP {}", response.status));
    }
    let info = parse_latest_release(&response.body)?;
    Ok((info.version > current_version()).then_some(info))
}

fn automatic_check_disabled() -> bool {
    matches!(
        std::env::var_os(OPT_OUT_ENV),
        Some(value) if !value.is_empty() && value != "0"
    )
}

fn stamp_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("lyricelle")
            .join("update-check.stamp"),
    )
}

fn within_interval(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|elapsed| elapsed < CHECK_INTERVAL)
}

fn checked_recently(now: SystemTime) -> bool {
    let Some(path) = stamp_path() else {
        return false;
    };
    fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| within_interval(modified, now))
}

fn record_check() {
    let Some(path) = stamp_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_ok() {
        let _ = fs::write(&path, b"checked\n");
    }
}

/// Starts a background update check, at most once per 24 hours. Failures are
/// only logged. Set `LYRICELLE_NO_UPDATE_CHECK=1` to disable automatic checks.
pub(crate) fn spawn_check() {
    if automatic_check_disabled() || checked_recently(SystemTime::now()) {
        return;
    }
    let spawned = thread::Builder::new()
        .name("update-check".to_owned())
        .spawn(|| {
            let result = check();
            match &result {
                Ok(Some(info)) => {
                    eprintln!(
                        "{APP_NAME}: update available: {} (current {}): {}",
                        info.tag,
                        current_version(),
                        info.url
                    );
                    set_notice(Notice::UpdateAvailable(info.clone()));
                }
                Ok(None) => {
                    eprintln!("{APP_NAME}: up to date ({})", current_version());
                }
                Err(error) => eprintln!("{APP_NAME}: update check failed: {error}"),
            }
            if result.is_ok() {
                record_check();
            }
        });
    if let Err(error) = spawned {
        eprintln!("{APP_NAME}: could not start the update check: {error}");
    }
}

/// Runs a user-requested update check. Unlike `spawn_check` this ignores the
/// 24-hour throttle and the automatic-check opt-out, and always reports the
/// outcome through `take_notice` so the UI can show it.
pub(crate) fn spawn_manual_check() {
    let spawned = thread::Builder::new()
        .name("update-check".to_owned())
        .spawn(|| {
            let notice = match check() {
                Ok(Some(info)) => {
                    eprintln!(
                        "{APP_NAME}: update available: {} (current {}): {}",
                        info.tag,
                        current_version(),
                        info.url
                    );
                    Notice::UpdateAvailable(info)
                }
                Ok(None) => {
                    eprintln!("{APP_NAME}: up to date ({})", current_version());
                    Notice::UpToDate
                }
                Err(error) => {
                    eprintln!("{APP_NAME}: update check failed: {error}");
                    Notice::Failed(error)
                }
            };
            set_notice(notice);
        });
    if let Err(error) = spawned {
        eprintln!("{APP_NAME}: could not start the update check: {error}");
        set_notice(Notice::Failed(format!(
            "could not start the update check: {error}"
        )));
    }
}

/// Entry point for `--check-update`.
pub(crate) fn run_cli_check() -> ExitCode {
    match check() {
        Ok(Some(info)) => {
            println!(
                "Update available: {} (current {}): {}",
                info.tag,
                current_version(),
                info.url
            );
            ExitCode::SUCCESS
        }
        Ok(None) => {
            println!("Lyricelle {} is up to date.", current_version());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{APP_NAME}: update check failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{current_version, parse_latest_release, Version};

    #[test]
    fn parses_and_orders_versions() {
        let older = Version::parse("v0.1.0").unwrap();
        let newer = Version::parse("0.10.0").unwrap();
        assert!(newer > older);
        assert_eq!(Version::parse("1.2").map(|_| ()), None);
        assert_eq!(Version::parse("1.2.x"), None);
        assert_eq!(Version::parse(""), None);
        assert_eq!(Version::parse("v1.2.3").unwrap().to_string(), "1.2.3");
        assert_eq!(
            Version::parse("v0.2.0-rc.1").unwrap(),
            Version::parse("0.2.0").unwrap()
        );
        assert_eq!(
            Version::parse("0.2.0+build.5").unwrap(),
            Version::parse("0.2.0").unwrap()
        );
        assert_eq!(Version::parse("1.2.3.4"), None);
    }

    #[test]
    fn throttles_checks_to_the_check_interval() {
        use super::{within_interval, CHECK_INTERVAL};
        use std::time::{Duration, SystemTime};

        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(within_interval(now, now));
        assert!(within_interval(
            now - (CHECK_INTERVAL - Duration::from_secs(1)),
            now
        ));
        assert!(!within_interval(now - CHECK_INTERVAL, now));
        assert!(!within_interval(now + Duration::from_secs(60), now));
    }

    #[test]
    fn current_version_matches_crate() {
        assert_eq!(current_version().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn extracts_release_info_from_github_json() {
        let body = br#"{
            "tag_name": "v0.2.0",
            "name": "Lyricelle 0.2.0",
            "html_url": "https://github.com/motionzlol/lyricelle/releases/tag/v0.2.0",
            "draft": false,
            "prerelease": false
        }"#;
        let info = parse_latest_release(body).unwrap();
        assert_eq!(info.version, Version::parse("0.2.0").unwrap());
        assert_eq!(info.tag, "v0.2.0");
        assert_eq!(
            info.url,
            "https://github.com/motionzlol/lyricelle/releases/tag/v0.2.0"
        );
    }

    #[test]
    fn falls_back_to_releases_page_for_untrusted_urls() {
        let body = br#"{"tag_name": "v0.2.0", "html_url": "javascript:alert(1)"}"#;
        let info = parse_latest_release(body).unwrap();
        assert_eq!(
            info.url,
            "https://github.com/motionzlol/lyricelle/releases/latest"
        );
        let body = br#"{"tag_name": "v0.2.0", "html_url": "https://example.com/releases/v0.2.0"}"#;
        let info = parse_latest_release(body).unwrap();
        assert_eq!(
            info.url,
            "https://github.com/motionzlol/lyricelle/releases/latest"
        );
    }

    #[test]
    fn rejects_bad_release_payloads() {
        assert!(parse_latest_release(b"{}").is_err());
        assert!(parse_latest_release(b"{\"tag_name\":\"nightly\"}").is_err());
        assert!(parse_latest_release(b"not json").is_err());
    }
}
