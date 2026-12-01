use std::{collections::BTreeMap, sync::Arc, time::Duration};

use chrono::Utc;
use rmcp::transport::{
    AuthorizationRequest,
    auth::{OAuthState, OAuthTokenResponse},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::resolver::{PublicOnlyDnsResolver, validate_download_url};
use crate::error::{AppErrorDto, AppResult};

const OAUTH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MAX_CALLBACK_BYTES: usize = 16 * 1024;
const MAX_OAUTH_CLIENT_ID_BYTES: usize = 8 * 1024;
const MAX_OAUTH_TOKEN_BYTES: usize = 128 * 1024;
const MAX_ACCESS_TOKEN_BYTES: usize = 64 * 1024;

pub(crate) async fn authorize(
    endpoint: &str,
    existing: &BTreeMap<String, String>,
    open_browser: impl FnOnce(&str) -> AppResult<()>,
    cancellation: &CancellationToken,
) -> AppResult<BTreeMap<String, String>> {
    validate_download_url(endpoint)?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| oauth_error("callback_failed", "无法启动 MCP 授权回调"))?;
    let address = listener
        .local_addr()
        .map_err(|_| oauth_error("callback_failed", "无法启动 MCP 授权回调"))?;
    let redirect_uri = format!("http://127.0.0.1:{}/callback", address.port());
    let client = oauth_http_client(Duration::from_secs(30))?;
    let mut state = OAuthState::new(endpoint, Some(client)).await.map_err(|_| {
        tracing::warn!("failed to initialize MCP OAuth state");
        oauth_error("discovery_failed", "无法读取 MCP 授权信息")
    })?;
    state
        .start_authorization(
            AuthorizationRequest::new(&redirect_uri)
                .with_client_name("Developer Toolbox")
                .with_application_type("native"),
        )
        .await
        .map_err(|_| {
            tracing::warn!("failed to start MCP OAuth authorization");
            oauth_error("start_failed", "无法发起 MCP 登录授权")
        })?;
    let authorization_url = state
        .get_authorization_url()
        .await
        .map_err(|_| oauth_error("start_failed", "无法发起 MCP 登录授权"))?;
    validate_download_url(&authorization_url)?;
    open_browser(&authorization_url)?;

    let callback = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(oauth_error("cancelled", "MCP 授权已取消")),
        result = tokio::time::timeout(OAUTH_TIMEOUT, receive_callback(&listener, cancellation)) => {
            result
                .map_err(|_| oauth_error("timeout", "MCP 授权等待超时"))??
        }
    };
    let (callback_url, mut stream) = callback;
    let authorization = state.handle_callback_url(&callback_url).await;
    let (status, body) = if authorization.is_ok() {
        (
            "HTTP/1.1 200 OK",
            "<!doctype html><meta charset=\"utf-8\"><title>授权完成</title><p>授权已完成，可以关闭此窗口并返回 Developer Toolbox。</p>",
        )
    } else {
        (
            "HTTP/1.1 400 Bad Request",
            "<!doctype html><meta charset=\"utf-8\"><title>授权失败</title><p>授权未完成，请关闭此窗口并返回 Developer Toolbox 重试。</p>",
        )
    };
    let response = format!(
        "{status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
    authorization.map_err(|_| {
        tracing::warn!("MCP OAuth callback was rejected");
        oauth_error("callback_rejected", "MCP 授权回调校验失败")
    })?;

    let (client_id, token) = state
        .get_credentials()
        .await
        .map_err(|_| oauth_error("credential_failed", "MCP 授权未返回有效凭据"))?;
    let token = token.ok_or_else(|| oauth_error("credential_failed", "MCP 授权未返回有效凭据"))?;
    oauth_secret_values(existing, &client_id, &token)
}

pub(crate) async fn refresh_if_available(
    endpoint: &str,
    secrets: &BTreeMap<String, String>,
    cancellation: &CancellationToken,
) -> AppResult<Option<BTreeMap<String, String>>> {
    let Some(client_id) = secrets.get("__oauth_client_id") else {
        return Ok(None);
    };
    let Some(serialized) = secrets.get("__oauth_token_response") else {
        return Ok(None);
    };
    let token: OAuthTokenResponse = serde_json::from_str(serialized)
        .map_err(|_| oauth_error("credential_invalid", "已保存的 MCP 授权凭据无效"))?;
    let token_json = serde_json::to_value(&token)
        .map_err(|_| oauth_error("credential_invalid", "已保存的 MCP 授权凭据无效"))?;
    if token_json
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .is_none_or(str::is_empty)
        || !token_needs_refresh(&token_json, secrets)
    {
        return Ok(None);
    }
    validate_download_url(endpoint)?;
    let client = oauth_http_client(Duration::from_secs(5))?;
    let refresh = async {
        let mut state = OAuthState::new(endpoint, Some(client))
            .await
            .map_err(|_| oauth_error("refresh_failed", "无法刷新 MCP 授权"))?;
        state
            .set_credentials(client_id, token)
            .await
            .map_err(|_| oauth_error("refresh_failed", "无法刷新 MCP 授权"))?;
        state
            .refresh_token()
            .await
            .map_err(|_| oauth_error("refresh_failed", "MCP 授权已失效，请重新登录"))?;
        let (new_client_id, token) = state
            .get_credentials()
            .await
            .map_err(|_| oauth_error("refresh_failed", "无法刷新 MCP 授权"))?;
        let token = token.ok_or_else(|| oauth_error("refresh_failed", "无法刷新 MCP 授权"))?;
        oauth_secret_values(secrets, &new_client_id, &token).map(Some)
    };
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(oauth_error("cancelled", "MCP 授权已取消")),
        result = tokio::time::timeout(Duration::from_secs(6), refresh) => result
            .map_err(|_| oauth_error("refresh_failed", "MCP 授权刷新超时"))?,
    }
}

