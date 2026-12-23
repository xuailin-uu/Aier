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
    private: bool,
    current: (u64, u64, u64),
) -> Result<Option<super::ReleaseNote>, &'static str> {
    let github = GitHub::connect(page, private).await?;
    let Some(release) = github.latest().await? else {
        return Ok(None);
    };
    Ok(candidate(&release, current)?.map(|version| release.note(version)))
}

#[cfg(windows)]
struct GitHub {
    base: String,
    client: reqwest::Client,
    authorization: Option<reqwest::header::HeaderValue>,
}

#[cfg(windows)]
impl GitHub {
    async fn connect(page: &Url, private: bool) -> Result<Self, &'static str> {
        use reqwest::header;
        let (owner, repo) = repository(page).ok_or("update.configuration")?;
        let name = format!("{owner}/{repo}");
        let authorization = if private {
            let credential_name = name.clone();
            let token = tokio::task::spawn_blocking(move || credential::read(&credential_name))
                .await
                .map_err(|_| "update.github_credentials_failed")??;
            let bearer = zeroize::Zeroizing::new(format!("Bearer {}", token.as_str()));
            let mut authorization = header::HeaderValue::from_str(&bearer)
                .map_err(|_| "update.github_credentials_failed")?;
            authorization.set_sensitive(true);
            Some(authorization)
        } else {
            None
        };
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
            authorization,
        })
    }

    fn request(&self, path: &str, accept: &'static str) -> reqwest::RequestBuilder {
        use reqwest::header;
        let request = self
            .client
            .get(format!("{}{path}", self.base))
            .header(header::ACCEPT, accept);
        match &self.authorization {
            Some(authorization) => request.header(header::AUTHORIZATION, authorization.clone()),
            None => request,
        }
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
            // Listing releases checks the same Contents permission as the latest endpoint.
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
            // GitHub's CDN uses a scoped, signed URL. Never forward the repository token.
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
    private: bool,
    number: u32,
) -> Result<super::ReleaseHistory, &'static str> {
    use reqwest::{StatusCode, header};
    let github = GitHub::connect(page, private).await?;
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
    private: bool,
    current: (u64, u64, u64),
    pubkey: &str,
    destination: &std::path::Path,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<String, &'static str> {
    use crate::infrastructure::cloud_document_files::ensure_safe_path;
    use tokio::io::AsyncWriteExt;

    let github = GitHub::connect(page, private).await?;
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
    current: (u64, u64, u64),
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
    let mut parts = version
        .split('.')
        .filter_map(|component| component.parse::<u64>().ok());
    let target = match (parts.next(), parts.next(), parts.next()) {
        (Some(major), Some(minor), Some(patch)) => (major, minor, patch),
        _ => return Err("update.github_metadata_invalid"),
    };
    if target <= current {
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

#[cfg(windows)]
pub(super) mod credential {
    use windows::{
        Win32::{
            Foundation::{ERROR_CANCELLED, ERROR_NOT_FOUND},
            Security::Credentials::{
                CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
                CREDUI_FLAGS_ALWAYS_SHOW_UI, CREDUI_FLAGS_DO_NOT_PERSIST,
                CREDUI_FLAGS_GENERIC_CREDENTIALS, CREDUI_INFOW, CredFree, CredReadW,
                CredUIPromptForCredentialsW, CredWriteW,
            },
        },
        core::{PCWSTR, PWSTR},
    };
    use zeroize::Zeroizing;

    fn target(product: &str, repository: &str) -> Vec<u16> {
        format!("{product}/GitHubUpdates/{repository}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    fn valid_token(token: &str) -> bool {
        token.strip_prefix("github_pat_").is_some_and(|part| {
            !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    }

    pub(super) fn read(repository: &str) -> Result<Zeroizing<String>, &'static str> {
        match read_target("Aier", repository) {
            Err("update.github_credentials_missing") => read_target("DeveloperToolbox", repository),
            result => result,
        }
    }

    fn read_target(product: &str, repository: &str) -> Result<Zeroizing<String>, &'static str> {
        let name = target(product, repository);
        let mut credential = std::ptr::null_mut();
        // SAFETY: The target is NUL-terminated and the credential pointer is a valid out parameter.
        if let Err(error) = unsafe {
            CredReadW(
                PCWSTR(name.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
                &mut credential,
            )
        } {
            return if error.code() == windows::core::HRESULT::from_win32(ERROR_NOT_FOUND.0) {
                Err("update.github_credentials_missing")
            } else {
                Err("update.github_credentials_failed")
            };
        }
        if credential.is_null() {
            return Err("update.github_credentials_failed");
        }
        // SAFETY: CredReadW owns this allocation until CredFree. Copy only the blob bytes it reports.
        let token = unsafe {
            let stored = &*credential;
            let result = if stored.CredentialBlob.is_null() || stored.CredentialBlobSize == 0 {
                None
            } else {
                let bytes = std::slice::from_raw_parts(
                    stored.CredentialBlob,
                    stored.CredentialBlobSize as usize,
                );
                std::str::from_utf8(bytes)
                    .ok()
                    .filter(|token| valid_token(token))
                    .map(|token| Zeroizing::new(token.to_owned()))
            };
            CredFree(credential.cast());
            result
        };
        token.ok_or("update.github_credentials_failed")
    }

    pub(crate) fn prompt(repository: &str) -> Result<bool, &'static str> {
        let mut name = target("Aier", repository);
        let caption: Vec<_> = "Aier GitHub 更新权限".encode_utf16().chain([0]).collect();
        let message: Vec<_> = format!("请在密码栏输入仅有 {repository} 仓库 Contents 读取权限的细粒度 GitHub Token。凭据将保存在 Windows 凭据管理器。")
            .encode_utf16().chain([0]).collect();
        let info = CREDUI_INFOW {
            cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
            pszCaptionText: PCWSTR(caption.as_ptr()),
            pszMessageText: PCWSTR(message.as_ptr()),
            ..Default::default()
        };
        let mut username = [0u16; 514];
        for (slot, value) in username.iter_mut().zip("GitHub".encode_utf16()) {
            *slot = value;
        }
        let mut password = Zeroizing::new([0u16; 256]);
        // SAFETY: All strings are NUL-terminated, and both output arrays live for this modal call.
        let result = unsafe {
            CredUIPromptForCredentialsW(
                Some(&info),
                PCWSTR(name.as_ptr()),
                None,
                0,
                &mut username,
                &mut password[..],
                None,
                CREDUI_FLAGS_ALWAYS_SHOW_UI
                    | CREDUI_FLAGS_DO_NOT_PERSIST
                    | CREDUI_FLAGS_GENERIC_CREDENTIALS,
            )
        };
        if result == ERROR_CANCELLED {
            return Ok(false);
        }
        if result.0 != 0 {
            return Err("update.github_credentials_failed");
        }
        let end = password
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(password.len());
        let token = Zeroizing::new(
            String::from_utf16(&password[..end])
                .map_err(|_| "update.github_credentials_invalid")?,
        );
        if !valid_token(&token) {
            return Err("update.github_credentials_invalid");
        }
        let mut blob = Zeroizing::new(token.as_bytes().to_vec());
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(username.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: Credential fields point into live buffers owned by this function.
        unsafe { CredWriteW(&credential, 0) }.map_err(|_| "update.github_credentials_failed")?;
        Ok(true)
    }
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
    fn only_newer_complete_stable_private_releases_are_reported() {
        let raw = json!({"tag_name": "v0.2.0", "draft": false, "prerelease": false, "assets": [
            {"id": 1, "name": "Aier-0.2.0-Setup.exe", "size": 10, "state": "uploaded"},
            {"id": 2, "name": "Aier-0.2.0-Setup.exe.sig", "size": 5, "state": "uploaded"},
            {"id": 3, "name": "latest.json", "size": 3, "state": "uploaded"}
        ]});
        let mut release: GitHubRelease = serde_json::from_value(raw).unwrap();
        assert_eq!(candidate(&release, (0, 1, 9)), Ok(Some("0.2.0".to_owned())));
        assert_eq!(candidate(&release, (0, 2, 0)), Ok(None));
        release.prerelease = true;
        assert_eq!(candidate(&release, (0, 1, 9)), Ok(None));
        release.prerelease = false;
        release.assets[0].name = "Aier-0.2.1-Setup.exe".to_owned();
        assert_eq!(
            candidate(&release, (0, 1, 9)),
            Err("update.github_assets_incomplete")
        );
        release.assets[0].name = "Aier-0.2.0-Setup.exe".to_owned();
        release.assets.pop();
        assert_eq!(
            candidate(&release, (0, 1, 9)),
            Err("update.github_assets_incomplete")
        );
    }

    #[test]
    fn private_asset_redirects_are_limited_to_https_github_release_storage() {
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
