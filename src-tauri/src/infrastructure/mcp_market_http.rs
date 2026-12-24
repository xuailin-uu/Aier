use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use parking_lot::Mutex;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use reqwest::{RequestBuilder, StatusCode, Url, redirect::Policy};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::error::{AppErrorDto, AppResult};

const MARKET_BASE_URL: &str = "https://market.lobehub.com/";
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_AUTH_JSON_BYTES: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketCredentials {
    pub client_id: String,
    pub client_secret: String,
}

impl Drop for MarketCredentials {
    fn drop(&mut self) {
        self.client_id.zeroize();
        self.client_secret.zeroize();
    }
}

#[derive(Deserialize)]
pub struct MarketAccessToken {
    pub access_token: String,
    #[serde(default = "default_token_lifetime")]
    pub expires_in: u64,
}

impl Drop for MarketAccessToken {
    fn drop(&mut self) {
        self.access_token.zeroize();
    }
}

#[derive(Clone)]
pub struct McpMarketHttp {
    client: reqwest::Client,
    base_url: Url,
    rate_limited_until: Arc<Mutex<Option<SystemTime>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RegistrationRequest {
    client_name: &'static str,
    client_type: &'static str,
    description: &'static str,
    device_id: String,
    metadata: RegistrationMetadata,
    platform: &'static str,
    source: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RegistrationMetadata {
    runtime: &'static str,
}

#[derive(Deserialize)]
struct RegistrationResponse {
    client_id: String,
    client_secret: String,
}

#[derive(Serialize)]
struct ClientAssertion<'a> {
    iss: &'a str,
    sub: &'a str,
    aud: &'a str,
    jti: Uuid,
    iat: u64,
    exp: u64,
}

impl McpMarketHttp {
    pub fn new() -> AppResult<Self> {
        Self::with_base_url(MARKET_BASE_URL)
    }

