use super::*;
use crate::modules::ai::{
    domain::{OAuthService, ProviderOAuthRequest},
    message_links,
};
use crate::modules::mcp_plugins::oauth::LoopbackRoute;
use crate::tasks::{TaskRegistry, TaskState};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

pub(super) type ActiveLogin = (OAuthService, CancellationToken);

const ROUTER: &str = "https://openrouter.ai/api/v1";

fn failure(message: &str) -> AppErrorDto {
    AppErrorDto::new("ai.oauth_failed", message)
}
fn cancelled() -> AppErrorDto {
    AppErrorDto::new("ai.oauth_cancelled", "已取消授权")
}
fn expired() -> AppErrorDto {
    AppErrorDto::new("ai.oauth_expired", "授权已超时，请重新登录")
}

impl OAuthService {
    fn key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
            Self::Xai => "xai",
            Self::OpenRouter => "openrouter",
        }
    }

    pub(crate) fn api(self) -> (&'static str, AiApiFormat) {
        match self {
            Self::Codex => ("https://api.openai.com/v1", AiApiFormat::Responses),
            Self::Claude => (
                "https://api.anthropic.com/v1",
                AiApiFormat::AnthropicMessages,
            ),
            Self::Antigravity => (
                "https://cloudcode-pa.googleapis.com/v1internal",
                AiApiFormat::ChatCompletions,
            ),
            Self::Xai => (
                "https://cli-chat-proxy.grok.com/v1",
                AiApiFormat::ChatCompletions,
            ),
            Self::OpenRouter => (ROUTER, AiApiFormat::ChatCompletions),
        }
    }
}

fn checked_field<'a>(data: &'a Value, key: &str) -> AppResult<&'a str> {
    data[key]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| failure("授权响应缺少必要字段，请检查服务版本"))
}

// Auth responses may contain bearer tokens. Never log URLs, response bodies or reqwest errors.
async fn json_response(request: reqwest::RequestBuilder) -> AppResult<Value> {
    let response = request
        .timeout(MODEL_LIST_TIMEOUT)
        .send()
        .await
        .map_err(|_| failure("无法连接授权服务，请检查网络"))?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            401 | 403 => failure("授权服务拒绝访问，请核对账号权限"),
            404 => failure("授权接口不存在，请检查服务版本"),
            _ => failure("授权服务请求失败，请检查服务状态"),
        });
    }
    bounded_json(response).await
}
async fn bounded_json(mut response: reqwest::Response) -> AppResult<Value> {
    let mut data = Zeroizing::new(Vec::new());
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| failure("授权响应读取失败"))?
    {
        if data.len() + chunk.len() > MAX_MODEL_LIST_BYTES {
            return Err(failure("授权响应超过宿主读取预算"));
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| failure("授权服务响应格式无效"))
}

pub(super) fn catalog(
    mut body: Value,
    service: Option<OAuthService>,
) -> AppResult<FetchAiModelsResponse> {
    if service == Some(OAuthService::Codex)
        && let Some(models) = body["models"].as_array_mut()
    {
        models.retain(|v| v["visibility"] == "list");
        for model in models {
            model["id"] = model["slug"].take();
        }
    }
    parse_model_list(&body)
}

impl AiInvocationService {
    pub fn cancel_oauth(&self, id: &str) {
        if let Some((_, token)) = self.oauth_sessions.lock().get(id) {
            token.cancel()
        }
    }

    pub async fn authorize_provider(
        &self,
        request: ProviderOAuthRequest,
        tasks: &TaskRegistry,
        slots: Arc<Semaphore>,
        device: tauri::ipc::Channel<String>,
    ) -> AppResult<AiProvider> {
        self.authorize_provider_with_device(request, tasks, slots, move |code| {
            device.send(code).map_err(|_| cancelled())
        })
        .await
    }

