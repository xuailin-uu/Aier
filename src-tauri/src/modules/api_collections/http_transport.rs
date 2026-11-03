use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

use aho_corasick::{AhoCorasick, AhoCorasickKind, MatchKind};
use base64::Engine;
use reqwest::{
    Url,
    header::{HeaderMap, HeaderName, HeaderValue},
};

use super::{
    configuration::*,
    domain::error,
    http_domain::*,
    http_service::RunContext,
    protocol::{CollectionHttpMethod, validate_target},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::api_collection_repository::ApiCollectionRepository,
};

pub(super) struct PreparedHttp {
    pub url: Url,
    pub headers: HeaderMap,
    pub redactor: Option<AhoCorasick>,
    pub body: super::http_body::PreparedBody,
    pub settings: super::settings::CollectionRequestSettings,
    pub collection_id: String,
    pub sensitive: HashSet<String>,
    pub manual_http1: bool,
}
pub(super) struct ReceivedHttp {
    pub status: u16,
    pub protocol: String,
    pub headers: Vec<CollectionHttpHeader>,
    pub body: String,
    pub encoding: CollectionHttpBodyEncoding,
    pub truncated: bool,
    pub redacted: bool,
    pub note: Option<String>,
}

fn cancelled() -> AppErrorDto {
    error("request_cancelled", "请求已取消")
}

fn source_depth(
    configuration: &ResolvedCollectionConfiguration,
    source: &CollectionConfigSource,
) -> usize {
    configuration
        .revisions
        .iter()
        .position(|item| item.node_id == source.node_id)
        .unwrap_or(0)
}

/// Manual values at the same or a nearer scope override generated authorization.
fn use_authorization(
    configuration: &ResolvedCollectionConfiguration,
    key: &str,
    header: bool,
) -> bool {
    let Some(auth_source) = &configuration.authorization_source else {
        return false;
    };
    let depth = source_depth(configuration, auth_source);
    let rows = if header {
        &configuration.headers
    } else {
        &configuration.parameters
    };
    !rows.iter().any(|row| {
        (if header {
            row.key.eq_ignore_ascii_case(key)
        } else {
            row.key == key
        }) && source_depth(configuration, &row.source) >= depth
    })
}