    fn with_base_url(base_url: &str) -> AppResult<Self> {
        let base_url = Url::parse(base_url).map_err(|_| client_failed())?;
        if base_url.scheme() != "https" || base_url.host_str().is_none() {
            return Err(client_failed());
        }
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(2)
            .tcp_keepalive(Duration::from_secs(30))
            .user_agent(concat!(
                "Developer-Toolbox-MCP-Market/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|_| client_failed())?;
        Ok(Self {
            client,
            base_url,
            rate_limited_until: Arc::default(),
        })
    }

    pub async fn register(&self, cancellation: &CancellationToken) -> AppResult<MarketCredentials> {
        let url = self.api_url(&["v1", "clients", "register"])?;
        let request = RegistrationRequest {
            client_name: "Aier MCP Market",
            client_type: "cli",
            description: "MCP service discovery for the local developer toolbox",
            device_id: stable_device_id(),
            metadata: RegistrationMetadata {
                runtime: concat!("rust/", env!("CARGO_PKG_VERSION")),
            },
            platform: std::env::consts::ARCH,
            source: "developer-toolbox",
            version: env!("CARGO_PKG_VERSION"),
        };
        let response: RegistrationResponse = self
            .request_json(
                self.client.post(url).json(&request),
                MAX_AUTH_JSON_BYTES,
                cancellation,
            )
            .await?;
        let credentials = MarketCredentials {
            client_id: response.client_id,
            client_secret: response.client_secret,
        };
        validate_credentials(&credentials)?;
        Ok(credentials)
    }

    pub async fn access_token(
        &self,
        credentials: &MarketCredentials,
        cancellation: &CancellationToken,
    ) -> AppResult<MarketAccessToken> {
        validate_credentials(credentials)?;
        let token_url = self
            .base_url
            .join("oauth/token")
            .map_err(|_| client_failed())?;
        let assertion = create_client_assertion(credentials, token_url.as_str())?;
        let form = [
            ("grant_type", "client_credentials"),
            (
                "client_assertion_type",
                "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
            ),
            ("client_assertion", assertion.as_str()),
        ];
        let token: MarketAccessToken = self
            .request_json(
                self.client.post(token_url).form(&form),
                MAX_AUTH_JSON_BYTES,
                cancellation,
            )
            .await?;
        if token.access_token.is_empty()
            || token.access_token.len() > 32 * 1024
            || token.expires_in == 0
            || token.expires_in > 24 * 60 * 60
        {
            return Err(market_error("invalid_response"));
        }
        Ok(token)
    }

    pub async fn get_json(
        &self,
        path_segments: &[&str],
        query: &[(String, String)],
        access_token: Option<&str>,
        cancellation: &CancellationToken,
    ) -> AppResult<serde_json::Value> {
        if access_token.is_some_and(|token| token.is_empty() || token.len() > 32 * 1024) {
            return Err(market_error("auth_required"));
        }
        let mut url = self.api_url(path_segments)?;
        url.query_pairs_mut().extend_pairs(query.iter());
        let request = self.client.get(url);
        let request = match access_token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        self.request_json(request, MAX_JSON_BYTES, cancellation)
            .await
    }

    fn api_url(&self, path_segments: &[&str]) -> AppResult<Url> {
        let mut url = self.base_url.join("api/").map_err(|_| client_failed())?;
        let mut segments = url.path_segments_mut().map_err(|_| client_failed())?;
        segments.pop_if_empty();
        for segment in path_segments {
            if segment.is_empty() || segment.chars().any(char::is_control) {
                return Err(market_error("invalid_response"));
            }
            segments.push(segment);
        }
        drop(segments);
        Ok(url)
    }

    async fn request_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        max_bytes: usize,
        cancellation: &CancellationToken,
    ) -> AppResult<T> {
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        if self
            .rate_limited_until
            .lock()
            .is_some_and(|until| until > SystemTime::now())
        {
            return Err(market_error("rate_limited"));
        }
        let request = request.build().map_err(transport_error)?;
        let stage = match request.url().path() {
            "/api/v1/clients/register" => "registration",
            "/oauth/token" => "token",
            "/api/v1/plugins" => "search",
            _ => "detail",
        };
        let diagnostic_id = Uuid::new_v4();
        let started = std::time::Instant::now();
        // Never log URLs, keywords, Authorization headers or response bodies.
        tracing::info!(target: "mcp_market::performance", %diagnostic_id, stage, "MCP market HTTP started");
        let work = async {
            let mut response = self
                .client
                .execute(request)
                .await
                .map_err(transport_error)?;
            let status = response.status();
            tracing::info!(target: "mcp_market::performance", %diagnostic_id, stage, status = status.as_u16(), elapsed_ms = started.elapsed().as_millis() as u64, "MCP market HTTP headers received");
            if status == StatusCode::TOO_MANY_REQUESTS {
                let now = SystemTime::now();
                let until =
                    rate_limit_until(response.headers().get(reqwest::header::RETRY_AFTER), now);
                let mut cooldown = self.rate_limited_until.lock();
                *cooldown = Some(cooldown.map_or(until, |previous| previous.max(until)));
                return Err(market_error("rate_limited"));
            }
            if response
                .content_length()
                .is_some_and(|length| length > max_bytes as u64)
            {
                return Err(market_error("response_too_large"));
            }
            let mut bytes = Zeroizing::new(Vec::new());
            while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
                if bytes.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(market_error("response_too_large"));
                }
                bytes.extend_from_slice(&chunk);
            }
            if !status.is_success() {
                bytes.zeroize();
                return Err(status_error(status));
            }
            let result =
                serde_json::from_slice(&bytes).map_err(|_| market_error("invalid_response"));
            bytes.zeroize();
            result
        };
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(cancelled()),
            result = work => result,
        };
        tracing::info!(target: "mcp_market::performance", %diagnostic_id, stage, elapsed_ms = started.elapsed().as_millis() as u64, error_code = result.as_ref().err().map(|error| error.code.as_str()), "MCP market HTTP finished");
        result
    }
}

