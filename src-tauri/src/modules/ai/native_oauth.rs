use super::*;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

const OPENAI_API: &str = "https://api.openai.com/v1";
const OPENAI_AUTH: &str = "https://auth.openai.com/api/accounts/authorize";
const OPENAI_SCOPE: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const XAI_AUTH: &str = "https://auth.x.ai/oauth2/device/code";
// Public Grok CLI client identifier. Device consent is still required for each account.
const GROK_CLIENT_ID: &str = "b1a00492-073a-47ea-816f-4c329264a828";
const GROK_SCOPE: &str = "openid profile email offline_access grok-cli:access api:access";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

fn invalid() -> AppErrorDto {
    failure("授权响应未通过身份验证，请重新登录")
}
fn renewal() -> AppErrorDto {
    AppErrorDto::new(
        "ai.oauth_reauth_required",
        "登录已过期或授权已撤销，请在模型供应商中重新授权",
    )
}

impl OAuthService {
    fn token_endpoint(self) -> AppResult<&'static str> {
        Ok(match self {
            Self::Codex => "https://auth.openai.com/api/accounts/oauth/token",
            Self::Claude => "https://platform.claude.com/v1/oauth/token",
            Self::Antigravity => "https://oauth2.googleapis.com/token",
            Self::Xai => "https://auth.x.ai/oauth2/token",
            Self::OpenRouter => return Err(invalid()),
        })
    }
    pub(crate) async fn registration(self) -> AppResult<Registration> {
        let id = match self {
            Self::Codex => "dynamic_agent_client",
            Self::Claude => option_env!("TOOLS_CLAUDE_OAUTH_CLIENT_ID")
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    failure("当前构建尚未取得 Claude 推理授权客户端注册，无法发起登录")
                })?,
            Self::Antigravity => return google_registration().await,
            Self::Xai => GROK_CLIENT_ID,
            Self::OpenRouter => return Err(invalid()),
        };
        Ok(Registration {
            client_id: id.into(),
            client_secret: String::new(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Registration {
    client_id: String,
    client_secret: String,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.client_secret.zeroize();
    }
}

fn legacy_google_secret(_id: &str) -> Option<&'static str> {
    #[cfg(debug_assertions)]
    if option_env!("TOOLS_ANTIGRAVITY_OAUTH_CLIENT_ID") == Some(_id) {
        return option_env!("TOOLS_ANTIGRAVITY_OAUTH_CLIENT_SECRET").filter(|v| !v.is_empty());
    }
    None
}

fn missing_google() -> AppErrorDto {
    failure("无法读取当前 Windows 用户的 Antigravity 桌面客户端注册")
}

fn parse_google(bytes: &[u8]) -> AppResult<Registration> {
    let registration: Registration = serde_json::from_slice(bytes).map_err(|_| missing_google())?;
    if !registration
        .client_id
        .ends_with(".apps.googleusercontent.com")
        || registration.client_secret.trim().is_empty()
    {
        return Err(missing_google());
    }
    Ok(registration)
}

async fn google_registration() -> AppResult<Registration> {
    use crate::infrastructure::protection::{DataProtector, UserDataProtector};
    static READ: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = READ.acquire().await.map_err(|_| missing_google())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let root = std::env::var_os("APPDATA").ok_or_else(missing_google)?;
        let path =
            std::path::PathBuf::from(root).join("com.toolsdesktop.app/antigravity-client-v1.dpapi");
        let encrypted = std::fs::read(path).map_err(|_| missing_google())?;
        let bytes = Zeroizing::new(UserDataProtector.unprotect(&encrypted)?);
        parse_google(&bytes)
    })
    .await
    .map_err(|_| missing_google())?
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    pub service: OAuthService,
    version: u8,
    client_id: String,
    subject: Option<String>,
    access: String,
    refresh: String,
    expires: i64,
    pub project: Option<String>,
}
impl Drop for Grant {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize()
    }
}
impl Grant {
    pub fn encode(&self) -> AppResult<Zeroizing<String>> {
        serde_json::to_string(self)
            .map(Zeroizing::new)
            .map_err(|_| invalid())
    }
    pub fn decode(data: &str, service: OAuthService) -> AppResult<Self> {
        let grant: Self = serde_json::from_str(data).map_err(|_| renewal())?;
        if grant.version != 1
            || grant.service != service
            || grant.client_id.is_empty()
            || grant.access.is_empty()
        {
            return Err(renewal());
        }
        Ok(grant)
    }
    pub fn token(&self) -> Zeroizing<String> {
        Zeroizing::new(self.access.clone())
    }
    pub fn due(&self) -> bool {
        self.expires <= Utc::now().timestamp() + 60
    }
    fn update(&mut self, reply: &Value) -> AppResult<()> {
        let access = checked_field(reply, "access_token")?;
        let ttl = reply["expires_in"]
            .as_i64()
            .filter(|s| *s > 0)
            .ok_or_else(invalid)?;
        let expires = Utc::now()
            .timestamp()
            .checked_add(ttl)
            .ok_or_else(invalid)?;
        if reply["token_type"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case("bearer"))
            || access.contains(['\r', '\n'])
        {
            return Err(invalid());
        }
        if let Some(refresh) = reply["refresh_token"].as_str().filter(|s| !s.is_empty()) {
            self.refresh.zeroize();
            self.refresh = refresh.into();
        }
        if self.refresh.is_empty() {
            return Err(failure("服务未授予离线访问权限，请重新授权"));
        }
        self.access.zeroize();
        self.access = access.into();
        self.expires = expires;
        Ok(())
    }
    pub async fn renew(&mut self, client: &Client) -> AppResult<()> {
        let mut fields = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", self.refresh.as_str()),
            ("client_id", self.client_id.as_str()),
        ];
        let registration;
        if self.service == OAuthService::Antigravity {
            registration = google_registration().await.ok();
            let secret = registration
                .as_ref()
                .filter(|r| r.client_id == self.client_id)
                .map(|r| r.client_secret.as_str())
                .or_else(|| legacy_google_secret(&self.client_id))
                .ok_or_else(renewal)?;
            fields.push(("client_secret", secret));
        }
        if self.service == OAuthService::Codex {
            fields.push(("resource", OPENAI_API))
        }
        let data = exchange_token(build_token_request(client, self.service, &fields)?).await?;
        self.update(&data)
    }
}