pub(super) async fn prepare(
    repo: &ApiCollectionRepository,
    request: &StartCollectionHttpRequest,
    context: &Arc<RunContext>,
    variables: Option<super::environment::VariableResolver>,
) -> AppResult<PreparedHttp> {
    let preview = PreviewCollectionConfigurationRequest {
        node_id: request.node_id.clone(),
        expected_revision: request.expected_revision,
        configuration: request.configuration.clone(),
    };
    let (mut configuration, mut http, node) = if context.websocket {
        repo.resolve_ws_snapshot(preview, request.http.clone())
            .await?
    } else {
        repo.resolve_http_snapshot(preview, request.http.clone())
            .await?
    };
    let mut resolver = match variables {
        Some(resolver) => resolver,
        None => {
            repo.variable_resolver(configuration.environment_id.as_deref())
                .await?
        }
    };
    let request_url = request.url.clone();
    let (configuration, mut http, mut url, mut sensitive) = context
        .blocking(move || {
            resolver.seed_sensitive()?;
            let url = validate_target(&resolver.resolve(&request_url)?, false)?;
            for row in configuration
                .parameters
                .iter_mut()
                .chain(&mut configuration.headers)
            {
                row.key = resolver.resolve(&row.key)?;
                row.value = resolver.resolve(&row.value)?;
                if row.key.len() > 256
                    || row.key.chars().any(char::is_control)
                    || row.value.len() > MAX_VALUE_BYTES
                {
                    return Err(error("invalid_row", "变量展开后的键或值超过限制"));
                }
            }
            configuration.authorization.username =
                resolver.resolve(&configuration.authorization.username)?;
            configuration.authorization.key_name =
                resolver.resolve(&configuration.authorization.key_name)?;
            if let Some(secret) = &mut configuration.authorization.secret {
                *secret = resolver.resolve(secret)?;
            }
            for (_, code) in &mut configuration.scripts {
                *code = resolver.resolve(code)?;
                if code.len() > MAX_SCRIPT_BYTES || code.contains('\0') {
                    return Err(error(
                        "script_limit",
                        "变量展开后的脚本超过 256 KiB 或包含空字符",
                    ));
                }
            }
            let auth = &configuration.authorization;
            if auth.username.len() > 256
                || auth.username.contains(':')
                || auth.username.chars().any(char::is_control)
                || auth.key_name.len() > 256
                || auth.key_name.chars().any(char::is_control)
            {
                return Err(error("invalid_auth", "变量展开后的授权配置无效"));
            }
            for value in [
                &mut http.body.text.json,
                &mut http.body.text.text,
                &mut http.body.text.raw,
                &mut http.body.text.xml,
            ] {
                *value = resolver.resolve(value)?;
            }
            for row in &mut http.body.form_data {
                row.key = resolver.resolve(&row.key)?;
                row.value = resolver.resolve(&row.value)?;
            }
            for header in &mut http.default_headers {
                if let Some(value) = &mut header.value {
                    *value = resolver.resolve(value)?;
                }
            }
            // Any field containing protected environment values participates in existing redaction.
            for row in configuration
                .parameters
                .iter_mut()
                .chain(&mut configuration.headers)
            {
                row.secret |= resolver
                    .sensitive
                    .iter()
                    .any(|secret| row.value.contains(secret));
            }
            for row in &mut http.body.form_data {
                row.secret |= resolver
                    .sensitive
                    .iter()
                    .any(|secret| row.value.contains(secret));
            }
            http.validate()?;
            Ok((configuration, http, url, resolver.sensitive))
        })
        .await?;
    let settings = http.settings.clone();
    super::protocol::validate_capture_protocol(settings.protocol, settings.follow_debug)?;
    if settings.protocol == super::protocol::CollectionProtocol::Http3 && url.scheme() != "https" {
        return Err(error("protocol_requires_https", "HTTP/3 需要 HTTPS 地址"));
    }
    if context.cancel.is_cancelled() {
        return Err(cancelled());
    }
    let url_pairs: Vec<_> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let url_keys: HashSet<_> = url_pairs.iter().map(|(key, _)| key.as_str()).collect();
    let local_keys: HashSet<_> = configuration
        .parameters
        .iter()
        .filter(|row| row.source.node_id == request.node_id)
        .map(|row| row.key.as_str())
        .collect();
    let mut parameters: Vec<(String, String, bool)> = configuration
        .parameters
        .iter()
        .filter(|row| row.source.node_id != request.node_id && !url_keys.contains(row.key.as_str()))
        .map(|row| (row.key.clone(), row.value.clone(), row.secret))
        .collect();
    parameters.extend(
        url_pairs
            .iter()
            .filter(|(key, _)| !local_keys.contains(key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone(), sensitive_key(key))),
    );
    parameters.extend(
        configuration
            .parameters
            .iter()
            .filter(|row| row.source.node_id == request.node_id)
            .map(|row| (row.key.clone(), row.value.clone(), row.secret)),
    );
    let auth = &configuration.authorization;
    let auth_key = if auth.kind == CollectionAuthType::ApiKey {
        auth.key_name.as_str()
    } else {
        "authorization"
    };
    let auth_header = auth.kind != CollectionAuthType::ApiKey
        || auth.location == CollectionApiKeyLocation::Header;
    let url_auth_override = !auth_header && url_pairs.iter().any(|(key, _)| key == auth_key);
    let apply_auth = !url_auth_override
        && !matches!(
            auth.kind,
            CollectionAuthType::None | CollectionAuthType::Inherit
        )
        && use_authorization(&configuration, auth_key, auth_header);
    let mut headers = HeaderMap::new();
    for row in &configuration.headers {
        if super::http_body::managed_header(&row.key) {
            return Err(error(
                "managed_header",
                "Host、长度和代理/升级字段由发送端维护",
            ));
        }
        if apply_auth && auth_header && row.key.eq_ignore_ascii_case(auth_key) {
            continue;
        }
        let name = HeaderName::from_bytes(row.key.as_bytes())
            .map_err(|_| error("invalid_header", "请求头名称无效"))?;
        let mut value = HeaderValue::from_str(&row.value)
            .map_err(|_| error("invalid_header", "请求头值无效"))?;
        value.set_sensitive(row.secret || sensitive_key(&row.key));
        if value.is_sensitive() && !row.value.is_empty() {
            sensitive.insert(row.value.clone());
        }
        headers.append(name, value);
    }
    if apply_auth {
        let value = auth
            .secret
            .as_deref()
            .ok_or_else(|| error("authorization_incomplete", "请先填写授权凭据"))?;
        if value.is_empty() && auth.kind != CollectionAuthType::Basic {
            return Err(error("authorization_incomplete", "授权值不能为空"));
        }
        if !value.is_empty() {
            sensitive.insert(value.to_owned());
        }
        let value = match auth.kind {
            CollectionAuthType::Basic => {
                let encoded = base64::engine::general_purpose::STANDARD
                    .encode(format!("{}:{value}", auth.username));
                sensitive.insert(encoded.clone());
                format!("Basic {encoded}")
            }
            CollectionAuthType::Bearer => format!("Bearer {value}"),
            CollectionAuthType::ApiKey => {
                if auth.key_name.is_empty() {
                    return Err(error("authorization_incomplete", "请填写 API Key 名称"));
                }
                value.to_owned()
            }
            _ => return Err(error("invalid_auth", "授权配置无效")),
        };
        if auth_header {
            if super::http_body::managed_header(auth_key) {
                return Err(error(
                    "managed_header",
                    "授权名称不能使用 Host、长度、代理或升级字段",
                ));
            }
            let name = HeaderName::from_bytes(auth_key.as_bytes())
                .map_err(|_| error("invalid_header", "授权请求头名称无效"))?;
            let mut header = HeaderValue::from_str(&value)
                .map_err(|_| error("invalid_header", "授权请求头值无效"))?;
            header.set_sensitive(true);
            headers.insert(name, header);
            sensitive.insert(value);
        } else {
            parameters.retain(|(key, _, _)| key != auth_key);
            parameters.push((auth.key_name.clone(), value, true));
        }
    }
    super::python::execution::apply(
        request,
        &configuration.scripts,
        context,
        &mut url,
        &mut parameters,
        &mut headers,
        &mut http,
        &mut sensitive,
    )
    .await?;
    if context.websocket {
        if http.body.kind != super::body::CollectionBodyKind::None {
            return Err(error(
                "ws_handshake_body",
                "WebSocket 握手脚本不能设置 HTTP 请求体",
            ));
        }
        if headers
            .keys()
            .any(|name| super::websocket::managed_header(name.as_str()))
        {
            return Err(error(
                "ws_managed_header",
                "WebSocket 的连接、升级和握手标识由客户端生成",
            ));
        }
    }
    if settings.protocol == super::protocol::CollectionProtocol::Http3 && url.scheme() != "https" {
        return Err(error("protocol_requires_https", "HTTP/3 需要 HTTPS 地址"));
    }
    if parameters.len() > MAX_EFFECTIVE_ROWS {
        return Err(error(
            "effective_row_limit",
            "URL 与继承参数合计超过 512 项",
        ));
    }
    if request.method == CollectionHttpMethod::Connect && !parameters.is_empty() {
        return Err(error(
            "connect_parameters",
            "CONNECT 只发送主机和端口，不支持查询参数",
        ));
    }
    if request.method == CollectionHttpMethod::Connect {
        // CONNECT has no path; normalize it before hyper's warning can log user input.
        url.set_path("/");
    }
    url.set_query(None);
    if !parameters.is_empty() {
        url.query_pairs_mut()
            .extend_pairs(parameters.iter().map(|(key, value, _)| (key, value)));
        // The default empty-value policy omits '='; P6 exposes the corresponding setting.
        let query = url
            .query()
            .unwrap_or_default()
            .split('&')
            .map(|pair| {
                if settings.omit_empty_equals {
                    pair.strip_suffix('=').unwrap_or(pair)
                } else {
                    pair
                }
            })
            .collect::<Vec<_>>()
            .join("&");
        for ((_, value, secret), pair) in parameters.iter().zip(query.split('&')) {
            if *secret && !value.is_empty() {
                sensitive.insert(value.clone());
                if let Some((_, encoded)) = pair.split_once('=') {
                    sensitive.insert(encoded.to_owned());
                }
            }
        }
        url.set_query(Some(&query));
    }
    if url.as_str().len() > 32 * 1024 {
        return Err(error("url_limit", "拼接后的请求地址超过 32 KiB 上限"));
    }
    if settings.use_cookies
        && !headers.contains_key("cookie")
        && let Some(value) = repo.request_cookies(&node.collection_id, &url).await?
    {
        let mut header =
            HeaderValue::from_str(&value).map_err(|_| error("invalid_cookie", "Cookie 值无效"))?;
        header.set_sensitive(true);
        headers.insert("cookie", header);
        sensitive.insert(value);
    }
    for value in headers
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
    {
        for cookie in cookie::Cookie::split_parse(value).flatten() {
            if !cookie.value().is_empty() {
                sensitive.insert(cookie.value().to_owned());
            }
        }
    }
    if headers.get_all("authorization").iter().count() > 1 {
        return Err(error("invalid_header", "Authorization 请求头只能有一项"));
    }
    if request.method == CollectionHttpMethod::Trace
        && headers
            .iter()
            .any(|(name, value)| value.is_sensitive() || sensitive_key(name.as_str()))
    {
        return Err(error(
            "trace_credentials",
            "TRACE 不允许携带授权或 Cookie 等敏感请求头",
        ));
    }
    let manual_http1 = headers
        .keys()
        .any(|name| matches!(name.as_str(), "connection" | "keep-alive"))
        || headers
            .get_all("te")
            .iter()
            .any(|value| value.as_bytes() != b"trailers");
    if manual_http1
        && matches!(
            settings.protocol,
            super::protocol::CollectionProtocol::Http2 | super::protocol::CollectionProtocol::Http3
        )
    {
        return Err(error(
            "protocol_header",
            "自定义 Connection 等字段仅支持 HTTP/1.1，请移除该字段或调整协议",
        ));
    }
    let save_history = settings.save_history;
    let request_method = request.method;
    let mut headers = headers;
    let body = context
        .blocking(move || {
            let preview = if save_history {
                super::history::body_preview(&http.body)
            } else {
                (String::new(), false)
            };
            let body =
                super::http_body::prepare_body(http, request_method, &mut headers, &mut sensitive)?;
            Ok((body, headers, sensitive, preview))
        })
        .await?;
    let (body, headers, sensitive, history_preview) = body;
    let bytes: usize = headers
        .iter()
        .map(|(key, value)| key.as_str().len() + value.as_bytes().len())
        .sum();
    // Reserve the transport-derived Host, length and multipart type, including
    // their names/values; these must also stay within the final wire budget.
    if headers.len() + 3 > MAX_HTTP_HEADERS
        || bytes + 512 + url.host_str().map_or(0, str::len) > MAX_HTTP_HEADER_BYTES
    {
        return Err(error("header_limit", "有效请求头超过 128 项或 32 KiB 上限"));
    }
    let patterns = sensitive.clone();
    let redactor = context.blocking(move || build_redactor(patterns)).await?;
    let (redactor, history_preview) = context
        .blocking(move || {
            let (bytes, _, more) = redact(
                history_preview.0.as_bytes(),
                redactor.as_ref(),
                super::history::MAX_HISTORY_REQUEST_PREVIEW,
            );
            Ok((
                redactor,
                (
                    String::from_utf8_lossy(&bytes).into_owned(),
                    history_preview.1 || more,
                ),
            ))
        })
        .await?;
    if save_history {
        let (public_bytes, masked, _) = redact(url.as_str().as_bytes(), redactor.as_ref(), 32768);
        let public_url = super::history::public_url(&String::from_utf8_lossy(&public_bytes));
        let safe_suggestion = !masked && !url.query_pairs().any(|(key, _)| sensitive_key(&key));
        *context.history.lock() = Some(super::history::HistoryDraft {
            collection_id: node.collection_id.clone(),
            node_id: node.id,
            name: node.name,
            payload: super::history::StoredHistory {
                schema_version: 1,
                request_url: url.to_string(),
                public_request_url: public_url,
                suggestion_url: safe_suggestion.then(|| url.to_string()),
                request_headers: Vec::new(),
                request_body: history_preview.0,
                request_truncated: history_preview.1,
                response_headers: Vec::new(),
                response_body: String::new(),
                response_encoding: CollectionHttpBodyEncoding::Text,
                response_truncated: false,
                failure: None,
            },
        });
    }

    Ok(PreparedHttp {
        url,
        headers,
        redactor,
        body,
        settings,
        collection_id: node.collection_id,
        sensitive,
        manual_http1,
    })
}