fn oauth_secret_values(
    existing: &BTreeMap<String, String>,
    client_id: &str,
    token: &OAuthTokenResponse,
) -> AppResult<BTreeMap<String, String>> {
    let serialized = serde_json::to_string(token)
        .map_err(|_| oauth_error("credential_failed", "无法保存 MCP 授权凭据"))?;
    if client_id.is_empty()
        || client_id.len() > MAX_OAUTH_CLIENT_ID_BYTES
        || client_id.chars().any(char::is_control)
        || serialized.len() > MAX_OAUTH_TOKEN_BYTES
    {
        return Err(oauth_error(
            "credential_failed",
            "MCP 授权返回的凭据超过安全上限",
        ));
    }
    let json: serde_json::Value = serde_json::from_str(&serialized)
        .map_err(|_| oauth_error("credential_failed", "无法保存 MCP 授权凭据"))?;
    let access_token = json
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= MAX_ACCESS_TOKEN_BYTES
                && !value.chars().any(char::is_control)
        })
        .ok_or_else(|| oauth_error("credential_failed", "MCP 授权未返回访问令牌"))?;
    let mut values = existing.clone();
    values.insert("__oauth_client_id".into(), client_id.into());
    values.insert("__oauth_token_response".into(), serialized);
    values.insert("__oauth_access_token".into(), access_token.into());
    values.insert(
        "__oauth_obtained_at".into(),
        Utc::now().timestamp().to_string(),
    );
    Ok(values)
}

fn token_needs_refresh(token: &serde_json::Value, secrets: &BTreeMap<String, String>) -> bool {
    let Some(expires_in) = token.get("expires_in").and_then(serde_json::Value::as_u64) else {
        return false;
    };
    let Some(obtained_at) = secrets
        .get("__oauth_obtained_at")
        .and_then(|value| value.parse::<i64>().ok())
    else {
        return true;
    };
    let expires_in = i64::try_from(expires_in).unwrap_or(i64::MAX);
    let refresh_at = obtained_at
        .saturating_add(expires_in)
        .saturating_sub(60_i64.min(expires_in / 10));
    Utc::now().timestamp() >= refresh_at
}

fn oauth_http_client(timeout: Duration) -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .dns_resolver(Arc::new(PublicOnlyDnsResolver))
        .build()
        .map_err(|_| oauth_error("client_failed", "无法初始化 MCP 授权客户端"))
}

async fn receive_callback(
    listener: &tokio::net::TcpListener,
    cancellation: &CancellationToken,
) -> AppResult<(String, tokio::net::TcpStream)> {
    loop {
        let (mut stream, address) = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(oauth_error("cancelled", "MCP 授权已取消")),
            result = listener.accept() => result.map_err(|_| oauth_error("callback_failed", "MCP 授权回调连接失败"))?,
        };
        if !address.ip().is_loopback() {
            continue;
        }
        let request = match tokio::time::timeout(
            Duration::from_secs(5),
            read_http_head(&mut stream, cancellation),
        )
        .await
        {
            Ok(result) => result?,
            Err(_) => continue,
        };
        let first_line = request
            .lines()
            .next()
            .ok_or_else(|| oauth_error("callback_failed", "MCP 授权回调格式无效"))?;
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or_default();
        let target = parts.next().unwrap_or_default();
        if method != "GET" || !target.starts_with("/callback?") {
            let response =
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(response).await;
            continue;
        }
        let callback = format!(
            "http://127.0.0.1:{}{target}",
            listener
                .local_addr()
                .map_err(|_| { oauth_error("callback_failed", "MCP 授权回调格式无效") })?
                .port()
        );
        return Ok((callback, stream));
    }
}

async fn read_http_head(
    stream: &mut tokio::net::TcpStream,
    cancellation: &CancellationToken,
) -> AppResult<String> {
    let mut buffer = Vec::with_capacity(2048);
    let mut chunk = [0_u8; 1024];
    loop {
        let read = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(oauth_error("cancelled", "MCP 授权已取消")),
            result = stream.read(&mut chunk) => result.map_err(|_| oauth_error("callback_failed", "MCP 授权回调读取失败"))?,
        };
        if read == 0 {
            return Err(oauth_error("callback_failed", "MCP 授权回调意外关闭"));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > MAX_CALLBACK_BYTES {
            return Err(oauth_error("callback_failed", "MCP 授权回调超过大小上限"));
        }
        if buffer.windows(4).any(|value| value == b"\r\n\r\n") {
            return String::from_utf8(buffer)
                .map_err(|_| oauth_error("callback_failed", "MCP 授权回调格式无效"));
        }
    }
}

fn oauth_error(suffix: &'static str, message: &'static str) -> AppErrorDto {
    AppErrorDto::new(format!("mcp_plugin.oauth_{suffix}"), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_values_are_kept_only_in_the_secret_map() {
        let token: OAuthTokenResponse = serde_json::from_value(serde_json::json!({
            "access_token": "secret-token",
            "token_type": "bearer"
        }))
        .expect("token response");
        let values =
            oauth_secret_values(&BTreeMap::new(), "client-id", &token).expect("secret values");
        assert_eq!(
            values.get("__oauth_access_token").map(String::as_str),
            Some("secret-token")
        );
    }
}