fn build_token_request(
    client: &Client,
    service: OAuthService,
    fields: &[(&str, &str)],
) -> AppResult<reqwest::RequestBuilder> {
    let req = client.post(service.token_endpoint()?);
    let req = if service == OAuthService::Claude {
        req.json(
            &fields
                .iter()
                .copied()
                .collect::<std::collections::BTreeMap<_, _>>(),
        )
    } else {
        req.form(fields)
    };
    Ok(req)
}

async fn exchange_token(req: reqwest::RequestBuilder) -> AppResult<Value> {
    let data = read_token(req).await?;
    if data.get("error").is_some() {
        return Err(renewal());
    }
    Ok(data)
}
async fn read_token(req: reqwest::RequestBuilder) -> AppResult<Value> {
    let response = req
        .timeout(MODEL_LIST_TIMEOUT)
        .send()
        .await
        .map_err(|_| failure("令牌服务暂时无法连接").retryable())?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS || response.status().is_server_error() {
        return Err(failure("令牌服务暂不可用，请稍后重试").retryable());
    }
    if response.status() != StatusCode::BAD_REQUEST && !response.status().is_success() {
        return Err(renewal());
    }
    let success = response.status().is_success();
    let data = bounded_json(response).await?;
    if !success && data.get("error").is_none() {
        return Err(renewal());
    }
    Ok(data)
}

fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn callback_route(service: OAuthService) -> AppResult<(LoopbackRoute, u16)> {
    match service {
        OAuthService::Antigravity | OAuthService::Codex => Ok((LoopbackRoute::Ipv4, 0)),
        OAuthService::Claude => Ok((LoopbackRoute::Localhost, 54545)),
        OAuthService::Xai | OAuthService::OpenRouter => Err(invalid()),
    }
}

