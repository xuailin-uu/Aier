use serde::Deserialize;
use tauri::Url;

#[derive(Deserialize)]
pub(super) struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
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
    current: (u64, u64, u64),
) -> Result<Option<String>, &'static str> {
    use reqwest::{StatusCode, header};
    let (owner, repo) = repository(page).ok_or("update.configuration")?;
    let name = format!("{owner}/{repo}");
    let credential_name = name.clone();
    let token = tokio::task::spawn_blocking(move || credential::read(&credential_name))
        .await
        .map_err(|_| "update.github_credentials_failed")??;
    let bearer = zeroize::Zeroizing::new(format!("Bearer {}", token.as_str()));
    let mut authorization =
        header::HeaderValue::from_str(&bearer).map_err(|_| "update.github_credentials_failed")?;
    authorization.set_sensitive(true);
    let client = reqwest::Client::builder()
        .user_agent(concat!("DeveloperToolbox/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| "update.check_failed")?;
    let base = format!("https://api.github.com/repos/{name}");
    let response = client
        .get(format!("{base}/releases/latest"))
        .header(header::AUTHORIZATION, authorization.clone())
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "update.check_failed")?;
    if response.status() == StatusCode::NOT_FOUND {
        // Listing releases checks the same Contents permission as the latest endpoint.
        let accessible = client
            .get(format!("{base}/releases?per_page=1"))
            .header(header::AUTHORIZATION, authorization)
            .header(header::ACCEPT, "application/vnd.github+json")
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
    candidate(&release, current)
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
    for name in [
        "DeveloperToolbox-Setup.exe",
        "DeveloperToolbox-Setup.exe.sig",
        "latest.json",
    ] {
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

    fn target(repository: &str) -> Vec<u16> {
        format!("DeveloperToolbox/GitHubUpdates/{repository}")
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
        let name = target(repository);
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
        let mut name = target(repository);
        let caption: Vec<_> = "开发者工具箱 GitHub 更新权限"
            .encode_utf16()
            .chain([0])
            .collect();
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
    fn only_newer_complete_stable_private_releases_are_reported() {
        let raw = json!({"tag_name": "v0.2.0", "draft": false, "prerelease": false, "assets": [
            {"name": "DeveloperToolbox-Setup.exe", "size": 10, "state": "uploaded"},
            {"name": "DeveloperToolbox-Setup.exe.sig", "size": 5, "state": "uploaded"},
            {"name": "latest.json", "size": 3, "state": "uploaded"}
        ]});
        let mut release: GitHubRelease = serde_json::from_value(raw).unwrap();
        assert_eq!(candidate(&release, (0, 1, 9)), Ok(Some("0.2.0".to_owned())));
        assert_eq!(candidate(&release, (0, 2, 0)), Ok(None));
        release.prerelease = true;
        assert_eq!(candidate(&release, (0, 1, 9)), Ok(None));
        release.prerelease = false;
        release.assets.pop();
        assert_eq!(
            candidate(&release, (0, 1, 9)),
            Err("update.github_assets_incomplete")
        );
    }
}