    pub(crate) async fn authorize_provider_with_device(
        &self,
        mut request: ProviderOAuthRequest,
        tasks: &TaskRegistry,
        slots: Arc<Semaphore>,
        device: impl Fn(String) -> AppResult<()> + Sync,
    ) -> AppResult<AiProvider> {
        let session = uuid::Uuid::parse_str(&request.session_id)
            .map_err(|_| failure("无效授权会话"))?
            .to_string();
        let scoped = crate::modules::settings_operations::active_cancellation();
        let task = if scoped.is_some() {
            tasks.register_hosted("main", "ai.provider.oauth")
        } else {
            tasks.register("main", "ai.provider.oauth")
        };
        let cancel = scoped.as_ref().unwrap_or(&task.cancellation);
        {
            let mut active = self.oauth_sessions.lock();
            let target = request.service;
            if active.contains_key(&session)
                || active.len() >= MAX_CONCURRENT_AI_REQUESTS
                || active.values().any(|(owner, _)| *owner == target)
            {
                tasks.remove(&task.id);
                return Err(failure("已有授权正在进行，请等待或取消后重试"));
            }
            active.insert(session.clone(), (target, cancel.clone()));
        }
        tasks.set_state(&task.id, TaskState::Running);
        let result = self
            .login(
                &mut request,
                |url| message_links::open_link(url, slots),
                &device,
                cancel,
            )
            .await;
        self.oauth_sessions.lock().remove(&session);
        tasks.set_state(
            &task.id,
            if result.is_ok() {
                TaskState::Completed
            } else if cancel.is_cancelled() {
                TaskState::Cancelled
            } else {
                TaskState::Failed
            },
        );
        tasks.remove(&task.id);
        result
    }

    async fn login<F: std::future::Future<Output = AppResult<()>>>(
        &self,
        r: &mut ProviderOAuthRequest,
        open: impl FnOnce(String) -> F,
        device: &(impl Fn(String) -> AppResult<()> + Sync),
        cancel: &CancellationToken,
    ) -> AppResult<AiProvider> {
        let (base, format) = r.service.api();
        let (name, base) = normalize_provider_input(&r.name, base, None)?;
        let icon = normalize_icon(r.icon.take())?;
        let providers = self.repository.list_providers().await?;
        if providers
            .iter()
            .any(|p| Some(&p.id) != r.provider_id.as_ref() && p.name.eq_ignore_ascii_case(&name))
        {
            return Err(failure("供应商名称已存在"));
        }
        let current = if let Some(id) = &r.provider_id {
            Some(
                providers
                    .iter()
                    .find(|p| &p.id == id && p.oauth_service == Some(r.service))
                    .ok_or_else(|| failure("重新授权必须使用原服务"))?,
            )
        } else {
            None
        };
        let client = oauth_client()?;
        let pending = async {
            if r.service == OAuthService::OpenRouter {
                return router_login(&client, ROUTER, open, cancel).await;
            }
            let old = if let Some(p) = current.filter(|p| p.model_prefix.is_none()) {
                Some(self.repository.load_grant(p).await?)
            } else {
                None
            };
            let host = if r.service == OAuthService::Codex {
                self.repository.oauth_host().await?
            } else {
                String::new()
            };
            let grant = native::authorize(
                &client,
                r.service,
                old.as_ref(),
                &host,
                open,
                device,
                cancel,
            )
            .await?;
            grant.encode()
        };
        let secret = tokio::select! {
            biased;
            _=self.shutdown.cancelled()=>return Err(cancelled()),
            _=cancel.cancelled()=>return Err(cancelled()),
            result=pending=>result?,
        };
        if cancel.is_cancelled() || self.shutdown.is_cancelled() {
            return Err(cancelled());
        }
        if let Some(p) = current {
            self.repository
                .save_authorization(p, &name, icon.as_ref(), &base, format, &secret)
                .await
        } else {
            self.repository
                .insert_provider(
                    &name,
                    icon.as_ref(),
                    &base,
                    format,
                    &secret,
                    Some((r.service.key(), None)),
                )
                .await
        }
    }
}

pub(crate) fn oauth_client() -> AppResult<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|_| failure("无法初始化授权客户端"))
}
#[path = "antigravity_project.rs"]
mod antigravity_project;
#[path = "native_oauth.rs"]
pub(crate) mod native;