fn create_client_assertion(
    credentials: &MarketCredentials,
    audience: &str,
) -> AppResult<Zeroizing<String>> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| market_error("auth_required"))?
        .as_secs();
    let claims = ClientAssertion {
        iss: &credentials.client_id,
        sub: &credentials.client_id,
        aud: audience,
        jti: Uuid::new_v4(),
        iat: now,
        exp: now.saturating_add(5 * 60),
    };
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256"}"#);
    let payload = URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&claims).map_err(|_| market_error("invalid_response"))?);
    let signing_input = format!("{header}.{payload}");
    let mut mac = Hmac::<Sha256>::new_from_slice(credentials.client_secret.as_bytes())
        .map_err(|_| market_error("auth_required"))?;
    mac.update(signing_input.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(Zeroizing::new(format!("{signing_input}.{signature}")))
}

fn validate_credentials(credentials: &MarketCredentials) -> AppResult<()> {
    if credentials.client_id.is_empty()
        || credentials.client_secret.is_empty()
        || credentials.client_id.len() > 4096
        || credentials.client_secret.len() > 4096
    {
        return Err(market_error("invalid_response"));
    }
    Ok(())
}

fn stable_device_id() -> String {
    let mut hasher = Sha256::new();
    let mut found = false;
    for name in ["COMPUTERNAME", "USERDOMAIN", "USERNAME"] {
        if let Some(value) = std::env::var_os(name) {
            hasher.update(value.to_string_lossy().as_bytes());
            hasher.update([0]);
            found = true;
        }
    }
    if !found {
        hasher.update(std::env::consts::OS.as_bytes());
        hasher.update(std::env::consts::ARCH.as_bytes());
    }
    let digest = hasher.finalize();
    let identifier = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("device-{identifier}")
}

fn default_token_lifetime() -> u64 {
    3600
}

fn transport_error(error: reqwest::Error) -> AppErrorDto {
    if error.is_timeout() {
        market_error("timeout")
    } else {
        market_error("unavailable")
    }
}

fn rate_limit_until(header: Option<&reqwest::header::HeaderValue>, now: SystemTime) -> SystemTime {
    if let Some(value) = header.and_then(|value| value.to_str().ok()).map(str::trim) {
        if let Ok(seconds) = value.parse::<u64>() {
            if let Some(until) = now.checked_add(Duration::from_secs(seconds)) {
                return until;
            }
        } else if let Ok(date) = chrono::DateTime::parse_from_rfc2822(value) {
            return SystemTime::from(date).max(now);
        }
    }
    // Reuse the previous request retry allowance when the server gives no reset time.
    now + Duration::from_millis(1_500)
}

fn status_error(status: StatusCode) -> AppErrorDto {
    match status {
        StatusCode::UNAUTHORIZED => market_error("auth_required"),
        StatusCode::FORBIDDEN => market_error("forbidden"),
        StatusCode::NOT_FOUND => market_error("not_found"),
        StatusCode::TOO_MANY_REQUESTS => market_error("rate_limited"),
        StatusCode::REQUEST_TIMEOUT => market_error("timeout"),
        status if status.is_server_error() => market_error("unavailable"),
        _ => market_error("request_failed"),
    }
}

fn client_failed() -> AppErrorDto {
    AppErrorDto::new("mcp_market.client_failed", "无法初始化 MCP 市场网络连接")
}

pub fn market_error(kind: &str) -> AppErrorDto {
    let (message, retryable) = match kind {
        "auth_required" => ("市场拒绝了当前认证，请稍后重试", true),
        "forbidden" => ("市场拒绝访问，请检查当前网络和市场访问权限", false),
        "not_found" => ("市场中未找到该服务", false),
        "rate_limited" => ("市场请求过于频繁，请稍后重试", true),
        "unavailable" => ("暂时无法连接 LobeHub 市场，请检查网络后重试", true),
        "timeout" => ("MCP 市场请求超时，请稍后重试", true),
        "response_too_large" => ("市场响应超过 16 MiB 上限，请减少每页数量", false),
        "invalid_response" => ("市场返回了无效数据", false),
        _ => ("MCP 市场请求失败，请稍后重试", false),
    };
    let mut error = AppErrorDto::new(format!("mcp_market.{kind}"), message);
    error.retryable = retryable;
    error
}

