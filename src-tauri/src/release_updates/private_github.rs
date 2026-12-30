#[cfg(windows)]
use crate::commands::app_lifecycle::ReleaseUpdateProgress;
use reqwest::{StatusCode, header};
use serde::Deserialize;
use tauri::Url;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    notes: Option<String>,
    pub_date: Option<String>,
    platforms: Platforms,
}

#[derive(Deserialize)]
struct Platforms {
    #[serde(rename = "windows-x86_64")]
    windows: WindowsAsset,
}

#[derive(Deserialize)]
struct WindowsAsset {
    url: String,
    signature: String,
}

impl Manifest {
    fn validate(&self, version: &str, installer: &str) -> Result<(), &'static str> {
        if self.version != version || self.platforms.windows.url != installer {
            return Err("update.github_metadata_invalid");
        }
        if self.platforms.windows.signature.trim().is_empty() {
            return Err("update.signature_invalid");
        }
        Ok(())
    }
}

#[cfg(windows)]
#[derive(Deserialize)]
struct GitHubReleaseNote {
    tag_name: String,
    draft: bool,
    body: Option<String>,
    published_at: Option<String>,
}

// GitHub resolves /latest/download to the pinned asset first. Never follow an
// arbitrary Location, even on github.com, or trust a tag from another repository.
fn pinned_version<'a>(releases: &str, location: &'a str) -> Result<&'a str, &'static str> {
    let version = location
        .strip_prefix(releases)
        .and_then(|path| path.strip_prefix("/download/v"))
        .and_then(|path| path.strip_suffix("/latest.json"))
        .ok_or("update.download_source_invalid")?;
    if super::stable_version(version).as_deref() != Some(version) {
        return Err("update.github_metadata_invalid");
    }
    Ok(version)
}

fn check_status(
    status: StatusCode,
    headers: &header::HeaderMap,
    failure: &'static str,
) -> Result<(), &'static str> {
    match status {
        StatusCode::OK => Ok(()),
        StatusCode::TOO_MANY_REQUESTS => Err("update.github_rate_limited"),
        StatusCode::FORBIDDEN
            if headers.contains_key(header::RETRY_AFTER)
                || headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|value| value == "0") =>
        {
            Err("update.github_rate_limited")
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err("update.github_access_denied"),
        _ => Err(failure),
    }
}

pub(super) fn repository(page: &Url) -> Option<(&str, &str)> {
    let mut segments = page.path_segments()?;
    Some((segments.next()?, segments.next()?))
}

#[cfg(windows)]
pub(super) async fn check(
    page: &Url,
    current: &semver::Version,
) -> Result<Option<super::ReleaseNote>, &'static str> {
    let github = GitHub::connect(page)?;
    let Some(release) = github.candidate(current).await? else {
        return Ok(None);
    };
    Ok(Some(super::ReleaseNote {
        version: release.version,
        body: release.notes,
        published_at: release.pub_date,
    }))
}

fn installer_size(response: &reqwest::Response) -> Result<u64, &'static str> {
    // A HEAD response has an empty body even when Content-Length is nonzero.
    response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .filter(|size| *size > 0)
        .ok_or("update.github_assets_incomplete")
}

struct GitHub {
    base: String,
    releases: String,
    client: reqwest::Client,
}

