use serde::Deserialize;
use tauri::Url;

#[derive(Deserialize)]
pub(super) struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAsset>,
    #[cfg(windows)]
    body: Option<String>,
    #[cfg(windows)]
    published_at: Option<String>,
}

#[cfg(windows)]
impl GitHubRelease {
    fn note(self, version: String) -> super::ReleaseNote {
        super::ReleaseNote {
            version,
            body: self.body,
            published_at: self.published_at,
        }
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

#[derive(Deserialize)]
struct ReleaseAsset {
    #[cfg(windows)]
    id: u64,
    name: String,
    state: String,
    size: u64,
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
    let Some(release) = github.latest().await? else {
        return Ok(None);
    };
    Ok(candidate(&release, current)?.map(|version| release.note(version)))
}

#[cfg(windows)]
struct GitHub {
    base: String,
    client: reqwest::Client,
}

#[cfg(windows)]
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
            base: format!("https://api.github.com/repos/{name}"),
            client,
        })
    }

    fn request(&self, path: &str, accept: &'static str) -> reqwest::RequestBuilder {
        use reqwest::header;
        self.client
            .get(format!("{}{path}", self.base))
            .header(header::ACCEPT, accept)
    }

    async fn latest(&self) -> Result<Option<GitHubRelease>, &'static str> {
        use reqwest::{StatusCode, header};
        let response = self
            .request("/releases/latest", "application/vnd.github+json")
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| "update.check_failed")?;
        if response.status() == StatusCode::NOT_FOUND {
            // A repository with only prereleases has no latest stable release.
            let accessible = self
                .request("/releases?per_page=1", "application/vnd.github+json")
                .timeout(std::time::Duration::from_secs(15))
                .send()
                .await
                .map_err(|_| "update.check_failed")?;
            return if accessible.status() == StatusCode::OK {
                Ok(None)
            } else {
                Err("update.github_access_denied")
            };
        }
        match response.status() {
            StatusCode::OK => {}
            StatusCode::FORBIDDEN
                if response.headers().contains_key(header::RETRY_AFTER)
                    || response
                        .headers()
                        .get("x-ratelimit-remaining")
                        .is_some_and(|value| value == "0") =>
            {
                return Err("update.github_rate_limited");
            }
            StatusCode::TOO_MANY_REQUESTS => return Err("update.github_rate_limited"),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err("update.github_access_denied");
            }
            _ => return Err("update.check_failed"),
        }
        let release = response
            .json::<GitHubRelease>()
            .await
            .map_err(|_| "update.github_metadata_invalid")?;
        Ok(Some(release))
    }

    async fn asset(&self, asset: &ReleaseAsset) -> Result<reqwest::Response, &'static str> {
        use reqwest::{StatusCode, header};
        let mut response = self
            .request(
                &format!("/releases/assets/{}", asset.id),
                "application/octet-stream",
            )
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
            // Only follow GitHub's signed release CDN redirect.
            response = self
                .client
                .get(next)
                .send()
                .await
                .map_err(|_| "update.download_failed")?;
        }
        if response.status() != StatusCode::OK
            || response
                .content_length()
                .is_some_and(|size| size != asset.size)
        {
            return Err("update.download_failed");
        }
        Ok(response)
    }
}

