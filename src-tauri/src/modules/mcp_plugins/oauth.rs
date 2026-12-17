use std::{collections::BTreeMap, sync::Arc, time::Duration};

use chrono::Utc;
use rmcp::transport::{
    AuthorizationRequest,
    auth::{
        AuthError, OAuthHttpClient, OAuthHttpClientFuture, OAuthHttpRequest, OAuthState,
        OAuthTokenResponse,
    },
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

pub(crate) fn browser_error() -> AppErrorDto {
    oauth_error(
        "browser_failed",
        "无法打开浏览器，请在设置 → AI → 插件中重试授权",
    )
}

pub(crate) async fn authorize<F: std::future::Future<Output = AppResult<()>>>(
    endpoint: &str,
    existing: &BTreeMap<String, String>,
    client_id: Option<&str>,
    challenge: Option<&str>,
    open_browser: impl FnOnce(String) -> F,
    cancellation: &CancellationToken,
) -> AppResult<BTreeMap<String, String>> {
    let client = oauth_http_client(Duration::from_secs(30))?;
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(oauth_error("cancelled", "MCP 授权已取消")),
        result = authorize_session(endpoint, existing, client_id, challenge, open_browser, client, cancellation) => result,
    }
}

async fn authorize_session<F: std::future::Future<Output = AppResult<()>>>(
    endpoint: &str,
    existing: &BTreeMap<String, String>,
    client_id: Option<&str>,
    challenge: Option<&str>,
    open_browser: impl FnOnce(String) -> F,
    client: Arc<dyn OAuthHttpClient>,
    cancellation: &CancellationToken,
) -> AppResult<BTreeMap<String, String>> {
    validate_download_url(endpoint)?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| oauth_error("callback_failed", "无法启动 MCP 授权回调"))?;
    let address = listener
        .local_addr()
        .map_err(|_| oauth_error("callback_failed", "无法启动 MCP 授权回调"))?;
    let redirect_uri = LoopbackRoute::Ipv4.redirect(address.port());
    let mut state = OAuthState::new_with_oauth_http_client(endpoint, client)
        .await
        .map_err(|_| {
            tracing::warn!("failed to initialize MCP OAuth state");
            oauth_error("discovery_failed", "无法读取 MCP 授权信息")
        })?;
    let mut request = AuthorizationRequest::new(&redirect_uri)
        .with_client_name("Developer Toolbox")
        .with_application_type("native");
    if let Some(header) = challenge {
        request = request.with_challenge(header);
    }
    if let Some(id) = client_id {
        if id.is_empty() || id.len() > MAX_OAUTH_CLIENT_ID_BYTES || id.chars().any(char::is_control)
        {
            return Err(oauth_error(
                "invalid_client",
                "请检查服务商分配的公开客户端 ID",
            ));
        }
        request = request.with_preregistered_client(id);
    }
    state
        .start_authorization(request)
        .await
        .map_err(|err| match err {
            AuthError::RegistrationFailed(_) => oauth_error(
                "registration_failed",
                "服务商未接受自动注册。请填写已注册的桌面客户端 ID，或改用服务商提供的密钥。",
            ),
            AuthError::PkceUnsupported => oauth_error(
                "pkce_unsupported",
                "服务不支持安全登录所需的 PKCE S256，请使用密钥连接。",
            ),
            AuthError::NoAuthorizationSupport | AuthError::MetadataError(_) => oauth_error(
                "discovery_failed",
                "未发现可用的 OAuth 登录信息，请检查服务地址或按服务商说明填写密钥。",
            ),
            _ => oauth_error(
                "start_failed",
                "无法读取服务商的登录配置，请检查网络、服务地址和授权方式。",
            ),
        })?;
    let authorization_url = state
        .get_authorization_url()
        .await
        .map_err(|_| oauth_error("start_failed", "无法发起 MCP 登录授权"))?;
    validate_download_url(&authorization_url)?;
    let state_nonce = reqwest::Url::parse(&authorization_url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
        })
        .filter(|value| !value.is_empty())
        .ok_or_else(|| oauth_error("start_failed", "MCP 登录链接缺少校验信息"))?;
    if authorization_url.len() > MAX_CALLBACK_BYTES || cancellation.is_cancelled() {
        return Err(browser_error());
    }
    open_browser(authorization_url).await?;

    let callback = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(oauth_error("cancelled", "MCP 授权已取消")),
        result = tokio::time::timeout(OAUTH_TIMEOUT, receive_callback(&listener, &state_nonce, cancellation)) => {
            result
                .map_err(|_| oauth_error("timeout", "MCP 授权等待超时"))??
        }
    };
    let (callback_url, mut stream) = callback;
    let denied = reqwest::Url::parse(&callback_url)
        .is_ok_and(|url| url.query_pairs().any(|(k, _)| k == "error"));
    let authorization = if denied {
        Err(oauth_error(
            "denied",
            "服务商未授予访问权限，可重新登录或使用密钥连接。",
        ))
    } else {
        state.handle_callback_url(&callback_url).await.map_err(|_| {
            oauth_error(
                "callback_rejected",
                "授权回调校验或令牌交换失败，请重新授权。",
            )
        })
    };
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
    authorization?;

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
        let mut state = OAuthState::new_with_oauth_http_client(endpoint, client)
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