pub(crate) fn build_redactor(mut sensitive: HashSet<String>) -> AppResult<Option<AhoCorasick>> {
    if sensitive.is_empty() {
        return Ok(None);
    }
    if sensitive.len() > 1200 || sensitive.iter().map(String::len).sum::<usize>() > 128 * 1024 {
        return Err(error("redaction_limit", "敏感值匹配数据超过上限"));
    }
    // JSON APIs commonly echo escaped strings instead of literal credential bytes.
    let escaped: Vec<_> = sensitive
        .iter()
        .filter_map(|value| {
            let json = serde_json::to_string(value).ok()?;
            let encoded = &json[1..json.len() - 1];
            (encoded != value).then(|| encoded.to_owned())
        })
        .collect();
    sensitive.extend(escaped);
    if sensitive.len() > 1200 || sensitive.iter().map(String::len).sum::<usize>() > 128 * 1024 {
        return Err(error("redaction_limit", "敏感值匹配数据超过上限"));
    }
    let matcher = AhoCorasick::builder()
        .kind(Some(AhoCorasickKind::NoncontiguousNFA))
        .match_kind(MatchKind::LeftmostLongest)
        .build(sensitive.iter())
        .map_err(|_| error("redaction_failed", "无法准备响应敏感值隐藏"))?;
    if matcher.memory_usage() > 8 * 1024 * 1024 {
        return Err(error("redaction_limit", "敏感值匹配器超过 8 MiB 上限"));
    }
    Ok(Some(matcher))
}