impl GitHub {
    fn connect(page: &Url) -> Result<Self, &'static str> {
        let (owner, repo) = repository(page).ok_or("update.configuration")?;
        let name = format!("{owner}/{repo}");
        let client = reqwest::Client::builder()
            .user_agent(concat!("Aier/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(15))
            .read_timeout(std::time::Duration::from_secs(15))
            .build()
            .map_err(|_| "update.check_failed")?;
        Ok(Self {
            releases: format!("https://github.com/{name}/releases"),
            base: format!("https://api.github.com/repos/{name}"),
            client,
        })
    }

    async fn api(
        &self,
        path: &str,
        failure: &'static str,
    ) -> Result<reqwest::Response, &'static str> {
        self.client
            .get(format!("{}{path}", self.base))
            .header(header::ACCEPT, "application/vnd.github+json")
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| failure)
    }

    async fn candidate(&self, current: &semver::Version) -> Result<Option<Manifest>, &'static str> {
        let Some(release) = self.latest(current).await? else {
            return Ok(None);
        };
        // Check availability without fetching the installer before user consent.
        let response = self
            .asset(&release.platforms.windows.url, reqwest::Method::HEAD)
            .await?;
        installer_size(&response)?;
        Ok(Some(release))
    }

    async fn latest(&self, current: &semver::Version) -> Result<Option<Manifest>, &'static str> {
        let response = self
            .client
            .get(format!("{}/latest/download/latest.json", self.releases))
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| "update.check_failed")?;
        if response.status() == StatusCode::NOT_FOUND {
            return self.no_stable_release().await;
        }
        if response.status() != StatusCode::FOUND {
            check_status(response.status(), response.headers(), "update.check_failed")?;
            return Err("update.download_source_invalid");
        }
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or("update.download_source_invalid")?;
        let version = pinned_version(&self.releases, location)?;
        let target =
            semver::Version::parse(version).map_err(|_| "update.github_metadata_invalid")?;
        if !target.cmp_precedence(current).is_gt() {
            return Ok(None);
        }

        let manifest = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            self.asset(location, reqwest::Method::GET)
                .await?
                .json::<Manifest>()
                .await
                .map_err(|_| "update.github_metadata_invalid")
        })
        .await
        .map_err(|_| "update.check_failed")??;
        let installer = format!(
            "{}/download/v{version}/{}",
            self.releases,
            super::setup_name(version)
        );
        manifest.validate(version, &installer)?;
        let mut response = self
            .asset(&format!("{installer}.sig"), reqwest::Method::GET)
            .await?;
        let mut signature = Vec::new();
        // A Tauri signature has two fixed-size signatures and a short trusted comment.
        while let Some(bytes) = response
            .chunk()
            .await
            .map_err(|_| "update.download_failed")?
        {
            if signature.len() + bytes.len() > 16 * 1024 {
                return Err("update.signature_invalid");
            }
            signature.extend_from_slice(&bytes);
        }
        if std::str::from_utf8(&signature).map(str::trim).ok()
            != Some(manifest.platforms.windows.signature.trim())
        {
            return Err("update.signature_invalid");
        }
        Ok(Some(manifest))
    }

    // A missing feed alone cannot distinguish a repository with no stable
    // release from an incomplete upload or an inaccessible repository.
    async fn no_stable_release(&self) -> Result<Option<Manifest>, &'static str> {
        let latest = self.api("/releases/latest", "update.check_failed").await?;
        if latest.status() != StatusCode::NOT_FOUND {
            check_status(latest.status(), latest.headers(), "update.check_failed")?;
            return Err("update.github_assets_incomplete");
        }
        let list = self
            .api("/releases?per_page=1", "update.check_failed")
            .await?;
        check_status(list.status(), list.headers(), "update.github_access_denied")?;
        Ok(None)
    }

    async fn asset(
        &self,
        url: &str,
        method: reqwest::Method,
    ) -> Result<reqwest::Response, &'static str> {
        let mut response = self
            .client
            .request(method.clone(), url)
            .send()
            .await
            .map_err(|_| "update.download_failed")?;
        if response.status() == StatusCode::FOUND {
            let next = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| Url::parse(value).ok())
                .filter(asset_redirect_allowed)
                .ok_or("update.download_source_invalid")?;
            response = self
                .client
                .request(method, next)
                .send()
                .await
                .map_err(|_| "update.download_failed")?;
        }
        if response.status() == StatusCode::NOT_FOUND {
            return Err("update.github_assets_incomplete");
        }
        check_status(
            response.status(),
            response.headers(),
            "update.download_failed",
        )?;
        Ok(response)
    }
}