async fn router_login<F: std::future::Future<Output = AppResult<()>>>(
    client: &Client,
    base: &str,
    open: impl FnOnce(String) -> F,
    cancel: &CancellationToken,
) -> AppResult<Zeroizing<String>> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| failure("无法启动本机回调监听"))?;
    let address = listener
        .local_addr()
        .map_err(|_| failure("无法读取回调端口"))?;
    let state = uuid::Uuid::new_v4().simple().to_string();
    let verifier = Zeroizing::new(format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    ));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url =
        reqwest::Url::parse("https://openrouter.ai/auth").map_err(|_| failure("授权地址错误"))?;
    url.query_pairs_mut()
        .append_pair(
            "callback_url",
            &LoopbackRoute::Localhost.redirect(address.port()),
        )
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    open(url.to_string()).await?;
    let (callback, mut stream) = tokio::time::timeout(
        REQUEST_TIMEOUT,
        crate::modules::mcp_plugins::oauth::receive_loopback_callback(
            &listener,
            &state,
            cancel,
            LoopbackRoute::Localhost,
        ),
    )
    .await
    .map_err(|_| expired())?
    .map_err(|_| failure("授权回调连接失败"))?;
    drop(listener);
    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Type: text/plain\r\n\r\nReturn to Aier to check authorization.").await;
    drop(stream);
    let url = reqwest::Url::parse(&callback).map_err(|_| failure("回调格式无效"))?;
    let code = url
        .query_pairs()
        .find(|(k, _)| k == "code")
        .ok_or_else(|| failure("用户未同意授权"))?
        .1
        .into_owned();
    exchange_router(client, base, &code, &verifier).await
}

async fn exchange_router(
    client: &Client,
    base: &str,
    code: &str,
    verifier: &str,
) -> AppResult<Zeroizing<String>> {
    let mut body = json_response(
        client
            .post(format!("{base}/auth/keys"))
            .json(&json!({"code":code,"code_verifier":verifier,"code_challenge_method":"S256"})),
    )
    .await?;
    match body["key"].take() {
        Value::String(key) if !key.is_empty() => Ok(Zeroizing::new(key)),
        _ => Err(failure("OpenRouter 未返回有效凭据")),
    }
}

#[cfg(test)]
#[path = "provider_oauth_tests.rs"]
mod tests;

pub(super) fn auth(
    request: reqwest::RequestBuilder,
    c: &AiProviderCredentials,
) -> reqwest::RequestBuilder {
    if c.provider.oauth_service == Some(OAuthService::Xai) {
        return request
            .bearer_auth(c.api_key.as_str())
            .header("x-xai-token-auth", "xai-grok-cli");
    }
    if c.provider.oauth_service == Some(OAuthService::Claude) {
        request
            .bearer_auth(c.api_key.as_str())
            .header("anthropic-version", "2023-06-01")
            .header("anthropic-beta", "oauth-2025-04-20")
    } else {
        with_provider_auth(request, c.provider.api_format, c.api_key.as_str())
    }
}

pub(super) fn stream_auth(
    request: reqwest::RequestBuilder,
    c: &AiProviderCredentials,
    body: &Value,
) -> AppResult<reqwest::RequestBuilder> {
    let request = auth(request, c);
    // Grok routes by header and otherwise silently chooses its default model.
    if c.provider.oauth_service == Some(OAuthService::Xai) {
        let model = checked_field(body, "model")?;
        let header = reqwest::header::HeaderValue::from_str(model)
            .map_err(|_| AppErrorDto::new("ai.invalid_request", "xAI 模型 ID 无效"))?;
        return Ok(request.header("x-grok-model-override", header));
    }
    Ok(request)
}

pub(super) fn agent_connection(
    value: &mut Value,
    c: &AiProviderCredentials,
    grants: &mut HashMap<String, (String, OAuthService)>,
) {
    let Some(service) = c.provider.oauth_service else {
        return;
    };
    if service == OAuthService::OpenRouter {
        return;
    }
    let key = uuid::Uuid::new_v4().to_string();
    grants.insert(key.clone(), (c.provider.id.clone(), service));
    // The SDK requires an apiKey in its constructor. Only our transport resolves this per-run reference.
    value["apiKey"] = json!(key);
    value["oauth"] = json!({"service":service,"project":c.project});
}