// rmcp's default "stop redirects" client is built independently of the caller's
// reqwest client. Route discovery, registration, exchange and refresh through one policy.
struct PublicOAuthHttp(reqwest::Client);

impl OAuthHttpClient for PublicOAuthHttp {
    fn execute(&self, input: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
        Box::pin(async move {
            let request = reqwest::Request::try_from(input.request)?;
            validate_download_url(request.url().as_str()).map_err(|_| "invalid OAuth endpoint")?;
            let mut response = self.0.execute(request).await?;
            let mut result = http::Response::builder()
                .status(response.status())
                .version(response.version());
            for (name, value) in response.headers() {
                result = result.header(name, value);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                if body.len().saturating_add(chunk.len()) > 1024 * 1024 {
                    return Err("OAuth response too large".into());
                }
                body.extend_from_slice(&chunk);
            }
            Ok(result.body(body)?)
        })
    }
}

fn oauth_http_client(timeout: Duration) -> AppResult<Arc<dyn OAuthHttpClient>> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .dns_resolver(Arc::new(PublicOnlyDnsResolver))
        .build()
        .map(|client| Arc::new(PublicOAuthHttp(client)) as Arc<dyn OAuthHttpClient>)
        .map_err(|_| oauth_error("client_failed", "无法初始化 MCP 授权客户端"))
}

async fn receive_callback(
    listener: &tokio::net::TcpListener,
    state_nonce: &str,
    cancellation: &CancellationToken,
) -> AppResult<(String, tokio::net::TcpStream)> {
    receive_loopback_callback(listener, state_nonce, cancellation, LoopbackRoute::Ipv4).await
}

// Bind one exact origin and path per attempt, including providers that register localhost.
#[derive(Clone, Copy)]
pub(crate) enum LoopbackRoute {
    Ipv4,
    Localhost,
    LocalhostOAuth,
}

impl LoopbackRoute {
    fn path(self) -> &'static str {
        match self {
            Self::Ipv4 | Self::Localhost => "/callback",
            Self::LocalhostOAuth => "/oauth-callback",
        }
    }

    fn authority(self, port: u16) -> String {
        match self {
            Self::Ipv4 => format!("127.0.0.1:{port}"),
            Self::Localhost | Self::LocalhostOAuth => format!("localhost:{port}"),
        }
    }

    pub(crate) fn redirect(self, port: u16) -> String {
        format!("http://{}{}", self.authority(port), self.path())
    }
}

pub(crate) async fn receive_loopback_callback(
    listener: &tokio::net::TcpListener,
    state_nonce: &str,
    cancellation: &CancellationToken,
    route: LoopbackRoute,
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
            Ok(Ok(head)) => head,
            // Browsers may speculatively connect and close before the real redirect.
            _ => continue,
        };
        let first_line = request.lines().next().unwrap_or_default();
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or_default();
        let target = parts.next().unwrap_or_default();
        if method != "GET" || target.split_once('?').map(|(path, _)| path) != Some(route.path()) {
            let response =
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(response).await;
            continue;
        }
        let address = stream
            .local_addr()
            .map_err(|_| oauth_error("callback_failed", "回调监听已关闭"))?;
        let host = route.authority(address.port());
        let callback = format!("http://{host}{target}");
        let mut hosts = request
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.trim());
        if hosts.next() != Some(host.as_str())
            || hosts.next().is_some()
            || !valid_redirect(&callback, state_nonce)
        {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        return Ok((callback, stream));
    }
}