#[cfg(windows)]
pub(super) async fn history(
    page: &Url,
    number: u32,
) -> Result<super::ReleaseHistory, &'static str> {
    let github = GitHub::connect(page)?;
    let response = github
        .api(&format!("/releases?page={number}"), "update.history_failed")
        .await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Err("update.github_access_denied");
    }
    check_status(
        response.status(),
        response.headers(),
        "update.history_failed",
    )?;
    // Only use the next relation. Build the actual request against the configured repository.
    let has_next = response
        .headers()
        .get_all(header::LINK)
        .iter()
        .any(|value| {
            value
                .to_str()
                .is_ok_and(|links| links.split(',').any(|link| link.contains("; rel=\"next\"")))
        });
    let releases = response
        .json::<Vec<GitHubReleaseNote>>()
        .await
        .map_err(|_| "update.github_metadata_invalid")?
        .into_iter()
        .filter(|release| !release.draft)
        .map(|release| super::ReleaseNote {
            version: release.tag_name,
            body: release.body,
            published_at: release.published_at,
        })
        .collect();
    Ok(super::ReleaseHistory {
        releases,
        next_page: if has_next {
            number.checked_add(1)
        } else {
            None
        },
    })
}

#[cfg(any(windows, test))]
fn asset_redirect_allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

#[cfg(windows)]
fn create_download_stage(
    parent: &std::path::Path,
) -> Result<(std::fs::File, tempfile::TempPath), &'static str> {
    // Windows cannot read PE version resources while a writable handle is open.
    // Keep the cleanup guard separate from the sole writer, even on cancellation.
    tempfile::Builder::new()
        .prefix(".toolbox-update-")
        .suffix(".exe")
        .tempfile_in(parent)
        .map(tempfile::NamedTempFile::into_parts)
        .map_err(|_| "update.destination_invalid")
}

// The HTTP length is nonzero and count never exceeds it. Emit at most one
// frame per whole percent, regardless of the number of network chunks.
#[cfg(any(windows, test))]
fn download_advanced(previous: u64, count: u64, total: u64) -> bool {
    let percent = |value: u64| u128::from(value) * 100 / u128::from(total);
    percent(count) > percent(previous)
}

#[cfg(windows)]
pub(super) async fn download(
    page: &Url,
    version: &str,
    current: &semver::Version,
    pubkey: &str,
    destination: &std::path::Path,
    cancel: &tokio_util::sync::CancellationToken,
    on_progress: impl Fn(ReleaseUpdateProgress),
) -> Result<String, &'static str> {
    use crate::infrastructure::cloud_document_files::ensure_safe_path;
    use tokio::io::AsyncWriteExt;

    let github = GitHub::connect(page)?;
    let release = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("update.download_cancelled"),
        result = github.latest(current) => result?,
    }
    .filter(|release| release.version == version)
    .ok_or("update.release_changed")?;
    let installer = release.platforms.windows;
    let signature = installer.signature.trim().to_owned();

    let final_path = destination.to_owned();
    let (file, stage) = tokio::task::spawn_blocking(move || {
        ensure_safe_path(&final_path).map_err(|_| "update.destination_invalid")?;
        let parent = final_path.parent().ok_or("update.destination_invalid")?;
        if final_path
            .extension()
            .and_then(|part| part.to_str())
            .is_none_or(|part| !part.eq_ignore_ascii_case("exe"))
        {
            return Err("update.destination_invalid");
        }
        create_download_stage(parent)
    })
    .await
    .map_err(|_| "update.download_failed")??;
    let mut file = tokio::fs::File::from_std(file);
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("update.download_cancelled"),
        result = github.asset(&installer.url, reqwest::Method::GET) => result?,
    };
    let size = installer_size(&response)?;
    on_progress(ReleaseUpdateProgress::Downloading {
        downloaded: 0,
        total: size,
    });
    let mut count = 0u64;
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("update.download_cancelled"),
            chunk = response.chunk() => chunk.map_err(|_| "update.download_failed")?,
        };
        let Some(bytes) = chunk else {
            break;
        };
        let previous = count;
        count = count
            .checked_add(bytes.len() as u64)
            .ok_or("update.download_failed")?;
        if count > size {
            return Err("update.download_failed");
        }
        file.write_all(&bytes)
            .await
            .map_err(|_| "update.download_failed")?;
        if download_advanced(previous, count, size) {
            on_progress(ReleaseUpdateProgress::Downloading {
                downloaded: count,
                total: size,
            });
        }
    }
    if count != size {
        return Err("update.download_failed");
    }
    file.sync_all()
        .await
        .map_err(|_| "update.download_failed")?;
    drop(file);
    on_progress(ReleaseUpdateProgress::Verifying);
    let key = pubkey.to_owned();
    let verification_signature = signature.clone();
    let destination = destination.to_owned();
    let version = version.to_owned();
    let cancellation = cancel.clone();
    tokio::task::spawn_blocking(move || {
        verify_installer(
            &stage,
            &key,
            &verification_signature,
            &version,
            &cancellation,
        )?;
        if cancellation.is_cancelled() {
            return Err("update.download_cancelled");
        }
        ensure_safe_path(&destination).map_err(|_| "update.destination_invalid")?;
        stage
            .persist_noclobber(&destination)
            .map_err(|_| "update.destination_exists")?;
        Ok(())
    })
    .await
    .map_err(|_| "update.download_failed")??;
    Ok(signature)
}