fn network_error(cause: reqwest::Error) -> AppErrorDto {
    let mut source = std::error::Error::source(&cause);
    for _ in 0..8 {
        let Some(current) = source else {
            break;
        };
        if let Some(app) = current.downcast_ref::<AppErrorDto>() {
            return app.clone();
        }
        source = current.source();
    }
    // reqwest errors can contain credential-bearing URLs: never log or expose them.
    if cause.is_timeout() {
        error("request_timeout", "请求超过时间限制").retryable()
    } else if cause.is_decode() {
        error(
            "response_decode_failed",
            "响应压缩内容无法解码，请检查服务器的 Content-Encoding",
        )
    } else if cause.is_connect() {
        error("connection_failed", "无法连接目标服务器").retryable()
    } else {
        error("request_failed", "请求发送或响应读取失败").retryable()
    }
}

pub(crate) fn redact(
    bytes: &[u8],
    matcher: Option<&AhoCorasick>,
    limit: usize,
) -> (Vec<u8>, bool, bool) {
    // Bound source and output independently: shortening earlier secrets must not
    // pull an incomplete secret from the lookahead into the public preview.
    let source_limit = bytes.len().min(limit);
    let mut result = Vec::with_capacity(source_limit);
    let mut offset = 0;
    let mut masked = false;
    let mut truncated = bytes.len() > source_limit;
    if let Some(matcher) = matcher {
        for found in matcher.find_iter(bytes) {
            if found.start() >= source_limit {
                break;
            }
            for chunk in [&bytes[offset..found.start()], b"<redacted>".as_slice()] {
                let available = limit.saturating_sub(result.len());
                result.extend_from_slice(&chunk[..chunk.len().min(available)]);
                truncated |= available < chunk.len();
            }
            masked = true;
            offset = found.end();
            if offset >= source_limit || result.len() >= limit {
                break;
            }
        }
    }
    if offset < source_limit {
        let tail = &bytes[offset..source_limit];
        let available = limit.saturating_sub(result.len());
        result.extend_from_slice(&tail[..tail.len().min(available)]);
        truncated |= tail.len() > available;
    }
    (result, masked, truncated)
}