fn valid_redirect(callback: &str, nonce: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(callback) else {
        return false;
    };
    let mut state = None;
    let mut outcome = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "state" if state.is_none() => state = Some(value),
            "code" | "error" if !outcome && !value.is_empty() => outcome = true,
            "state" | "code" | "error" => return false,
            _ => {}
        }
    }
    url.fragment().is_none() && outcome && state.as_deref() == Some(nonce)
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

    struct IdentityProvider;

    impl OAuthHttpClient for IdentityProvider {
        fn execute(&self, input: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
            use serde_json::json;
            Box::pin(async move {
                let request = input.request;
                let body = match request.uri().path() {
                    "/resource" => json!({
                        "resource":"https://mcp.test/mcp",
                        "authorization_servers":["https://login.test"]
                    }),
                    "/.well-known/oauth-authorization-server" => json!({
                        "issuer":"https://login.test",
                        "authorization_endpoint":"https://login.test/authorize",
                        "token_endpoint":"https://login.test/token",
                        "registration_endpoint":"https://login.test/register",
                        "response_types_supported":["code"],
                        "code_challenge_methods_supported":["S256"]
                    }),
                    "/register" => {
                        let registration: serde_json::Value =
                            serde_json::from_slice(request.body()).unwrap();
                        assert_eq!(registration["application_type"], "native");
                        json!({"client_id":"registered","redirect_uris":registration["redirect_uris"]})
                    }
                    "/token" => {
                        let form = String::from_utf8_lossy(request.body());
                        assert!(form.contains("code_verifier=") && form.contains("code=approved"));
                        json!({"access_token":"fixture-token","token_type":"bearer"})
                    }
                    _ => panic!("unexpected OAuth path {}", request.uri().path()),
                };
                Ok(http::Response::builder()
                    .header("Content-Type", "application/json")
                    .body(serde_json::to_vec(&body)?)?)
            })
        }
    }

    #[tokio::test]
    async fn browser_redirect_checks_state_handles_disconnect_and_supports_both_client_modes() {
        for (client_id, denied) in [(None, false), (Some("desktop"), false), (None, true)] {
            let (tx, rx) = tokio::sync::oneshot::channel::<String>();
            let token = CancellationToken::new();
            let secrets = BTreeMap::new();
            let login = authorize_session(
                "https://mcp.test/mcp",
                &secrets,
                client_id,
                Some(r#"Bearer resource_metadata="https://mcp.test/resource""#),
                |url| async move {
                    tx.send(url).unwrap();
                    Ok(())
                },
                Arc::new(IdentityProvider),
                &token,
            );
            let browser = async {
                let Ok(link) = rx.await else { return };
                let params = reqwest::Url::parse(&link)
                    .unwrap()
                    .query_pairs()
                    .into_owned()
                    .collect::<BTreeMap<_, _>>();
                assert_eq!(params["client_id"], client_id.unwrap_or("registered"));
                assert_eq!(params["code_challenge_method"], "S256");
                let mut callback = reqwest::Url::parse(&params["redirect_uri"]).unwrap();
                let addr = callback.socket_addrs(|| None).unwrap()[0];
                assert!(addr.ip().is_loopback());
                drop(tokio::net::TcpStream::connect(addr).await.unwrap());
                let client = reqwest::Client::builder().no_proxy().build().unwrap();
                for query in ["code=x&state=unrelated", "state=none&code=x&code=y"] {
                    callback.set_query(Some(query));
                    assert_eq!(
                        client.get(callback.clone()).send().await.unwrap().status(),
                        400
                    );
                }
                callback.set_query(None);
                callback
                    .query_pairs_mut()
                    .append_pair("state", &params["state"])
                    .append_pair("iss", "https://login.test")
                    .append_pair(
                        if denied { "error" } else { "code" },
                        if denied { "access_denied" } else { "approved" },
                    );
                let response = client.get(callback).send().await.unwrap();
                assert_eq!(response.status(), if denied { 400 } else { 200 });
                assert_eq!(response.headers()["cache-control"], "no-store");
                assert!(!response.text().await.unwrap().contains("fixture-token"));
            };
            let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
                tokio::join!(login, browser)
            })
            .await
            .unwrap();
            if denied {
                assert_eq!(result.unwrap_err().code, "mcp_plugin.oauth_denied");
            } else {
                assert_eq!(result.unwrap()["__oauth_access_token"], "fixture-token");
            }
        }
    }

    #[tokio::test]
    async fn cancelled_redirect_releases_listener_and_rejects_late_callbacks() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let token = CancellationToken::new();
        token.cancel();
        assert_eq!(
            receive_callback(&listener, "state", &token)
                .await
                .unwrap_err()
                .code,
            "mcp_plugin.oauth_cancelled"
        );
        drop(listener);
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        assert!(!valid_redirect(
            "http://127.0.0.1/callback?code=ok&state=ok&state=ok",
            "ok"
        ));
        assert!(!valid_redirect(
            "http://127.0.0.1/callback?code=ok&error=denied&state=ok",
            "ok"
        ));
    }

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