pub(super) async fn authorize<F: std::future::Future<Output = AppResult<()>>>(
    client: &Client,
    service: OAuthService,
    old: Option<&Grant>,
    host: &str,
    open: impl FnOnce(String) -> F,
    device: &tauri::ipc::Channel<String>,
    cancel: &CancellationToken,
) -> AppResult<Grant> {
    let registration = match old {
        Some(old) if service != OAuthService::Antigravity => Registration {
            client_id: old.client_id.clone(),
            client_secret: String::new(),
        },
        _ => service.registration().await?,
    };
    let id = registration.client_id.as_str();
    let mut grant = Grant {
        service,
        version: 1,
        client_id: id.into(),
        subject: None,
        access: String::new(),
        refresh: String::new(),
        expires: 0,
        project: None,
    };
    if service == OAuthService::Xai {
        let tokens = device_login(
            client,
            id,
            open,
            |code| device.send(code).map_err(|_| cancelled()),
            XAI_AUTH,
            service.token_endpoint()?,
        )
        .await?;
        grant.update(&tokens)?;
        return Ok(grant);
    }
    let (request, nonce) =
        browser_exchange(client, &mut grant, &registration, host, open, cancel).await?;
    let reply = exchange_token(request).await?;
    if service == OAuthService::Codex {
        let scope = checked_field(&reply, "scope")?
            .split_whitespace()
            .collect::<BTreeSet<_>>();
        if !["resource.invoke", "chatgpt.tokens.use.direct"]
            .iter()
            .all(|s| scope.contains(s))
        {
            return Err(failure("当前账号未授予 ChatGPT 模型调用权限"));
        }
        let keys =
            json_response(client.get("https://auth.openai.com/.well-known/jwks.json")).await?;
        let subject = verify_identity(
            checked_field(&reply, "id_token")?,
            &grant.client_id,
            &nonce,
            &keys,
        )?;
        if old
            .and_then(|v| v.subject.as_ref())
            .is_some_and(|s| s != &subject)
        {
            return Err(failure("重新授权账号与原账号不匹配"));
        }
        grant.subject = Some(subject);
    }
    grant.update(&reply)?;
    Ok(grant)
}

async fn browser_exchange<F: std::future::Future<Output = AppResult<()>>>(
    client: &Client,
    grant: &mut Grant,
    registration: &Registration,
    host: &str,
    open: impl FnOnce(String) -> F,
    cancel: &CancellationToken,
) -> AppResult<(reqwest::RequestBuilder, String)> {
    let service = grant.service;
    let id = registration.client_id.as_str();
    let (route, port) = callback_route(service)?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|_| failure("授权回调端口不可用"))?;
    let redirect = route.redirect(listener.local_addr().map_err(|_| invalid())?.port());
    let state = random();
    let nonce = random();
    let verifier = Zeroizing::new(format!("{}{}", random(), random()));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let (auth, scope) = match service {
        OAuthService::Antigravity => (
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://www.googleapis.com/auth/cloud-platform",
        ),
        OAuthService::Codex => (OPENAI_AUTH, OPENAI_SCOPE),
        OAuthService::Claude => (
            "https://claude.ai/oauth/authorize",
            "user:profile user:inference",
        ),
        _ => return Err(invalid()),
    };
    let mut url = reqwest::Url::parse(auth).map_err(|_| invalid())?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", id),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("state", &state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
        ("scope", scope),
    ]);
    if service == OAuthService::Codex {
        url.query_pairs_mut().extend_pairs([
            ("resource", OPENAI_API),
            ("nonce", &nonce),
            ("ext_agent_host_id", host),
        ]);
        if id == "dynamic_agent_client" {
            url.query_pairs_mut()
                .append_pair("agent_name_hint", "Developer Toolbox");
        }
    }
    if service == OAuthService::Antigravity {
        url.query_pairs_mut()
            .extend_pairs([("access_type", "offline"), ("prompt", "consent")]);
    }
    open(url.to_string()).await?;
    let (callback, mut socket) = tokio::time::timeout(
        REQUEST_TIMEOUT,
        crate::modules::mcp_plugins::oauth::receive_loopback_callback(
            &listener, &state, cancel, route,
        ),
    )
    .await
    .map_err(|_| expired())??;
    drop(listener);
    let callback = reqwest::Url::parse(&callback).map_err(|_| invalid())?;
    let denied = callback.query_pairs().any(|(key, _)| key == "error");
    let message = if denied {
        "Authorization declined. You can close this window."
    } else {
        "Callback received. Return to Developer Toolbox to check authorization."
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{message}"
    );
    let _ = socket.write_all(response.as_bytes()).await;
    drop(socket);
    if denied {
        return Err(failure("授权未获同意，请返回供应商设置重试"));
    }
    let mut issued = callback
        .query_pairs()
        .filter(|(k, _)| k == "client_id")
        .map(|(_, v)| v);
    if let Some(value) = issued.next() {
        if issued.next().is_some()
            || value.is_empty()
            || (id != "dynamic_agent_client" && value != id)
        {
            return Err(invalid());
        }
        if service == OAuthService::Codex {
            grant.client_id = value.into_owned()
        }
    }
    let code = callback
        .query_pairs()
        .find(|(k, _)| k == "code")
        .ok_or_else(|| failure("已拒绝授权"))?
        .1;
    if grant.client_id == "dynamic_agent_client" {
        return Err(invalid());
    }
    let mut fields = vec![
        ("grant_type", "authorization_code"),
        ("client_id", grant.client_id.as_str()),
        ("redirect_uri", &redirect),
        ("code", &code),
        ("code_verifier", &verifier),
    ];
    if service == OAuthService::Claude {
        fields.push(("state", &state))
    }
    if service == OAuthService::Codex {
        fields.push(("resource", OPENAI_API))
    }
    if service == OAuthService::Antigravity {
        fields.push(("client_secret", registration.client_secret.as_str()));
    }
    Ok((build_token_request(client, service, &fields)?, nonce))
}