impl AiInvocationService {
    pub(crate) async fn agent_access(
        &self,
        provider: &str,
        service: OAuthService,
    ) -> AppResult<Zeroizing<String>> {
        let c = self.repository.provider_credentials(provider).await?;
        if c.provider.oauth_service != Some(service) || c.provider.base_url != service.api().0 {
            return Err(failure("本轮模型授权已发生变化"));
        }
        Ok(c.api_key)
    }
}

pub(super) fn gemini_base(base: &str) -> &str {
    match base {
        "https://generativelanguage.googleapis.com" => {
            "https://generativelanguage.googleapis.com/v1beta"
        }
        _ => base,
    }
}

pub(super) fn prepare_stream(
    c: &AiProviderCredentials,
    endpoint: &mut String,
    body: &mut Value,
) -> AppResult<()> {
    if c.provider.api_format == AiApiFormat::Gemini {
        let id = checked_field(body, "model")?.trim_start_matches("models/");
        if id.is_empty() || id.contains(['/', '?', '#', '%', '\\']) || matches!(id, "." | "..") {
            return Err(AppErrorDto::new(
                "ai.invalid_model_id",
                "Gemini 模型 ID 无效",
            ));
        }
        *endpoint = format!(
            "{}/models/{id}:streamGenerateContent?alt=sse",
            gemini_base(&c.provider.base_url)
        );
        *body = google_request(body, "")?["request"].take();
        return Ok(());
    }
    match c.provider.oauth_service {
        Some(OAuthService::Codex) => {
            if body.get("store").is_some_and(|v| v != false) {
                return Err(AppErrorDto::new(
                    "ai.unsupported_parameter",
                    "ChatGPT 登录仅允许 store=false",
                ));
            }
            // Codex OAuth /v1/responses rejects bare string input; wrap it in the
            // canonical message item shape emitted by @langchain/openai.
            if let Some(input) = body.get_mut("input").filter(|v| v.is_string()) {
                let text = input.take();
                *input = json!([{
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": text }]
                }]);
            }
            body["store"] = json!(false);
            body["stream"] = json!(true);
        }
        Some(OAuthService::Antigravity) => {
            *endpoint = format!("{}:streamGenerateContent?alt=sse", c.provider.base_url);
            *body = google_request(
                body,
                c.project
                    .as_deref()
                    .ok_or_else(|| failure("缺少 Antigravity 项目"))?,
            )?;
        }
        _ => {}
    }
    Ok(())
}

pub(super) async fn google_catalog(
    client: &Client,
    c: &AiProviderCredentials,
) -> AppResult<FetchAiModelsResponse> {
    let data = json_response(
        client
            .post(format!("{}:fetchAvailableModels", c.provider.base_url))
            .bearer_auth(c.api_key.as_str())
            .json(&json!({"project":c.project})),
    )
    .await?;
    let models = data["models"]
        .as_object()
        .ok_or_else(|| failure("无法解析 Antigravity 模型目录"))?;
    parse_model_list(&json!({"data":models.keys().collect::<Vec<_>>() }))
}

