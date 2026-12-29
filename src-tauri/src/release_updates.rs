#[cfg(any(windows, test))]
use std::{io::Read, path::Path};
use tauri::Url;

#[cfg(windows)]
pub(crate) mod handoff;
#[cfg(any(windows, test))]
mod private_github;
#[cfg(any(windows, test))]
mod receipt;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
use crate::commands::app_lifecycle::{ReleaseHistory, ReleaseNote};
#[cfg(windows)]
pub(crate) use windows::ReleaseChecks;

#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct ReleaseChecks;

#[cfg(not(windows))]
impl ReleaseChecks {
    pub(crate) fn start<R: tauri::Runtime>(&self, _: tauri::AppHandle<R>) {}
    pub(crate) fn cancel(&self) {}
    pub(crate) async fn wait_for_shutdown(&self) {}
}

#[cfg(any(windows, test))]
fn check_schedule() -> tokio::time::Interval {
    let mut schedule = tokio::time::interval(std::time::Duration::from_secs(12 * 60 * 60));
    schedule.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    schedule
}

#[cfg(any(windows, test))]
fn setup_name(version: &str) -> String {
    format!("Aier-{version}-Setup.exe")
}

#[cfg(windows)]
pub(crate) fn update_public_key(config: &tauri::Config) -> Option<&str> {
    config
        .plugins
        .0
        .get("updater")?
        .get("pubkey")?
        .as_str()
        .filter(|value| !value.trim().is_empty())
}

pub(crate) fn configured_page(config: &tauri::Config) -> Option<Url> {
    if !cfg!(windows) || cfg!(debug_assertions) {
        return None;
    }
    github_release_page(config.plugins.0.get("updater")?)
}

fn github_release_page(settings: &serde_json::Value) -> Option<Url> {
    if settings.get("pubkey")?.as_str()?.trim().is_empty() {
        return None;
    }
    let endpoints = settings.get("endpoints")?.as_array()?;
    let [endpoint] = endpoints.as_slice() else {
        return None;
    };
    let mut url = Url::parse(endpoint.as_str()?).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let segments: Vec<_> = url.path_segments()?.collect();
    let [
        owner,
        repository,
        "releases",
        "latest",
        "download",
        "latest.json",
    ] = segments.as_slice()
    else {
        return None;
    };
    let valid_segment = |value: &str| {
        !value.is_empty()
            && !matches!(value, "." | "..")
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    if !valid_segment(owner) || !valid_segment(repository) {
        return None;
    }
    let page = format!("/{owner}/{repository}/releases/latest");
    url.set_path(&page);
    Some(url)
}

#[cfg(any(windows, test))]
fn stable_version(version: &str) -> Option<String> {
    let version = version.split('+').next()?;
    let mut components = version.split('.');
    let major = components.next()?.parse::<u64>().ok()?;
    let minor = components.next()?.parse::<u64>().ok()?;
    let patch = components.next()?.parse::<u64>().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some(format!("{major}.{minor}.{patch}"))
}

#[cfg(any(windows, test))]
fn load_skipped_version(path: &Path) -> Option<String> {
    crate::infrastructure::cloud_document_files::ensure_safe_path(path).ok()?;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    // A quoted stable release has three u64 fields, two dots and two quotes.
    const MAX_BYTES: usize = 3 * 20 + 2 + 2;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let version: String = serde_json::from_slice(&bytes).ok()?;
    stable_version(&version).filter(|normalized| normalized == &version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn automatic_checks_start_immediately_then_follow_twelve_hour_intervals() {
        use tokio::time::{Duration, Instant, MissedTickBehavior};
        let before = Instant::now();
        let mut schedule = check_schedule();
        assert_eq!(schedule.period(), Duration::from_secs(43_200));
        assert_eq!(schedule.missed_tick_behavior(), MissedTickBehavior::Skip);
        let first = tokio::time::timeout(Duration::from_secs(1), schedule.tick())
            .await
            .unwrap();
        assert!(first >= before && first <= Instant::now());
    }

    #[test]
    fn notification_only_opens_the_configured_github_release_page() {
        let valid = "https://github.com/owner/windows-app/releases/latest/download/latest.json";
        let config = |endpoint: &str| json!({ "pubkey": "fixture", "endpoints": [endpoint] });
        assert_eq!(
            github_release_page(&config(valid)).unwrap().as_str(),
            "https://github.com/owner/windows-app/releases/latest"
        );
        for invalid in [
            "http://github.com/owner/app/releases/latest/download/latest.json",
            "https://github.com.example.org/owner/app/releases/latest/download/latest.json",
            "https://name@github.com/owner/app/releases/latest/download/latest.json",
            "https://github.com/owner/app/releases/latest/download/latest.json?next=1",
        ] {
            assert!(github_release_page(&config(invalid)).is_none());
        }
        assert!(github_release_page(&json!({ "pubkey": "", "endpoints": [valid] })).is_none());
    }

    #[test]
    fn skipped_version_round_trips_without_suppressing_a_new_release() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("skipped-release.v1.json");
        assert!(load_skipped_version(&path).is_none());
        let selected = stable_version("1.2.3+build.2026").unwrap();
        crate::infrastructure::cloud_document_files::atomic_json(&path, &selected).unwrap();
        assert_eq!(load_skipped_version(&path), stable_version("1.2.3+second"));
        assert_ne!(load_skipped_version(&path), stable_version("1.2.4"));
        std::fs::write(&path, b"\"1.2.3-rc.1\"").unwrap();
        assert!(load_skipped_version(&path).is_none());
    }
}