fn verify_identity(jwt: &str, audience: &str, nonce: &str, keys: &Value) -> AppResult<String> {
    let (signed, sig) = jwt.rsplit_once('.').ok_or_else(invalid)?;
    let (header, claims) = signed.split_once('.').ok_or_else(invalid)?;
    let decode = |s: &str| URL_SAFE_NO_PAD.decode(s).map_err(|_| invalid());
    let header: Value = serde_json::from_slice(&decode(header)?).map_err(|_| invalid())?;
    if header["alg"] != "RS256" {
        return Err(invalid());
    }
    let kid = checked_field(&header, "kid")?;
    let key = keys["keys"]
        .as_array()
        .and_then(|keys| {
            keys.iter()
                .find(|key| key["kid"] == kid && key["kty"] == "RSA")
        })
        .ok_or_else(invalid)?;
    let rsa = ring::signature::RsaPublicKeyComponents {
        n: decode(checked_field(key, "n")?)?,
        e: decode(checked_field(key, "e")?)?,
    };
    rsa.verify(
        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
        signed.as_bytes(),
        &decode(sig)?,
    )
    .map_err(|_| invalid())?;
    let data: Value = serde_json::from_slice(&decode(claims)?).map_err(|_| invalid())?;
    let valid_audience = data["aud"] == audience
        || data["aud"].as_array().is_some_and(|arr| {
            arr.iter().any(|a| a == audience) && (arr.len() == 1 || data["azp"] == audience)
        });
    if !valid_audience
        || data["nonce"] != nonce
        || data["iss"] != "https://auth.openai.com"
        || data["exp"].as_i64().unwrap_or_default() <= Utc::now().timestamp()
    {
        return Err(invalid());
    }
    Ok(checked_field(&data, "sub")?.to_owned())
}