pub fn cancelled() -> AppErrorDto {
    AppErrorDto::new("mcp_market.cancelled", "市场获取已取消")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_retry_after_seconds_and_http_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let seconds = reqwest::header::HeaderValue::from_static("45");
        let date = reqwest::header::HeaderValue::from_static("Thu, 01 Jan 1970 00:17:25 GMT");
        assert_eq!(
            rate_limit_until(Some(&seconds), now),
            now + Duration::from_secs(45)
        );
        assert_eq!(
            rate_limit_until(Some(&date), now),
            now + Duration::from_secs(45)
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "Windows live marketplace page-size contract diagnostic"]
    async fn live_market_page_size_contract() {
        let http = McpMarketHttp::new().expect("production client");
        let cancellation = CancellationToken::new();
        let credentials = http
            .register(&cancellation)
            .await
            .unwrap_or_else(|error| panic!("{}", error.code));
        let token = http
            .access_token(&credentials, &cancellation)
            .await
            .unwrap_or_else(|error| panic!("{}", error.code));
        for keyword in [None, Some("playwright")] {
            for size in [50, 51, 100] {
                let mut url = http.api_url(&["v1", "plugins"]).expect("URL");
                url.query_pairs_mut()
                    .append_pair("page", "1")
                    .append_pair("pageSize", &size.to_string())
                    .append_pair("locale", "zh-CN");
                if let Some(keyword) = keyword {
                    url.query_pairs_mut().append_pair("q", keyword);
                }
                let response = http
                    .client
                    .get(url)
                    .bearer_auth(&token.access_token)
                    .send()
                    .await
                    .expect("HTTP response");
                let status = response.status().as_u16();
                let body: serde_json::Value = response.json().await.expect("JSON response");
                // Only fixed public query fixtures are used; never emit auth responses or headers.
                eprintln!(
                    "MCP_PAGE_SIZE {}",
                    serde_json::json!({"keyword":keyword,"pageSize":size,"status":status,"items":body.get("items").and_then(|value| value.as_array()).map(Vec::len),"error":body.get("error"),"message":body.get("message"),"details":body.get("details")})
                );
            }
        }
    }

    #[test]
    fn client_assertion_is_hs256_and_uses_the_token_endpoint_as_audience() {
        let credentials = MarketCredentials {
            client_id: "client-id".into(),
            client_secret: "test-secret".into(),
        };
        let audience = "https://market.lobehub.com/oauth/token";
        let assertion = create_client_assertion(&credentials, audience).expect("assertion");
        let segments: Vec<_> = assertion.split('.').collect();
        assert_eq!(segments.len(), 3);
        assert_eq!(
            URL_SAFE_NO_PAD.decode(segments[0]).expect("header"),
            br#"{"alg":"HS256"}"#
        );
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(segments[1]).expect("claims"))
                .expect("claims json");
        assert_eq!(claims["iss"], "client-id");
        assert_eq!(claims["sub"], "client-id");
        assert_eq!(claims["aud"], audience);
        assert_eq!(
            claims["exp"].as_u64(),
            claims["iat"].as_u64().map(|iat| iat + 300)
        );

        let mut mac = Hmac::<Sha256>::new_from_slice(b"test-secret").expect("hmac");
        mac.update(format!("{}.{}", segments[0], segments[1]).as_bytes());
        mac.verify_slice(&URL_SAFE_NO_PAD.decode(segments[2]).expect("signature"))
            .expect("valid signature");
    }

    #[test]
    fn registration_response_accepts_the_market_snake_case_contract() {
        let response: RegistrationResponse = serde_json::from_value(serde_json::json!({
            "client_id": "client-id",
            "client_secret": "client-secret"
        }))
        .expect("registration response");
        assert_eq!(response.client_id, "client-id");
        assert_eq!(response.client_secret, "client-secret");
    }

    #[test]
    fn api_url_percent_encodes_untrusted_path_segments() {
        let client = McpMarketHttp::new().expect("client");
        let url = client
            .api_url(&["v1", "plugins", "owner/name with spaces"])
            .expect("url");
        assert_eq!(
            url.as_str(),
            "https://market.lobehub.com/api/v1/plugins/owner%2Fname%20with%20spaces"
        );
    }
}