pub(super) async fn execute(
    request: &StartCollectionHttpRequest,
    prepared: PreparedHttp,
    context: &Arc<RunContext>,
    repo: &ApiCollectionRepository,
) -> AppResult<ReceivedHttp> {
    let PreparedHttp {
        url,
        headers: request_headers,
        mut redactor,
        body,
        settings,
        collection_id,
        mut sensitive,
        manual_http1,
    } = prepared;
    let route = context
        .service
        .route(
            &url,
            &settings,
            &request.node_id,
            &request.execution_id,
            request.method == CollectionHttpMethod::Connect,
            redactor.clone().map(Arc::new),
        )
        .await?;
    let capture_stopped = route
        .as_ref()
        .map(|route| route.cancel.clone())
        .unwrap_or_default();
    *context.route.lock() = route;
    let timeout = context.timeout;

    let decode = request_headers.contains_key("accept-encoding");
    let client = context
        .blocking(move || {
            reqwest::Client::builder()
                .no_proxy()
                .http1_only()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(10).min(timeout))
                .timeout(timeout)
                .pool_max_idle_per_host(0)
                .pool_idle_timeout(Duration::from_secs(15))
                .build()
                .map_err(|_| error("client_failed", "无法初始化请求客户端"))
        })
        .await?;
    if context.cancel.is_cancelled() {
        return Err(cancelled());
    }
    let response_url = url.clone();
    let builder = body
        .apply(
            client
                .request(request.method.wire_method(), url)
                .headers(request_headers),
            context,
        )
        .await?;
    context.update(|meta| meta.state = CollectionHttpState::Sending);
    let network = async {
        let mut response = super::http_connection::send(
            builder.build().map_err(network_error)?,
            context,
            super::http_connection::Options {
                protocol: settings.protocol,
                verify_ssl: settings.verify_ssl,
                manual_http1,
            },
            decode,
            redactor.as_ref(),
        )
        .await?;
        let status = response.status().as_u16();
        let protocol = format!("{:?}", response.version());
        let bytes: usize = response
            .headers()
            .iter()
            .map(|(key, value)| key.as_str().len() + value.as_bytes().len())
            .sum();
        if response.headers().len() > MAX_HTTP_HEADERS || bytes > MAX_HTTP_HEADER_BYTES {
            return Err(error(
                "response_header_limit",
                "响应头超过 128 项或 32 KiB 上限",
            ));
        }
        let headers: Vec<_> = response
            .headers()
            .iter()
            .map(|(name, value)| CollectionHttpHeader {
                name: name.as_str().into(),
                value: String::from_utf8_lossy(value.as_bytes()).into_owned(),
            })
            .collect();
        let cookies: Vec<String> = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_owned))
            .collect();
        let mut added = false;
        for raw in &cookies {
            if let Ok(cookie) = cookie::Cookie::parse(raw.clone())
                && !cookie.value().is_empty()
            {
                added |= sensitive.insert(cookie.value().to_owned());
            }
        }
        if added {
            drop(redactor.take());
            let patterns = sensitive.clone();
            redactor = context.blocking(move || build_redactor(patterns)).await?;
        }
        if settings.use_cookies
            && repo
                .store_cookies(&collection_id, &response_url, cookies)
                .await
                .is_err()
        {
            *context.warning.lock() = Some(error(
                "cookie_save_failed",
                "已收到响应，但 Cookie 保存失败",
            ));
        }
        let preview_limit =
            MAX_HTTP_PREVIEW_BYTES + redactor.as_ref().map_or(0, AhoCorasick::max_pattern_len);
        context.update(|meta| {
            meta.state = CollectionHttpState::Receiving;
            meta.status = Some(status);
            meta.protocol = Some(protocol.clone());
        });
        let mut preview = Vec::new();
        let mut total = 0usize;
        let mut last_notice = Instant::now();
        if request.method != CollectionHttpMethod::Connect {
            while let Some(chunk) = response.chunk().await.map_err(network_error)? {
                total = total
                    .checked_add(chunk.len())
                    .ok_or_else(|| error("response_limit", "响应大小超过上限"))?;
                if total > MAX_HTTP_READ_BYTES {
                    return Err(error("response_limit", "响应超过 16 MiB 读取上限"));
                }
                let count = chunk.len().min(preview_limit.saturating_sub(preview.len()));
                preview.extend_from_slice(&chunk[..count]);
                if last_notice.elapsed() >= Duration::from_millis(100) {
                    context.update(|meta| meta.received_bytes = total as u32);
                    last_notice = Instant::now();
                }
            }
        }
        drop(response);
        context.update(|meta| meta.received_bytes = total as u32);
        Ok((status, protocol, headers, preview, total))
    };
    let remaining = context.timeout.saturating_sub(context.started.elapsed());
    let result = tokio::select! {biased;_ = context.cancel.cancelled()=>Err(cancelled()),_ = capture_stopped.cancelled()=>Err(error("capture_stopped", "调试捕获已停止，请求已结束")),result=tokio::time::timeout(remaining,network)=>result.unwrap_or_else(|_|Err(error("request_timeout","请求超过时间限制").retryable())),};
    drop(client);
    let (status, protocol, headers, preview, total) = result?;
    let connect = request.method == CollectionHttpMethod::Connect;
    context
        .blocking(move || {
            let controls = |text: &str| {
                text.chars()
                    .any(|value| value.is_control() && !matches!(value, '\n' | '\r' | '\t'))
            };
            let binary = headers.iter().any(|header| {
                header.name.eq_ignore_ascii_case("content-type")
                    && (header.value.starts_with("image/")
                        || header.value.starts_with("audio/")
                        || header.value.starts_with("video/")
                        || header.value.starts_with("application/octet-stream"))
            }) || match std::str::from_utf8(&preview) {
                Ok(text) => controls(text),
                Err(cause) => {
                    cause.error_len().is_some()
                        || std::str::from_utf8(&preview[..cause.valid_up_to()]).is_ok_and(controls)
                }
            };
            let limit = if binary {
                MAX_HTTP_PREVIEW_BYTES / 2
            } else {
                MAX_HTTP_PREVIEW_BYTES
            };
            let (mut public, mut redacted, more) = redact(&preview, redactor.as_ref(), limit);
            let body = if binary {
                {
                    let digits = b"0123456789ABCDEF";
                    let mut text = String::with_capacity(public.len() * 2);
                    for value in &public {
                        text.push(digits[usize::from(value >> 4)] as char);
                        text.push(digits[usize::from(value & 15)] as char);
                    }
                    text
                }
            } else {
                loop {
                    match std::str::from_utf8(&public) {
                        Ok(text) => break text.to_owned(),
                        Err(cause) if cause.error_len().is_none() => {
                            public.truncate(cause.valid_up_to());
                        }
                        Err(_) => return Err(error("response_encoding", "响应文本编码无效")),
                    }
                }
            };
            let headers = headers
                .into_iter()
                .map(|mut header| {
                    if sensitive_key(&header.name) {
                        header.value = "<redacted>".into();
                        redacted = true;
                    } else {
                        let (bytes, masked, _) = redact(
                            header.value.as_bytes(),
                            redactor.as_ref(),
                            MAX_HTTP_HEADER_BYTES,
                        );
                        header.value = String::from_utf8_lossy(&bytes).into_owned();
                        redacted |= masked;
                    }
                    header
                })
                .collect();
            Ok(ReceivedHttp {
                status,
                protocol,
                headers,
                body,
                encoding: if binary {
                    CollectionHttpBodyEncoding::Hex
                } else {
                    CollectionHttpBodyEncoding::Text
                },
                truncated: total > preview.len() || more,
                redacted,
                note: connect.then(|| "CONNECT 握手完成，连接已关闭。".into()),
            })
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shrinking_masks_never_expose_a_partial_secret_in_lookahead() {
        let secret = "credential-that-crosses-the-input-boundary";
        let matcher = build_redactor(HashSet::from([secret.to_owned()]))
            .unwrap()
            .unwrap();
        let mut bytes = secret.as_bytes().repeat(3);
        bytes.resize(150, b'x');
        bytes.extend_from_slice(&secret.as_bytes()[..12]);
        let (public, masked, more) = redact(&bytes, Some(&matcher), 150);
        assert!(masked && more);
        assert!(!String::from_utf8(public).unwrap().contains("credential"));
        let mut bytes = vec![b'x'; 145];
        bytes.extend_from_slice(secret.as_bytes());
        let (public, masked, more) = redact(&bytes, Some(&matcher), 150);
        assert!(masked && more);
        assert!(!String::from_utf8(public).unwrap().contains("crede"));
    }
}