fn google_request(body: &Value, project: &str) -> AppResult<Value> {
    let unsupported = || {
        AppErrorDto::new(
            "ai.unsupported_parameter",
            "当前请求包含 Google 无法转换的参数或消息类型",
        )
    };
    let messages = body["messages"].as_array().ok_or_else(unsupported)?;
    let mut contents = Vec::new();
    let mut system = Vec::new();
    for msg in messages {
        let mut parts = Vec::new();
        if msg["role"] == "tool" {
            contents.push(json!({"role":"user","parts":[{"functionResponse":{"name":"ask_user_question","response":{"result":msg["content"]}}}]}));
            continue;
        }
        if let Some(call) = msg.pointer("/tool_calls/0/function") {
            let args: Value =
                serde_json::from_str(call["arguments"].as_str().ok_or_else(unsupported)?)
                    .map_err(|_| unsupported())?;
            let mut part = json!({"functionCall":{"name":call["name"],"args":args}});
            if let Some(sig) = msg.get("thoughtSignature") {
                part["thoughtSignature"] = sig.clone();
            }
            parts.push(part);
        }
        match &msg["content"] {
            Value::String(v) => parts.push(json!({"text":v})),
            Value::Array(items) => {
                for item in items {
                    if let Some(text) = item["text"].as_str() {
                        parts.push(json!({"text":text}))
                    } else if let Some(image) = item
                        .pointer("/image_url/url")
                        .and_then(Value::as_str)
                        .and_then(|v| v.strip_prefix("data:"))
                        .and_then(|v| v.split_once(";base64,"))
                    {
                        parts.push(json!({"inlineData":{"mimeType":image.0,"data":image.1}}))
                    } else {
                        return Err(unsupported());
                    }
                }
            }
            _ => return Err(unsupported()),
        }
        let role = match msg["role"].as_str() {
            Some("system" | "developer") => {
                system.extend(parts);
                continue;
            }
            Some("assistant") => "model",
            Some("user") => "user",
            _ => return Err(unsupported()),
        };
        contents.push(json!({"role":role,"parts":parts}));
    }
    let mut request = json!({"contents":contents});
    if !system.is_empty() {
        request["systemInstruction"] = json!({"parts":system});
    }
    for (key, v) in body.as_object().ok_or_else(unsupported)? {
        let google = match key.as_str() {
            "model" | "stream" | "messages" | "stream_options" => continue,
            "tools" => {
                let functions = v.as_array().ok_or_else(unsupported)?.iter().map(|tool| {
                    let f = tool.get("function").ok_or_else(unsupported)?;
                    Ok(json!({"name":f["name"],"description":f["description"],"parametersJsonSchema":f["parameters"]}))
                }).collect::<AppResult<Vec<_>>>()?;
                request["tools"] = json!([{"functionDeclarations":functions}]);
                continue;
            }
            "tool_choice" => {
                let name = v
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .ok_or_else(unsupported)?;
                request["toolConfig"] =
                    json!({"functionCallingConfig":{"mode":"ANY","allowedFunctionNames":[name]}});
                continue;
            }
            "generationConfig" => continue,
            "safetySettings" | "cachedContent" => {
                request[key] = v.clone();
                continue;
            }
            "temperature" => "temperature",
            "top_p" => "topP",
            "top_k" => "topK",
            "max_tokens" | "max_completion_tokens" => "maxOutputTokens",
            "frequency_penalty" => "frequencyPenalty",
            "presence_penalty" => "presencePenalty",
            "seed" => "seed",
            "stop" => "stopSequences",
            _ => return Err(unsupported()),
        };
        request["generationConfig"][google] = v.clone();
    }
    if let Some(config) = body.get("generationConfig") {
        for (key, v) in config.as_object().ok_or_else(unsupported)? {
            request["generationConfig"][key] = v.clone();
        }
    }
    Ok(json!({
        "requestId": uuid::Uuid::new_v4().to_string(),
        "userAgent": "antigravity",
        "project": project,
        "model": body["model"],
        "request": request
    }))
}

pub(super) fn google_delta(value: &Value) -> AppResult<Value> {
    let candidate = &value["response"]["candidates"][0];
    let mut text = String::new();
    let mut thought = String::new();
    let mut calls = Vec::new();
    for part in candidate["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(call) = part.get("functionCall") {
            calls.push(json!({"index":calls.len(),"id":uuid::Uuid::new_v4().to_string(),"thoughtSignature":part["thoughtSignature"],"function":{"name":call["name"],"arguments":call["args"].to_string()}}));
        }
        if part["thought"] == true {
            thought.push_str(part["text"].as_str().unwrap_or_default());
        }
        if part["thought"] != true
            && let Some(v) = part["text"].as_str()
        {
            text.push_str(v)
        }
    }
    let reason = match candidate["finishReason"].as_str() {
        None => None,
        Some("STOP") => Some("stop"),
        Some("MAX_TOKENS") => Some("length"),
        Some(_) => return Err(failure("Google 未完成本次生成")),
    };
    let usage = &value["response"]["usageMetadata"];
    Ok(
        json!({"choices":[{"delta":{"content":text,"reasoning_content":thought,"tool_calls":calls},"finish_reason":reason}],"usage":{"prompt_tokens":usage["promptTokenCount"],"prompt_tokens_details":{"cached_tokens":usage["cachedContentTokenCount"]},"completion_tokens":usage["candidatesTokenCount"],"total_tokens":usage["totalTokenCount"]}}),
    )
}