#[cfg(windows)]
pub(super) async fn history(
    page: &Url,
    number: u32,
) -> Result<super::ReleaseHistory, &'static str> {
    use reqwest::{StatusCode, header};
    let github = GitHub::connect(page)?;
    let response = github
        .request(
            &format!("/releases?page={number}"),
            "application/vnd.github+json",
        )
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| "update.history_failed")?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::TOO_MANY_REQUESTS => return Err("update.github_rate_limited"),
        StatusCode::FORBIDDEN
            if response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|value| value == "0") =>
        {
            return Err("update.github_rate_limited");
        }
        StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND => {
            return Err("update.github_access_denied");
        }
        _ => return Err("update.history_failed"),
    }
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
pub(super) async fn download(
    page: &Url,
    version: &str,
    current: &semver::Version,
    pubkey: &str,
    destination: &std::path::Path,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<String, &'static str> {
    use crate::infrastructure::cloud_document_files::ensure_safe_path;
    use tokio::io::AsyncWriteExt;

    let github = GitHub::connect(page)?;
    let release = github.latest().await?.ok_or("update.release_changed")?;
    if candidate(&release, current)?.as_deref() != Some(version) {
        return Err("update.release_changed");
    }
    let find_asset = |name: &str| {
        release
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or("update.github_assets_incomplete")
    };
    let name = super::setup_name(version);
    let installer = find_asset(&name)?;
    let signature = find_asset(&format!("{name}.sig"))?;
    // A Tauri signature has two fixed-size signatures and a short trusted comment.
    if signature.size > 16 * 1024 {
        return Err("update.signature_invalid");
    }
    let mut signature_data = Vec::new();
    let mut response = github.asset(signature).await?;
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(|_| "update.download_failed")?
    {
        if signature_data.len() as u64 + bytes.len() as u64 > signature.size {
            return Err("update.signature_invalid");
        }
        signature_data.extend_from_slice(&bytes);
    }
    if signature_data.len() as u64 != signature.size {
        return Err("update.signature_invalid");
    }
    let signature = std::str::from_utf8(&signature_data)
        .map_err(|_| "update.signature_invalid")?
        .trim()
        .to_owned();

    let final_path = destination.to_owned();
    let (stage, file) = tokio::task::spawn_blocking(move || {
        ensure_safe_path(&final_path).map_err(|_| "update.destination_invalid")?;
        let parent = final_path.parent().ok_or("update.destination_invalid")?;
        if final_path
            .extension()
            .and_then(|part| part.to_str())
            .is_none_or(|part| !part.eq_ignore_ascii_case("exe"))
        {
            return Err("update.destination_invalid");
        }
        let stage = tempfile::Builder::new()
            .prefix(".toolbox-update-")
            .suffix(".exe")
            .tempfile_in(parent)
            .map_err(|_| "update.destination_invalid")?;
        let file = stage.reopen().map_err(|_| "update.destination_invalid")?;
        Ok::<_, &'static str>((stage, file))
    })
    .await
    .map_err(|_| "update.download_failed")??;
    let mut file = tokio::fs::File::from_std(file);
    let mut response = github.asset(installer).await?;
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
        count = count
            .checked_add(bytes.len() as u64)
            .ok_or("update.download_failed")?;
        if count > installer.size {
            return Err("update.download_failed");
        }
        file.write_all(&bytes)
            .await
            .map_err(|_| "update.download_failed")?;
    }
    if count != installer.size {
        return Err("update.download_failed");
    }
    file.sync_all()
        .await
        .map_err(|_| "update.download_failed")?;
    drop(file);
    let key = pubkey.to_owned();
    let verification_signature = signature.clone();
    let destination = destination.to_owned();
    let version = version.to_owned();
    let cancellation = cancel.clone();
    tokio::task::spawn_blocking(move || {
        verify_installer(
            stage.path(),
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

fn candidate(
    release: &GitHubRelease,
    current: &semver::Version,
) -> Result<Option<String>, &'static str> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let tag = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    let version = super::stable_version(tag).ok_or("update.github_metadata_invalid")?;
    if version != tag {
        return Err("update.github_metadata_invalid");
    }
    let target = semver::Version::parse(&version).map_err(|_| "update.github_metadata_invalid")?;
    if !target.cmp_precedence(current).is_gt() {
        return Ok(None);
    }
    let name = super::setup_name(&version);
    for name in [&name, &format!("{name}.sig"), "latest.json"] {
        let mut matches = release.assets.iter().filter(|asset| asset.name == name);
        if !matches
            .next()
            .is_some_and(|asset| asset.state == "uploaded" && asset.size != 0)
            || matches.next().is_some()
        {
            return Err("update.github_assets_incomplete");
        }
    }
    Ok(Some(version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn only_newer_complete_stable_releases_are_reported() {
        let raw = json!({"tag_name": "v0.2.0", "draft": false, "prerelease": false, "assets": [
            {"id": 1, "name": "Aier-0.2.0-Setup.exe", "size": 10, "state": "uploaded"},
            {"id": 2, "name": "Aier-0.2.0-Setup.exe.sig", "size": 5, "state": "uploaded"},
            {"id": 3, "name": "latest.json", "size": 3, "state": "uploaded"}
        ]});
        let mut release: GitHubRelease = serde_json::from_value(raw).unwrap();
        assert_eq!(
            candidate(&release, &semver::Version::new(0, 1, 9)),
            Ok(Some("0.2.0".to_owned()))
        );
        assert_eq!(
            candidate(&release, &semver::Version::new(0, 2, 0)),
            Ok(None)
        );
        let beta = semver::Version::parse("0.2.0-beta.1").unwrap();
        assert_eq!(candidate(&release, &beta), Ok(Some("0.2.0".to_owned())));
        release.prerelease = true;
        assert_eq!(
            candidate(&release, &semver::Version::new(0, 1, 9)),
            Ok(None)
        );
        release.prerelease = false;
        release.assets[0].name = "Aier-0.2.1-Setup.exe".to_owned();
        assert_eq!(
            candidate(&release, &semver::Version::new(0, 1, 9)),
            Err("update.github_assets_incomplete")
        );
        release.assets[0].name = "Aier-0.2.0-Setup.exe".to_owned();
        release.assets.pop();
        assert_eq!(
            candidate(&release, &semver::Version::new(0, 1, 9)),
            Err("update.github_assets_incomplete")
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