#[cfg(windows)]
pub(super) fn verify_installer(
    path: &std::path::Path,
    key: &str,
    signature: &str,
    version: &str,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), &'static str> {
    verify_file_signature(path, key, signature, cancel)?;
    if crate::infrastructure::platform::windows::installer_product_version(path).as_deref()
        != Some(version)
    {
        return Err("update.installer_version_invalid");
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn verify_file_signature(
    path: &std::path::Path,
    key: &str,
    signature: &str,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), &'static str> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Read;
    let decode = |value: &str| {
        STANDARD
            .decode(value)
            .ok()
            .and_then(|value| String::from_utf8(value).ok())
            .ok_or("update.signature_invalid")
    };
    let key = minisign_verify::PublicKey::decode(&decode(key)?)
        .map_err(|_| "update.signature_invalid")?;
    let signature = minisign_verify::Signature::decode(&decode(signature)?)
        .map_err(|_| "update.signature_invalid")?;
    let mut verifier = key
        .verify_stream(&signature)
        .map_err(|_| "update.signature_invalid")?;
    let mut file = std::fs::File::open(path).map_err(|_| "update.download_failed")?;
    let mut buffer = [0; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err("update.download_cancelled");
        }
        let read = file
            .read(&mut buffer)
            .map_err(|_| "update.download_failed")?;
        if read == 0 {
            break;
        }
        verifier.update(&buffer[..read]);
    }
    verifier.finalize().map_err(|_| "update.signature_invalid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn download_reports_only_completed_percentages_including_the_last_byte() {
        assert!(download_advanced(0, 1, 1));
        assert!(!download_advanced(0, 99, 10_000));
        assert!(download_advanced(99, 100, 10_000));
        assert!(!download_advanced(100, 199, 10_000));
        assert!(download_advanced(199, 9_999, 10_000));
        assert!(download_advanced(u64::MAX - 1, u64::MAX, u64::MAX));
        assert_eq!(
            (1..=10_000)
                .filter(|n| download_advanced(n - 1, *n, 10_000))
                .count(),
            100
        );
    }

    #[cfg(windows)]
    #[test]
    fn download_stage_releases_writer_before_windows_version_check() {
        use crate::infrastructure::platform::windows::installer_product_version;
        let source = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("cmd.exe");
        let directory = tempfile::tempdir().unwrap();
        // The original system path can have a separate localized MUI version.
        let reference = directory.path().join("reference.exe");
        std::fs::copy(&source, &reference).unwrap();
        let version = installer_product_version(&reference).unwrap();
        let (mut writer, stage) = create_download_stage(directory.path()).unwrap();
        std::io::copy(&mut std::fs::File::open(source).unwrap(), &mut writer).unwrap();
        writer.sync_all().unwrap();
        drop(writer);
        assert_eq!(installer_product_version(&stage), Some(version));
        let path = stage.to_path_buf();
        drop(stage);
        assert!(!path.exists());
    }

    #[test]
    fn locked_tauri_signer_output_is_verified_before_use() {
        // Generated by the locked Windows Tauri CLI with a discarded validation key.
        const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZFMDJBNjdDODc0MENBRUQKUldUdHlrQ0hmS1lDYnVBVXp0M0ZUUWRRNzVVT0xFbzF2bjRPUTYxM0J1V21NemN0RHNTMWJteWMK";
        const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUdHlrQ0hmS1lDYnVJcFdUb2E5NFpWalhXb21renY2UE9RRjZGYlhkTlZsbitzaGw0ZVlTckE4c0xNaUR1MXpiRmY1dlFSRW1VUmd1V0FKUnZFTnExanduNE1IMGdRTVFVPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MDAwMzYwCWZpbGU6dmVyaWZpZXItNjFhZTQwZmU5NGZiNDI2YWEwNDE5NDFiM2EyNjMzNTIuYmluCkdWVFFrUUt3akl1U3dNeWNHRHRSNGtNclprYk5NUVRZVWVSc0gwekdjd3Zlelh2VmJOOHh2dU4wTnJmK1lyUjYwQVNpWTllZEhtZzZjczdNM1VmL0J3PT0K";
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("fixture.bin");
        std::fs::write(
            &path,
            b"DeveloperToolbox signed update validation fixture\n",
        )
        .unwrap();
        let cancellation = tokio_util::sync::CancellationToken::new();
        assert_eq!(
            verify_file_signature(&path, KEY, SIGNATURE, &cancellation),
            Ok(())
        );
        std::fs::write(
            &path,
            b"DeveloperToolbox signed update validation fixture\r\n",
        )
        .unwrap();
        assert_eq!(
            verify_file_signature(&path, KEY, SIGNATURE, &cancellation),
            Err("update.signature_invalid")
        );
    }

    #[tokio::test]
    async fn public_feed_check_never_needs_the_rate_limited_api() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let releases = format!("{origin}/releases");
        let mut github = GitHub::connect(
            &Url::parse("https://github.com/example/Aier/releases/latest").unwrap(),
        )
        .unwrap();
        github.client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        github.base = format!("{origin}/api");
        github.releases = releases.clone();
        let server = tokio::spawn(async move {
            let setup = "/releases/download/v0.2.0/Aier-0.2.0-Setup.exe";
            let manifest =
                json!({"version":"0.2.0","notes":"release notes","pub_date":"2026-12-29T00:00:00Z","platforms":{"windows-x86_64":{
                    "url":format!("{origin}{setup}"),"signature":"fixture"
                }}})
                .to_string();
            let location = format!("Location: {releases}/download/v0.2.0/latest.json\r\n");
            let mut requests = Vec::new();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let path = line.split_whitespace().nth(1).unwrap();
                let (status, extra, body) = match path {
                    "/releases/latest/download/latest.json" => ("302 Found", location.as_str(), ""),
                    "/releases/download/v0.2.0/latest.json" => ("200 OK", "", manifest.as_str()),
                    "/releases/download/v0.2.0/Aier-0.2.0-Setup.exe.sig" => {
                        ("200 OK", "", "fixture\n")
                    }
                    path if path == setup => ("200 OK", "", "installer"),
                    _ => ("429 Too Many Requests", "", ""),
                };
                let done = path == setup || status.starts_with("429");
                let body_len = body.len();
                let bytes = if line.starts_with("HEAD ") { "" } else { body };
                let reply = format!(
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {body_len}\r\nConnection: close\r\n\r\n{bytes}"
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
                requests.push(line);
                if done {
                    return requests;
                }
            }
        });
        let stable = semver::Version::new(0, 2, 0);
        assert!(github.candidate(&stable).await.unwrap().is_none());
        let beta = semver::Version::parse("0.2.0-beta.1").unwrap();
        let result = github.candidate(&beta).await.unwrap().unwrap();
        assert_eq!(result.version, "0.2.0");
        assert_eq!(result.notes.as_deref(), Some("release notes"));
        assert_eq!(result.pub_date.as_deref(), Some("2026-12-29T00:00:00Z"));
        let requests = tokio::time::timeout(std::time::Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(requests.len(), 5);
        assert!(requests.last().unwrap().starts_with("HEAD "));
        assert!(requests.iter().all(|line| !line.contains("/api/")));
    }

    #[test]
    fn latest_redirect_pins_the_configured_repository_and_stable_tag() {
        let base = "https://github.com/example/Aier/releases";
        let pinned = format!("{base}/download/v0.2.0/latest.json");
        assert_eq!(pinned_version(base, &pinned), Ok("0.2.0"));
        for invalid in [
            pinned.replace("example", "other"),
            pinned.replace("https:", "http:"),
            pinned.replace("0.2.0", "0.2.0-beta.1"),
            pinned.replace("0.2.0", "00.2.0"),
            pinned.replace("0.2.0", "0.2.0+build"),
            pinned.replace("0.2.0", "0.2.0/other"),
            format!("{pinned}?url=other"),
        ] {
            assert!(pinned_version(base, &invalid).is_err());
        }
    }

    #[test]
    fn manifest_must_match_tag_platform_and_exact_setup_url() {
        let url = "https://github.com/example/Aier/releases/download/v0.2.0/Aier-0.2.0-Setup.exe";
        let mut raw = json!({"version":"0.2.0","platforms":{"windows-x86_64":{"url":url,"signature":"fixture"}}});
        let mut manifest: Manifest = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(manifest.validate("0.2.0", url), Ok(()));
        assert!(manifest.validate("0.2.1", url).is_err());
        assert!(
            manifest
                .validate("0.2.0", &url.replace("example", "other"))
                .is_err()
        );
        manifest.platforms.windows.signature = " ".into();
        assert!(manifest.validate("0.2.0", url).is_err());
        raw["platforms"] = json!({});
        assert!(serde_json::from_value::<Manifest>(raw).is_err());
    }

    #[test]
    fn access_denied_and_rate_limits_are_distinct() {
        let mut headers = header::HeaderMap::new();
        let rate = Err("update.github_rate_limited");
        assert_eq!(
            check_status(StatusCode::TOO_MANY_REQUESTS, &headers, "failed"),
            rate
        );
        assert_eq!(
            check_status(StatusCode::FORBIDDEN, &headers, "failed"),
            Err("update.github_access_denied")
        );
        headers.insert(
            "x-ratelimit-remaining",
            header::HeaderValue::from_static("0"),
        );
        assert_eq!(
            check_status(StatusCode::FORBIDDEN, &headers, "failed"),
            rate
        );
        headers.clear();
        headers.insert(header::RETRY_AFTER, header::HeaderValue::from_static("120"));
        assert_eq!(
            check_status(StatusCode::FORBIDDEN, &headers, "failed"),
            rate
        );
    }

    #[test]
    fn asset_redirects_are_limited_to_https_github_release_storage() {
        let page = Url::parse("https://github.com/example/Aier/releases/latest").unwrap();
        assert_eq!(repository(&page), Some(("example", "Aier")));
        for asset in [
            "https://release-assets.githubusercontent.com/file?ticket=fixture",
            "https://objects.githubusercontent.com/file",
        ] {
            assert!(asset_redirect_allowed(&Url::parse(asset).unwrap()));
        }
        for invalid in [
            "http://release-assets.githubusercontent.com/file",
            "https://release-assets.githubusercontent.com.example.org/file",
            "https://example@objects.githubusercontent.com/file",
            "https://objects.githubusercontent.com:9443/file",
        ] {
            assert!(!asset_redirect_allowed(&Url::parse(invalid).unwrap()));
        }
    }
}