async fn device_login<F: std::future::Future<Output = AppResult<()>>>(
    client: &Client,
    id: &str,
    open: impl FnOnce(String) -> F,
    show_code: impl FnOnce(String) -> AppResult<()>,
    device_url: &str,
    token_url: &str,
) -> AppResult<Value> {
    let data = json_response(
        client
            .post(device_url)
            .header("accept", "application/json")
            .form(&[("client_id", id), ("scope", GROK_SCOPE)]),
    )
    .await?;
    let code = checked_field(&data, "device_code")?;
    let link = data["verification_uri_complete"]
        .as_str()
        .or_else(|| data["verification_uri"].as_str())
        .ok_or_else(invalid)?;
    let url = reqwest::Url::parse(link).map_err(|_| invalid())?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("auth.x.ai" | "accounts.x.ai" | "grok.com" | "x.ai")
        )
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(invalid());
    }
    show_code(checked_field(&data, "user_code")?.to_owned())?;
    let mut interval = data["interval"].as_u64().filter(|s| *s > 0).unwrap_or(5);
    let ttl = data["expires_in"]
        .as_u64()
        .filter(|ttl| *ttl > 0)
        .ok_or_else(expired)?;
    open(link.into()).await?;
    tokio::time::timeout(Duration::from_secs(ttl), async {
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let reply = read_token(
                client
                    .post(token_url)
                    .header("accept", "application/json")
                    .form(&[
                        ("grant_type", DEVICE_GRANT),
                        ("client_id", id),
                        ("device_code", code),
                    ]),
            )
            .await?;
            match reply["error"].as_str() {
                Some("authorization_pending") => continue,
                Some("slow_down") => interval = interval.saturating_add(5),
                Some("expired_token") => return Err(expired()),
                Some(_) => return Err(failure("设备授权未获同意")),
                None => return Ok(reply),
            }
        }
    })
    .await
    .map_err(|_| expired())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn grok_device_login_opens_complete_link_and_polls_after_consent() {
        use super::super::tests::respond;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let client = Client::builder().no_proxy().build().unwrap();
        let verify = "https://accounts.x.ai/oauth2/device?user_code=TEST";
        let fixture = async {
            let req = respond(&server, "POST /device ", &json!({
                "device_code":"private-fixture","user_code":"TEST","verification_uri_complete":verify,
                "expires_in":30,"interval":1
            }).to_string()).await;
            assert!(req.contains(GROK_CLIENT_ID));
            assert!(req.contains("grok-cli%3Aaccess"));
            for value in [
                json!({"error":"authorization_pending"}),
                json!({"access_token":"test","refresh_token":"rotate","expires_in":3600}),
            ] {
                let req = respond(&server, "POST /token ", &value.to_string()).await;
                assert!(req.contains("device_code=private-fixture"));
                assert!(req.contains(GROK_CLIENT_ID));
            }
        };
        let device_url = format!("{url}/device");
        let token_url = format!("{url}/token");
        let login = device_login(
            &client,
            GROK_CLIENT_ID,
            |link| async move {
                assert_eq!(link, verify);
                Ok(())
            },
            |code| {
                assert_eq!(code, "TEST");
                Ok(())
            },
            &device_url,
            &token_url,
        );
        let (result, _) = tokio::join!(login, fixture);
        assert_eq!(result.unwrap()["access_token"], "test");
    }

    #[test]
    fn antigravity_registration_and_loopback() {
        assert!(
            parse_google(
                br#"{"client_id":"x.apps.googleusercontent.com","client_secret":"fixture"}"#
            )
            .is_ok()
        );
        assert!(
            parse_google(br#"{"client_id":"x.apps.googleusercontent.com","client_secret":""}"#)
                .is_err()
        );
        let (route, port) = callback_route(OAuthService::Antigravity).unwrap();
        assert_eq!(port, 0);
        assert_eq!(route.redirect(1234), "http://127.0.0.1:1234/callback");
    }

    #[tokio::test]
    async fn google_browser_exchange_binds_code_verifier_and_keeps_secret_off_url() {
        let registration = parse_google(br#"{"client_id":"fixture.apps.googleusercontent.com","client_secret":"private-secret"}"#).unwrap();
        let mut grant = Grant {
            service: OAuthService::Antigravity,
            version: 1,
            client_id: registration.client_id.clone(),
            subject: None,
            access: String::new(),
            refresh: String::new(),
            expires: 0,
            project: None,
        };
        let client = Client::builder().no_proxy().build().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let open = |link: String| async move {
            assert!(!link.contains("private-secret"));
            let url = reqwest::Url::parse(&link).unwrap();
            assert_eq!(url.host_str(), Some("accounts.google.com"));
            let q = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
            assert_eq!(q["access_type"], "offline");
            assert_eq!(q["code_challenge_method"], "S256");
            assert!(q["redirect_uri"].starts_with("http://127.0.0.1:"));
            tx.send(q).unwrap();
            Ok(())
        };
        let cancel = CancellationToken::new();
        let browser = async {
            let q = rx.await.unwrap();
            let callback = &q["redirect_uri"];
            assert_eq!(
                client
                    .get(callback)
                    .query(&[("state", "wrong"), ("code", "bad")])
                    .send()
                    .await
                    .unwrap()
                    .status(),
                400
            );
            assert_eq!(
                client
                    .get(callback)
                    .query(&[("state", q["state"].as_str()), ("code", "a+b")])
                    .send()
                    .await
                    .unwrap()
                    .status(),
                200
            );
            q
        };
        let (result, q) = tokio::join!(
            browser_exchange(&client, &mut grant, &registration, "", open, &cancel),
            browser
        );
        let req = result.unwrap().0.build().unwrap();
        assert_eq!(req.url().as_str(), "https://oauth2.googleapis.com/token");
        let data = std::str::from_utf8(req.body().unwrap().as_bytes().unwrap()).unwrap();
        let fields = reqwest::Url::parse(&format!("http://localhost/?{data}"))
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(fields["client_secret"], "private-secret");
        assert_eq!(fields["client_id"], q["client_id"]);
        assert_eq!(fields["redirect_uri"], q["redirect_uri"]);
        assert_eq!(fields["code"], "a+b");
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(fields["code_verifier"].as_bytes())),
            q["code_challenge"]
        );
    }

    #[tokio::test]
    async fn claude_callback_accepts_only_the_expected_origin_path_and_state() {
        use crate::modules::mcp_plugins::oauth::receive_loopback_callback;
        use tokio::io::AsyncReadExt;
        let (route, port) = callback_route(OAuthService::Claude).unwrap();
        assert_eq!(route.redirect(port), "http://localhost:54545/callback");
        for outcome in ["code=one%2Btwo", "error=access_denied"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let host = format!("localhost:{}", addr.port());
            let send = |path: String, authority: String| async move {
                let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
                socket
                    .write_all(
                        format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes(),
                    )
                    .await
                    .unwrap();
                let mut response = String::new();
                socket.read_to_string(&mut response).await.unwrap();
                response
            };
            let browser = async {
                assert!(
                    send("/wrong?state=s&code=x".into(), host.clone())
                        .await
                        .starts_with("HTTP/1.1 404")
                );
                assert!(
                    send("/callback?state=s&code=x".into(), addr.to_string())
                        .await
                        .starts_with("HTTP/1.1 400")
                );
                for params in [
                    "state=bad&code=x",
                    "state=s&code=x&code=y",
                    "state=s&code=x&error=denied",
                    "state=s&state=s&code=x",
                ] {
                    assert!(
                        send(format!("/callback?{params}"), host.clone())
                            .await
                            .starts_with("HTTP/1.1 400")
                    );
                }
                send(format!("/callback?state=s&{outcome}"), host.clone()).await;
            };
            let receive = async {
                let (url, socket) =
                    receive_loopback_callback(&listener, "s", &CancellationToken::new(), route)
                        .await
                        .unwrap();
                assert_eq!(
                    url,
                    format!("{}?state=s&{outcome}", route.redirect(addr.port()))
                );
                drop(socket);
            };
            tokio::time::timeout(Duration::from_secs(10), async {
                tokio::join!(browser, receive);
            })
            .await
            .unwrap();
        }
    }

    #[test]
    fn renewal_keeps_or_rotates_refresh_without_losing_service() {
        let original = json!({"service":"xai","version":1,"client_id":"test","access":"old","expires":0,"refresh":"keep"});
        let mut grant = Grant::decode(&original.to_string(), OAuthService::Xai).unwrap();
        assert!(grant.due());
        grant
            .update(&json!({"access_token":"new","expires_in":3600}))
            .unwrap();
        assert!(!grant.due());
        assert_eq!(grant.refresh, "keep");
        grant
            .update(&json!({"access_token":"newer","refresh_token":"rotate","expires_in":100}))
            .unwrap();
        assert_eq!(grant.refresh, "rotate");
        assert!(
            grant
                .update(&json!({"access_token":"broken","expires_in":0}))
                .is_err()
        );
        assert_eq!(grant.access, "newer");
        assert!(Grant::decode(&grant.encode().unwrap(), OAuthService::Codex).is_err());
    }
}
