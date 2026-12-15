use std::{
    collections::{BTreeMap, HashSet},
    io,
    net::{IpAddr, SocketAddr},
    path::{Component, Path},
    sync::Arc,
    time::Duration,
};

use chrono::{Duration as ChronoDuration, Utc};
use reqwest::{Url, redirect::Policy};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::domain::{
    MAX_CONFIG_FIELDS, MAX_FIELD_VALUE_BYTES, MAX_STORED_ARGUMENTS, MAX_STORED_ENVIRONMENT,
    ManualMcpInstallConfig, ManualMcpInstallRequest, McpConfigField, McpConfigFieldKind,
    McpInstallKind, McpInstallOption, McpInstallPlan, McpInstallTarget, McpPluginPathKind,
    McpPluginSource, McpTransportKind, StoredArgument, StoredHeader,
};
use crate::error::{AppErrorDto, AppResult};

const REGISTRY_URL: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";
const LOBE_DETAIL_BASE: &str = "https://market.lobehub.com/api/v1/plugins/";
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct McpInstallResolver {
    client: reqwest::Client,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedInstallPlan {
    pub public: McpInstallPlan,
    pub options: BTreeMap<String, ResolvedInstallOption>,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedInstallOption {
    pub public: McpInstallOption,
    pub launch: ResolvedLaunch,
}

#[derive(Clone, Debug)]
pub(crate) enum ResolvedLaunch {
    Remote {
        url: String,
        headers: BTreeMap<String, StoredHeader>,
    },
    Npm {
        package: String,
        version: String,
        entry: Option<String>,
        args: Vec<StoredArgument>,
        environment: BTreeMap<String, String>,
    },
    Mcpb {
        url: String,
        sha256: String,
        args: Vec<StoredArgument>,
        environment: BTreeMap<String, String>,
    },
    Docker {
        image: String,
        runtime_args: Vec<StoredArgument>,
        package_args: Vec<StoredArgument>,
        environment: BTreeMap<String, String>,
    },
}

type NormalizedLobeDocker = (
    String,
    Vec<StoredArgument>,
    BTreeMap<String, String>,
    Vec<McpConfigField>,
);

struct PlanMetadata {
    market_identifier: String,
    canonical_name: String,
    name: String,
    description: String,
    icon: Option<String>,
    source: McpPluginSource,
    repository_url: Option<String>,
}

struct ConfigFieldDefinition<'a> {
    id: String,
    label: String,
    description: Option<&'a str>,
    required: bool,
    secret: bool,
    advanced: bool,
    default_value: Option<String>,
    choices: Vec<String>,
    format: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PublicOnlyDnsResolver;

impl reqwest::dns::Resolve for PublicOnlyDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            if blocked_host_literal(&host) {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "restricted network destination",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let addresses = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)?
                .collect::<Vec<_>>();
            let addresses = approved_remote_addresses(addresses);
            if addresses.is_empty() {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "restricted network destination",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

impl McpInstallTarget {
    pub(super) fn storage_identifier(&self) -> AppResult<String> {
        // A leading hyphen is reserved by the existing market identifier validator.
        let (namespace, identity) = match self {
            Self::Market {
                market_identifier, ..
            } => {
                validate_market_identifier(market_identifier)?;
                return Ok(market_identifier.clone());
            }
            Self::Registry { registry_name } => {
                if registry_name.len() > 256
                    || !registry_name.contains('/')
                    || !registry_name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
                {
                    return Err(super::domain::invalid_request("请指定完整注册表名称"));
                }
                ("registry", registry_name.clone())
            }
            Self::Manifest { manifest_url } => {
                if manifest_url.len() > 4096 || manifest_url.contains('?') {
                    return Err(super::domain::invalid_request(
                        "清单需要不含凭据的公开 HTTPS 地址",
                    ));
                }
                validate_download_url(manifest_url)?;
                ("manifest", manifest_url.clone())
            }
            Self::Direct { direct } => match &direct.config {
                ManualMcpInstallConfig::Npm { package, .. } => ("direct", format!("npm:{package}")),
                ManualMcpInstallConfig::Remote { url, .. } => ("direct", format!("remote:{url}")),
            },
        };
        Ok(format!(
            "-{namespace}-{:x}",
            Sha256::digest(identity.as_bytes())
        ))
    }
}

impl McpInstallResolver {
    pub fn new() -> AppResult<Self> {
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .dns_resolver(Arc::new(PublicOnlyDnsResolver))
            .user_agent(concat!(
                "Developer-Toolbox-MCP-Installer/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|_| resolver_error("client_failed", "无法初始化 MCP 安装解析器"))?;
        Ok(Self { client })
    }

    pub(super) async fn resolve_target(
        &self,
        key: &str,
        target: McpInstallTarget,
        cancellation: &CancellationToken,
    ) -> AppResult<ResolvedInstallPlan> {
        match target {
            McpInstallTarget::Market {
                manual: Some(manual),
                ..
            }
            | McpInstallTarget::Direct { direct: manual } => resolve_manual_install(key, manual),
            McpInstallTarget::Market { manual: None, .. } => {
                self.resolve_lobehub(key, cancellation).await
            }
            McpInstallTarget::Manifest { manifest_url } => {
                self.resolve_manifest(key, &manifest_url, cancellation)
                    .await
            }
            McpInstallTarget::Registry { registry_name } => {
                self.resolve_registry(key, &registry_name, cancellation)
                    .await
            }
        }
    }

    pub async fn resolve_lobehub(
        &self,
        market_identifier: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<ResolvedInstallPlan> {
        validate_market_identifier(market_identifier)?;
        let lobe = self
            .fetch_lobe_detail(market_identifier, cancellation)
            .await?;
        let repository_url = lobe
            .pointer("/github/url")
            .and_then(Value::as_str)
            .and_then(normalize_repository_url);
        let curated_name = curated_canonical_name(market_identifier, repository_url.as_deref());

        match self
            .find_official_server(curated_name, repository_url.as_deref(), cancellation)
            .await
        {
            Ok(Some(server)) => match parse_official(market_identifier, &lobe, server) {
                Ok(plan) => return Ok(plan),
                Err(error) => {
                    tracing::warn!(
                        error_code = %error.code,
                        "Official Registry manifest was unusable; trying curated fallback"
                    );
                }
            },
            Ok(None) => {}
            Err(error) if error.code == "mcp_plugin.cancelled" => return Err(error),
            Err(error) => {
                tracing::warn!(
                    error_code = %error.code,
                    "Official Registry lookup failed; trying bounded LobeHub fallback"
                );
            }
        }
        if let Some(canonical_name) = curated_name
            && let Some(plan) = curated_fallback_plan(market_identifier, &lobe, canonical_name)?
        {
            return Ok(plan);
        }
        parse_lobehub_fallback(market_identifier, lobe)
    }

    async fn fetch_lobe_detail(
        &self,
        identifier: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<Value> {
        let url = Url::parse(LOBE_DETAIL_BASE)
            .and_then(|base| base.join(identifier))
            .map_err(|_| resolver_error("invalid_market_data", "市场服务地址无效"))?;
        self.get_bounded_json(url, &[("locale", "zh-CN")], cancellation)
            .await
    }

    async fn find_official_server(
        &self,
        canonical_name: Option<&str>,
        repository_url: Option<&str>,
        cancellation: &CancellationToken,
    ) -> AppResult<Option<Value>> {
        let query = canonical_name
            .map(str::to_owned)
            .or_else(|| repository_url.and_then(repository_slug))
            .unwrap_or_default();
        if query.is_empty() {
            return Ok(None);
        }
        let url = Url::parse(REGISTRY_URL)
            .map_err(|_| resolver_error("registry_unavailable", "Official Registry 地址无效"))?;
        let response = self
            .get_bounded_json(
                url,
                &[
                    ("search", query.as_str()),
                    ("version", "latest"),
                    ("limit", "100"),
                ],
                cancellation,
            )
            .await?;
        let entries = response
            .get("servers")
            .and_then(Value::as_array)
            .ok_or_else(|| resolver_error("registry_invalid", "Official Registry 返回无效数据"))?;
        let normalized_repo = repository_url.and_then(normalize_repository_url);
        let mut matches = entries.iter().filter_map(|entry| {
            let server = entry.get("server")?;
            let status = entry
                .pointer("/_meta/io.modelcontextprotocol.registry~1official/status")
                .and_then(Value::as_str);
            if status != Some("active") {
                return None;
            }
            let name_matches = canonical_name
                .is_some_and(|name| server.get("name").and_then(Value::as_str) == Some(name));
            let repo_matches = normalized_repo.as_deref().is_some_and(|expected| {
                server
                    .pointer("/repository/url")
                    .and_then(Value::as_str)
                    .and_then(normalize_repository_url)
                    .as_deref()
                    == Some(expected)
            });
            let identity_matches = if canonical_name.is_some() {
                name_matches
            } else {
                repo_matches
            };
            identity_matches.then(|| server.clone())
        });
        let first = matches.next();
        if first.is_some() && matches.next().is_some() && canonical_name.is_none() {
            return Err(resolver_error(
                "registry_ambiguous",
                "Official Registry 中存在多个同仓库服务，无法安全自动选择",
            ));
        }
        Ok(first)
    }

    pub(super) async fn search_registry(
        &self,
        query: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<Vec<Value>> {
        let url = Url::parse(REGISTRY_URL)
            .map_err(|_| resolver_error("registry_unavailable", "注册表地址无效"))?;
        let response = self
            .get_bounded_json(
                url,
                &[("search", query), ("version", "latest"), ("limit", "12")],
                cancellation,
            )
            .await?;
        let entries = response["servers"]
            .as_array()
            .ok_or_else(|| resolver_error("registry_invalid", "注册表返回格式无效"))?;
        Ok(entries.iter().take(12).filter_map(|entry| {
            if entry.pointer("/_meta/io.modelcontextprotocol.registry~1official/status")?.as_str()? != "active" { return None; }
            let server = &entry["server"];
            Some(serde_json::json!({
                "registryName": required_text(server, "name", 512).ok()?,
                "version": required_text(server, "version", 128).ok()?,
                "description": server["description"].as_str().unwrap_or_default().chars().take(256).collect::<String>()
            }))
        }).collect())
    }

    pub(super) async fn resolve_registry(
        &self,
        key: &str,
        name: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<ResolvedInstallPlan> {
        let mut url = Url::parse(REGISTRY_URL)
            .map_err(|_| resolver_error("registry_unavailable", "注册表地址无效"))?;
        url.path_segments_mut()
            .map_err(|_| resolver_error("registry_unavailable", "注册表地址无效"))?
            .extend([name, "versions", "latest"]);
        let mut entry = self.get_bounded_json(url, &[], cancellation).await?;
        if entry
            .pointer("/_meta/io.modelcontextprotocol.registry~1official/status")
            .and_then(Value::as_str)
            != Some("active")
            || entry.pointer("/server/name").and_then(Value::as_str) != Some(name)
        {
            return Err(resolver_error(
                "registry_invalid",
                "注册表条目与请求的服务不匹配或已停用",
            ));
        }
        parse_official(key, &Value::Null, entry["server"].take())
    }

    pub(super) async fn resolve_manifest(
        &self,
        key: &str,
        url: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<ResolvedInstallPlan> {
        validate_download_url(url)?;
        let url =
            Url::parse(url).map_err(|_| resolver_error("remote_url_invalid", "清单地址无效"))?;
        let server = self.get_bounded_json(url, &[], cancellation).await?;
        parse_server_manifest(key, &Value::Null, server, McpPluginSource::Direct)
    }

    async fn get_bounded_json(
        &self,
        url: Url,
        query: &[(&str, &str)],
        cancellation: &CancellationToken,
    ) -> AppResult<Value> {
        #[cfg(test)]
        if let Ok(entry) = super::install_matrix::REGISTRY.try_with(Clone::clone) {
            assert_eq!(url.host_str(), Some("registry.modelcontextprotocol.io"));
            return Ok(entry);
        }
        let request = self.client.get(url).query(query);
        let response = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(cancelled()),
            result = request.send() => result.map_err(|error| {
                tracing::warn!(
                    is_connect = error.is_connect(),
                    is_timeout = error.is_timeout(),
                    "failed to read MCP install manifest"
                );
                resolver_error("network_failed", "无法读取 MCP 安装清单").retryable()
            })?,
        };
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(resolver_error("not_found", "未找到指定的 MCP 安装清单"));
        }
        if response.status().is_redirection() || !response.status().is_success() {
            return Err(resolver_error("network_failed", "无法读取 MCP 安装清单"));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_MANIFEST_BYTES as u64)
        {
            return Err(resolver_error(
                "manifest_too_large",
                "MCP 安装清单超过大小上限",
            ));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                result = response.chunk() => result.map_err(|_| resolver_error("network_failed", "无法读取 MCP 安装清单"))?,
            };
            let Some(chunk) = chunk else { break };
            if bytes.len().saturating_add(chunk.len()) > MAX_MANIFEST_BYTES {
                return Err(resolver_error(
                    "manifest_too_large",
                    "MCP 安装清单超过大小上限",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| resolver_error("manifest_invalid", "MCP 安装清单格式无效"))
    }
}

pub(crate) fn resolve_manual_install(
    market_identifier: &str,
    request: ManualMcpInstallRequest,
) -> AppResult<ResolvedInstallPlan> {
    let direct = market_identifier.starts_with("-direct-");
    if !direct {
        validate_market_identifier(market_identifier)?;
    }
    let identity = match &request.config {
        ManualMcpInstallConfig::Npm { package, .. } => format!("npm/{package}"),
        ManualMcpInstallConfig::Remote { url, .. } => format!(
            "https/{}",
            Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default()
        ),
    };
    let name = request.display_name.trim();
    if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
        return Err(resolver_error("invalid_request", "请填写有效的插件名称"));
    }
    let mut fields = Vec::new();
    let option = match request.config {
        ManualMcpInstallConfig::Npm {
            package,
            version,
            entry,
            args,
            environment_names,
        } => {
            validate_npm_package(&package)?;
            validate_exact_version(&version)?;
            let entry = validate_manual_npm_entry(entry)?;
            validate_npm_version(&version)?;
            if args.len() >= MAX_STORED_ARGUMENTS
                || environment_names.len() > MAX_STORED_ENVIRONMENT
            {
                return Err(resolver_error(
                    "field_limit",
                    "MCP 参数或环境变量超过数量上限",
                ));
            }
            let mut environment = BTreeMap::new();
            for id in environment_names {
                validate_environment_name(&id)?;
                if environment
                    .insert(id.clone(), format!("{{{id}}}"))
                    .is_some()
                {
                    return Err(resolver_error("field_invalid", "MCP 环境变量名称重复"));
                }
                fields.push(manual_secret_field(&id, &id));
            }
            let mut arguments = Vec::new();
            for value in args {
                if value.len() > 4096 || value.chars().any(char::is_control) {
                    return Err(resolver_error("command_invalid", "MCP 启动参数无效"));
                }
                let ids = placeholders(&value)?;
                for id in &ids {
                    if !fields.iter().any(|field| field.id == *id) {
                        fields.push(manual_secret_field(id, id));
                    }
                }
                arguments.push(StoredArgument {
                    value,
                    include_if: ids,
                });
            }
            deduplicate_fields(&mut fields)?;
            ResolvedInstallOption {
                public: McpInstallOption {
                    id: "manual-npm".into(),
                    label: "本地 npm（自动安装）".into(),
                    install_kind: McpInstallKind::Npm,
                    transport: McpTransportKind::Stdio,
                    version: version.clone(),
                    recommended: true,
                    compatibility_mode: false,
                    oauth_supported: false,
                    fields,
                },
                launch: ResolvedLaunch::Npm {
                    package,
                    version,
                    entry,
                    args: arguments,
                    environment,
                },
            }
        }
        ManualMcpInstallConfig::Remote {
            url,
            transport,
            header_names,
        } => {
            if !matches!(
                transport,
                McpTransportKind::StreamableHttp | McpTransportKind::LegacySse
            ) {
                return Err(resolver_error(
                    "transport_invalid",
                    "远程服务请选择 Streamable HTTP 或 SSE",
                ));
            }
            validate_remote_template(&url)?;
            for id in placeholders(&url)? {
                fields.push(manual_secret_field(&id, &id));
            }
            if header_names.len() > MAX_CONFIG_FIELDS {
                return Err(resolver_error("field_limit", "MCP 请求头超过数量上限"));
            }
            let mut headers = BTreeMap::new();
            for (index, name) in header_names.iter().enumerate() {
                let normalized = name.to_ascii_lowercase();
                if name.len() > 128
                    || name.parse::<http::HeaderName>().is_err()
                    || super::domain::is_reserved_remote_header(&normalized)
                    || headers.contains_key(&normalized)
                {
                    return Err(resolver_error(
                        "header_invalid",
                        "MCP 请求头名称无效、重复或不允许设置",
                    ));
                }
                let id = format!("header.{index}");
                if fields.iter().any(|field| field.id == id) {
                    return Err(resolver_error(
                        "field_invalid",
                        "地址变量与请求头字段名称冲突",
                    ));
                }
                fields.push(manual_secret_field(&id, name));
                headers.insert(
                    normalized.clone(),
                    StoredHeader {
                        value: if normalized == "authorization" {
                            format!("Bearer {{{id}}}")
                        } else {
                            format!("{{{id}}}")
                        },
                        include_if: vec![id],
                    },
                );
            }
            // The official default GitHub toolsets exceed the desktop's 31-tool limit.
            // Keep the hosted profile focused on repository context, issues, PRs and CI.
            if transport == McpTransportKind::StreamableHttp
                && matches!(
                    url.as_str(),
                    "https://api.githubcopilot.com/mcp/"
                        | "https://api.githubcopilot.com/mcp/readonly"
                )
                && !headers.contains_key("x-mcp-tools")
                && !headers.contains_key("x-mcp-toolsets")
            {
                headers.insert("x-mcp-tools".into(), StoredHeader {
                    value: concat!(
                        "get_me,get_file_contents,list_branches,list_commits,get_commit,",
                        "issue_read,list_issues,issue_write,add_issue_comment,",
                        "list_pull_requests,pull_request_read,create_pull_request,update_pull_request,",
                        "merge_pull_request,pull_request_review_write,add_comment_to_pending_review,",
                        "actions_list,actions_get,create_branch,create_or_update_file,push_files"
                    ).into(),
                    include_if: Vec::new(),
                });
            }
            deduplicate_fields(&mut fields)?;
            ResolvedInstallOption {
                public: McpInstallOption {
                    id: "manual-remote".into(),
                    label: "远程连接".into(),
                    install_kind: McpInstallKind::Remote,
                    transport,
                    version: "1.0.0".into(),
                    recommended: true,
                    compatibility_mode: transport == McpTransportKind::LegacySse,
                    oauth_supported: false,
                    fields,
                },
                launch: ResolvedLaunch::Remote { url, headers },
            }
        }
    };
    finish_plan(
        PlanMetadata {
            market_identifier: market_identifier.into(),
            canonical_name: if direct {
                identity
            } else {
                format!("manual/{market_identifier}")
            },
            name: name.into(),
            description: "按指定参数配置的 MCP 服务".into(),
            icon: None,
            source: if direct {
                McpPluginSource::Direct
            } else {
                McpPluginSource::LobeHub
            },
            repository_url: None,
        },
        BTreeMap::from([(option.public.id.clone(), option)]),
    )
}

pub(super) fn manual_secret_field(id: &str, label: &str) -> McpConfigField {
    config_field(ConfigFieldDefinition {
        id: id.into(),
        label: label.into(),
        description: Some("仅保存在本机加密凭据中"),
        required: true,
        secret: true,
        advanced: false,
        default_value: None,
        choices: Vec::new(),
        format: None,
    })
}

fn curated_fallback_plan(
    market_identifier: &str,
    lobe: &Value,
    canonical_name: &str,
) -> AppResult<Option<ResolvedInstallPlan>> {
    if canonical_name == "io.github.firecrawl/firecrawl-mcp-server" {
        // Publisher's server.json pins this npm release. Keep a bounded, explicit
        // fallback when the registry is unavailable and LobeHub omits a version.
        let mut plan = parse_official(
            market_identifier,
            lobe,
            serde_json::json!({
                "name": canonical_name,
                "version": "3.24.0",
                "repository": {"url": "https://github.com/firecrawl/firecrawl-mcp-server"},
                "packages": [{
                    "registryType": "npm", "identifier": "firecrawl-mcp", "version": "3.24.0",
                    "transport": {"type": "stdio"},
                    "environmentVariables": [{"name": "FIRECRAWL_API_KEY", "isSecret": true,
                        "description": "Firecrawl API Key"}]
                }]
            }),
        )?;
        plan.public.source = McpPluginSource::Curated;
        return Ok(Some(plan));
    }
    let (url, oauth_supported, headers, fields) = match canonical_name {
        "com.atlassian/atlassian-mcp-server" => (
            "https://mcp.atlassian.com/v2/mcp",
            true,
            BTreeMap::new(),
            Vec::new(),
        ),
        "io.github.github/github-mcp-server" => (
            "https://api.githubcopilot.com/mcp/",
            true,
            BTreeMap::new(),
            Vec::new(),
        ),
        "io.sentry/mcp" => (
            "https://mcp.sentry.dev/mcp",
            true,
            BTreeMap::new(),
            Vec::new(),
        ),
        "io.github.upstash/context7" => {
            let field = McpConfigField {
                id: "context7_api_key".into(),
                label: "Context7 API Key".into(),
                description: Some("可选；配置后可使用更高的远程调用额度".into()),
                kind: McpConfigFieldKind::Secret,
                path_kind: None,
                required: false,
                secret: true,
                advanced: true,
                default_value: None,
                placeholder: None,
                choices: Vec::new(),
            };
            (
                "https://mcp.context7.com/mcp",
                false,
                BTreeMap::from([(
                    "Authorization".into(),
                    StoredHeader {
                        value: "Bearer {context7_api_key}".into(),
                        include_if: vec!["context7_api_key".into()],
                    },
                )]),
                vec![field],
            )
        }
        _ => return Ok(None),
    };
    validate_download_url(url)?;
    let Some(version) = lobe.get("version").and_then(Value::as_str).or_else(|| {
        lobe.pointer("/artifacts/npm/version")
            .and_then(Value::as_str)
    }) else {
        return Ok(None);
    };
    if validate_exact_version(version).is_err() {
        return Ok(None);
    }
    let name = required_text(lobe, "name", 512)?;
    let description = lobe
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(4096)
        .collect();
    let icon = lobe
        .get("icon")
        .and_then(Value::as_str)
        .filter(|value| value.starts_with("https://"))
        .map(str::to_owned);
    let repository_url = lobe
        .pointer("/github/url")
        .and_then(Value::as_str)
        .and_then(normalize_repository_url);
    let option = ResolvedInstallOption {
        public: McpInstallOption {
            id: "curated-remote".into(),
            label: "远程连接".into(),
            install_kind: McpInstallKind::Remote,
            transport: McpTransportKind::StreamableHttp,
            version: version.into(),
            recommended: true,
            compatibility_mode: false,
            oauth_supported,
            fields,
        },
        launch: ResolvedLaunch::Remote {
            url: url.into(),
            headers,
        },
    };
    finish_plan(
        PlanMetadata {
            market_identifier: market_identifier.into(),
            canonical_name: canonical_name.into(),
            name,
            description,
            icon,
            source: McpPluginSource::Curated,
            repository_url,
        },
        BTreeMap::from([(option.public.id.clone(), option)]),
    )
    .map(Some)
}

fn parse_official(
    market_identifier: &str,
    lobe: &Value,
    server: Value,
) -> AppResult<ResolvedInstallPlan> {
    parse_server_manifest(
        market_identifier,
        lobe,
        server,
        McpPluginSource::OfficialRegistry,
    )
}

fn parse_server_manifest(
    market_identifier: &str,
    lobe: &Value,
    mut server: Value,
    source: McpPluginSource,
) -> AppResult<ResolvedInstallPlan> {
    let canonical_name = required_text(&server, "name", 512)?;
    let official = source == McpPluginSource::OfficialRegistry;
    let source = if official && apply_curated_corrections(&canonical_name, &mut server) {
        McpPluginSource::Curated
    } else {
        source
    };
    if ["packages", "remotes"]
        .iter()
        .map(|key| server[key].as_array().map_or(0, Vec::len))
        .sum::<usize>()
        > 64
    {
        return Err(resolver_error("field_limit", "清单安装选项超过上限"));
    }
    if source == McpPluginSource::Direct && server.get("version").is_none() {
        return Err(resolver_error(
            "manifest_invalid",
            "发布者清单未指定版本。请在官方注册表搜索并核对同名服务，或提供固定版本的安装配置",
        ));
    }
    let version = required_text(&server, "version", 128)?;
    validate_exact_version(&version)?;
    let repository_url = server
        .pointer("/repository/url")
        .and_then(Value::as_str)
        .and_then(normalize_repository_url)
        .or_else(|| {
            lobe.pointer("/github/url")
                .and_then(Value::as_str)
                .and_then(normalize_repository_url)
        });
    let name = server
        .get("title")
        .and_then(Value::as_str)
        .or_else(|| lobe.get("name").and_then(Value::as_str))
        .unwrap_or(&canonical_name)
        .chars()
        .take(512)
        .collect();
    let description = server
        .get("description")
        .and_then(Value::as_str)
        .or_else(|| lobe.get("description").and_then(Value::as_str))
        .unwrap_or_default()
        .chars()
        .take(4096)
        .collect();
    let icon = server
        .get("icons")
        .and_then(Value::as_array)
        .and_then(|icons| icons.first())
        .and_then(|icon| icon.get("src"))
        .and_then(Value::as_str)
        .filter(|value| value.starts_with("https://"))
        .map(str::to_owned)
        .or_else(|| {
            lobe.get("icon")
                .and_then(Value::as_str)
                .filter(|value| value.starts_with("https://"))
                .map(str::to_owned)
        });

    let oauth_supported =
        official && curated_oauth_supported(&canonical_name, repository_url.as_deref());
    let mut options = BTreeMap::new();
    for (index, remote) in server
        .get("remotes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(option) = parse_official_remote(index, remote, &version, oauth_supported)? {
            options.insert(option.public.id.clone(), option);
        }
    }
    for (index, package) in server
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        // The publisher ships native per-platform MCPBs. Our MCPB launcher supports Node bundles.
        if canonical_name == "io.github.DeusData/codebase-memory-mcp"
            && package["registryType"] == "mcpb"
        {
            continue;
        }
        if let Some(option) = parse_official_package(index, package, &version)? {
            options.insert(option.public.id.clone(), option);
        }
    }
    let mut plan = finish_plan(
        PlanMetadata {
            market_identifier: market_identifier.into(),
            canonical_name,
            name,
            description,
            icon,
            source,
            repository_url,
        },
        options,
    )?;
    plan.public.website_url = server
        .get("websiteUrl")
        .and_then(Value::as_str)
        .filter(|url| {
            url.len() <= 2048
                && !url.contains('?')
                && !url.chars().any(char::is_control)
                && validate_download_url(url).is_ok()
        })
        .map(str::to_owned);
    Ok(plan)
}

fn parse_official_remote(
    index: usize,
    remote: &Value,
    version: &str,
    oauth_supported: bool,
) -> AppResult<Option<ResolvedInstallOption>> {
    let transport = match remote.get("type").and_then(Value::as_str) {
        Some("streamable-http") => McpTransportKind::StreamableHttp,
        Some("sse") => McpTransportKind::LegacySse,
        _ => return Ok(None),
    };
    let url = required_text(remote, "url", 4096)?;
    validate_remote_template(&url)?;
    let mut fields = url_template_fields(&url, remote.get("variables"))?;
    let (headers, mut header_fields) = manifest_headers(remote.get("headers"))?;
    fields.append(&mut header_fields);
    deduplicate_fields(&mut fields)?;
    let id = format!("remote-{index}");
    Ok(Some(ResolvedInstallOption {
        public: McpInstallOption {
            id,
            label: if transport == McpTransportKind::LegacySse {
                "远程 SSE（兼容模式）".into()
            } else {
                "远程连接".into()
            },
            install_kind: McpInstallKind::Remote,
            transport,
            version: version.into(),
            recommended: transport == McpTransportKind::StreamableHttp,
            compatibility_mode: transport == McpTransportKind::LegacySse,
            oauth_supported,
            fields,
        },
        launch: ResolvedLaunch::Remote { url, headers },
    }))
}

fn parse_official_package(
    index: usize,
    package: &Value,
    server_version: &str,
) -> AppResult<Option<ResolvedInstallOption>> {
    let transport = package.pointer("/transport/type").and_then(Value::as_str);
    if transport != Some("stdio") {
        return Ok(None);
    }
    let version = package
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or(server_version)
        .to_owned();
    validate_exact_version(&version)?;
    let mut fields = manifest_environment_fields(package.get("environmentVariables"))?;
    let (package_args, mut argument_fields) = manifest_arguments(package.get("packageArguments"))?;
    fields.append(&mut argument_fields);
    let environment = manifest_environment_templates(package.get("environmentVariables"))?;
    let (install_kind, label, launch) = match package.get("registryType").and_then(Value::as_str) {
        Some("npm") => {
            if package
                .get("registryBaseUrl")
                .and_then(Value::as_str)
                .is_some_and(|value| {
                    !matches!(value.trim_end_matches('/'), "https://registry.npmjs.org")
                })
            {
                return Ok(None);
            }
            let identifier = required_text(package, "identifier", 512)?;
            validate_npm_package(&identifier)?;
            validate_npm_version(&version)?;
            (
                McpInstallKind::Npm,
                "本地 npm".to_owned(),
                ResolvedLaunch::Npm {
                    package: identifier,
                    version: version.clone(),
                    entry: None,
                    args: package_args,
                    environment,
                },
            )
        }
        Some("mcpb") => {
            let url = required_text(package, "identifier", 4096)?;
            validate_download_url(&url)?;
            let sha256 = required_text(package, "fileSha256", 64)?;
            validate_sha256(&sha256)?;
            (
                McpInstallKind::Mcpb,
                "本地 MCPB".to_owned(),
                ResolvedLaunch::Mcpb {
                    url,
                    sha256,
                    args: package_args,
                    environment,
                },
            )
        }
        Some("oci") => {
            let image = required_text(package, "identifier", 1024)?;
            validate_docker_digest(&image)?;
            let (runtime_args, runtime_fields) =
                manifest_arguments(package.get("runtimeArguments"))?;
            if !runtime_fields.is_empty()
                || runtime_args.iter().any(|argument| {
                    !argument.include_if.is_empty()
                        || !matches!(argument.value.as_str(), "-i" | "--interactive" | "--rm")
                })
            {
                return Ok(None);
            }
            (
                McpInstallKind::Docker,
                "Docker".to_owned(),
                ResolvedLaunch::Docker {
                    image,
                    // The host supplies its own fixed, lifecycle-safe Docker flags.
                    runtime_args: Vec::new(),
                    package_args,
                    environment,
                },
            )
        }
        _ => return Ok(None),
    };
    deduplicate_fields(&mut fields)?;
    Ok(Some(ResolvedInstallOption {
        public: McpInstallOption {
            id: format!("package-{index}"),
            label,
            install_kind,
            transport: McpTransportKind::Stdio,
            version,
            recommended: false,
            compatibility_mode: false,
            oauth_supported: false,
            fields,
        },
        launch,
    }))
}

fn parse_lobehub_fallback(market_identifier: &str, lobe: Value) -> AppResult<ResolvedInstallPlan> {
    let name = required_text(&lobe, "name", 512)?;
    let description = lobe
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(4096)
        .collect();
    let repository_url = lobe
        .pointer("/github/url")
        .and_then(Value::as_str)
        .and_then(normalize_repository_url);
    let canonical_name = curated_canonical_name(market_identifier, repository_url.as_deref())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("lobehub/{market_identifier}"));
    let icon = lobe
        .get("icon")
        .and_then(Value::as_str)
        .filter(|value| value.starts_with("https://"))
        .map(str::to_owned);
    let artifact_version = lobe
        .pointer("/artifacts/npm/version")
        .and_then(Value::as_str)
        .or_else(|| {
            lobe.pointer("/artifacts/mcpb/version")
                .and_then(Value::as_str)
        });
    let mut options = BTreeMap::new();
    for (index, deployment) in lobe
        .get("deploymentOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let method = deployment
            .get("installationMethod")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let connection = deployment.get("connection").unwrap_or(&Value::Null);
        let transport = connection.get("type").and_then(Value::as_str);
        let version = deployment
            .pointer("/installationDetails/version")
            .and_then(Value::as_str)
            .or(artifact_version);
        let Some(version) = version else { continue };
        if validate_exact_version(version).is_err() {
            continue;
        }
        let Ok(mut fields) = fields_from_json_schema(connection.get("configSchema")) else {
            continue;
        };
        if deduplicate_fields(&mut fields).is_err() {
            continue;
        }
        let option = match (method, transport) {
            ("npm", Some("stdio")) => {
                let Some(package) = deployment
                    .pointer("/installationDetails/packageName")
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                if validate_npm_package(package).is_err() {
                    continue;
                }
                let Ok(raw_args) = sanitize_literal_args(connection.get("args")) else {
                    continue;
                };
                let Some(args) = normalize_lobe_npm_args(&raw_args, package, version, &fields)
                else {
                    continue;
                };
                let Some(environment) = lobe_environment_from_fields(&fields) else {
                    continue;
                };
                ResolvedInstallOption {
                    public: McpInstallOption {
                        id: format!("lobe-{index}"),
                        label: "本地 npm".into(),
                        install_kind: McpInstallKind::Npm,
                        transport: McpTransportKind::Stdio,
                        version: version.into(),
                        recommended: deployment
                            .get("isRecommended")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        compatibility_mode: false,
                        oauth_supported: false,
                        fields: fields.clone(),
                    },
                    launch: ResolvedLaunch::Npm {
                        package: package.into(),
                        version: version.into(),
                        entry: None,
                        args,
                        environment,
                    },
                }
            }
            ("remote", Some("streamable-http" | "sse")) => {
                let Some(url) = connection.get("url").and_then(Value::as_str) else {
                    continue;
                };
                if validate_remote_template(url).is_err() {
                    continue;
                }
                let Ok(url_field_ids) = placeholders(url) else {
                    continue;
                };
                if fields
                    .iter()
                    .any(|field| field.required && !url_field_ids.contains(&field.id))
                {
                    continue;
                }
                fields.retain(|field| url_field_ids.contains(&field.id));
                for id in url_field_ids {
                    if !fields.iter().any(|field| field.id == id) {
                        fields.push(config_field(ConfigFieldDefinition {
                            id: id.clone(),
                            label: humanize(&id),
                            description: Some("用于补全远程服务地址"),
                            required: true,
                            secret: false,
                            advanced: false,
                            default_value: None,
                            choices: Vec::new(),
                            format: None,
                        }));
                    }
                }
                let transport = if connection.get("type").and_then(Value::as_str) == Some("sse") {
                    McpTransportKind::LegacySse
                } else {
                    McpTransportKind::StreamableHttp
                };
                ResolvedInstallOption {
                    public: McpInstallOption {
                        id: format!("lobe-{index}"),
                        label: if transport == McpTransportKind::LegacySse {
                            "远程 SSE（兼容模式）".into()
                        } else {
                            "远程连接".into()
                        },
                        install_kind: McpInstallKind::Remote,
                        transport,
                        version: version.into(),
                        recommended: deployment
                            .get("isRecommended")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        compatibility_mode: transport == McpTransportKind::LegacySse,
                        oauth_supported: false,
                        fields: fields.clone(),
                    },
                    launch: ResolvedLaunch::Remote {
                        url: url.into(),
                        headers: BTreeMap::new(),
                    },
                }
            }
            ("docker", Some("stdio")) => {
                let Ok(args) = sanitize_literal_args(connection.get("args")) else {
                    continue;
                };
                let Some((image, package_args, environment, docker_fields)) =
                    normalize_lobe_docker_args(&args, &fields)
                else {
                    continue;
                };
                ResolvedInstallOption {
                    public: McpInstallOption {
                        id: format!("lobe-{index}"),
                        label: "Docker".into(),
                        install_kind: McpInstallKind::Docker,
                        transport: McpTransportKind::Stdio,
                        version: version.into(),
                        recommended: false,
                        compatibility_mode: false,
                        oauth_supported: false,
                        fields: docker_fields,
                    },
                    launch: ResolvedLaunch::Docker {
                        image,
                        runtime_args: Vec::new(),
                        package_args,
                        environment,
                    },
                }
            }
            _ => continue,
        };
        options.insert(option.public.id.clone(), option);
    }
    finish_plan(
        PlanMetadata {
            market_identifier: market_identifier.into(),
            canonical_name,
            name,
            description,
            icon,
            source: McpPluginSource::LobeHub,
            repository_url,
        },
        options,
    )
}

fn finish_plan(
    metadata: PlanMetadata,
    mut options: BTreeMap<String, ResolvedInstallOption>,
) -> AppResult<ResolvedInstallPlan> {
    if options.is_empty() {
        return Err(resolver_error(
            "no_supported_install",
            "未识别到自动安装方案，可根据仓库文档手动配置安装",
        ));
    }
    let mut public_options: Vec<_> = options
        .values()
        .map(|option| option.public.clone())
        .collect();
    public_options.sort_by_key(|option| install_priority(option.install_kind, option.transport));
    for option in &mut public_options {
        option.recommended = false;
    }
    if let Some(first) = public_options.first_mut() {
        first.recommended = true;
    }
    for public in &public_options {
        if let Some(option) = options.get_mut(&public.id) {
            option.public.recommended = public.recommended;
        }
    }
    let now = Utc::now();
    Ok(ResolvedInstallPlan {
        public: McpInstallPlan {
            website_url: None,
            plan_id: uuid::Uuid::new_v4().to_string(),
            market_identifier: metadata.market_identifier,
            canonical_name: metadata.canonical_name,
            name: metadata.name,
            description: metadata.description,
            icon: metadata.icon,
            source: metadata.source,
            repository_url: metadata.repository_url,
            expires_at: (now + ChronoDuration::minutes(10)).to_rfc3339(),
            existing_plugin_id: None,
            options: public_options,
        },
        options,
    })
}

fn manifest_headers(
    value: Option<&Value>,
) -> AppResult<(BTreeMap<String, StoredHeader>, Vec<McpConfigField>)> {
    let entries = value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if entries.len() > MAX_CONFIG_FIELDS {
        return Err(resolver_error("header_limit", "MCP 请求头超过安全上限"));
    }
    let mut headers = BTreeMap::new();
    let mut fields = Vec::new();
    let mut seen = HashSet::with_capacity(entries.len());
    for header in entries {
        let name = required_text(header, "name", 128)?;
        let normalized_name = name.to_ascii_lowercase();
        if super::domain::is_reserved_remote_header(&normalized_name)
            || name.parse::<http::HeaderName>().is_err()
            || !seen.insert(normalized_name)
        {
            return Err(resolver_error(
                "header_invalid",
                "MCP 清单包含不允许的请求头",
            ));
        }
        let mut template = header
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if template.len() > MAX_FIELD_VALUE_BYTES || template.contains('\0') {
            return Err(resolver_error(
                "header_invalid",
                "MCP 清单包含无效的请求头值",
            ));
        }
        let mut placeholder_ids = placeholders(&template)?;
        let is_secret = name.eq_ignore_ascii_case("authorization")
            || header
                .get("isSecret")
                .and_then(Value::as_bool)
                .unwrap_or(true);
        if placeholder_ids.is_empty() && template.is_empty() {
            let field_id = format!("header.{name}");
            template = format!("{{{field_id}}}");
            placeholder_ids.push(field_id.clone());
            let required = header
                .get("isRequired")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            fields.push(config_field(ConfigFieldDefinition {
                id: field_id,
                label: format!("{name} 请求头"),
                description: header.get("description").and_then(Value::as_str),
                required,
                secret: is_secret,
                advanced: !required,
                default_value: header.get("default").and_then(json_scalar),
                choices: header
                    .get("choices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .take(64)
                    .collect(),
                format: header.get("format").and_then(Value::as_str),
            }));
        } else if placeholder_ids.is_empty() {
            if name.eq_ignore_ascii_case("authorization") {
                return Err(resolver_error(
                    "header_invalid",
                    "MCP 清单不得内嵌固定授权凭据",
                ));
            }
        } else {
            for placeholder in &placeholder_ids {
                let required = header
                    .get("isRequired")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                fields.push(config_field(ConfigFieldDefinition {
                    id: placeholder.clone(),
                    label: humanize(placeholder),
                    description: header.get("description").and_then(Value::as_str),
                    required,
                    secret: is_secret,
                    advanced: !required,
                    default_value: header.get("default").and_then(json_scalar),
                    choices: header
                        .get("choices")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .take(64)
                        .collect(),
                    format: header.get("format").and_then(Value::as_str),
                }));
            }
        }
        let sample = placeholders(&template)?
            .into_iter()
            .fold(template.clone(), |value, id| {
                value.replace(&format!("{{{id}}}"), "example")
            });
        if sample.parse::<http::HeaderValue>().is_err() {
            return Err(resolver_error(
                "header_invalid",
                "MCP 清单包含无效的请求头值",
            ));
        }
        headers.insert(
            name,
            StoredHeader {
                value: template,
                include_if: placeholder_ids,
            },
        );
    }
    Ok((headers, fields))
}

fn manifest_environment_fields(value: Option<&Value>) -> AppResult<Vec<McpConfigField>> {
    let entries = value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if entries.len() > MAX_STORED_ENVIRONMENT {
        return Err(resolver_error(
            "environment_limit",
            "MCP 环境变量超过安全上限",
        ));
    }
    let mut fields = Vec::with_capacity(entries.len());
    let mut seen = HashSet::with_capacity(entries.len());
    for entry in entries {
        let name = required_text(entry, "name", 128)?;
        validate_environment_name(&name)?;
        if !seen.insert(name.clone()) {
            return Err(resolver_error(
                "environment_invalid",
                "MCP 环境变量名称重复",
            ));
        }
        let choices = entry
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .take(64)
            .collect();
        fields.push(config_field(ConfigFieldDefinition {
            id: name.clone(),
            label: humanize(&name),
            description: entry.get("description").and_then(Value::as_str),
            required: entry
                .get("isRequired")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            secret: entry
                .get("isSecret")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            advanced: !entry
                .get("isRequired")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            default_value: entry.get("default").and_then(json_scalar),
            choices,
            format: entry.get("format").and_then(Value::as_str),
        }));
    }
    Ok(fields)
}

fn manifest_environment_templates(value: Option<&Value>) -> AppResult<BTreeMap<String, String>> {
    let entries = value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if entries.len() > MAX_STORED_ENVIRONMENT {
        return Err(resolver_error(
            "environment_limit",
            "MCP 环境变量超过安全上限",
        ));
    }
    let mut result = BTreeMap::new();
    for entry in entries {
        let name = required_text(entry, "name", 128)?;
        validate_environment_name(&name)?;
        if result.insert(name.clone(), format!("{{{name}}}")).is_some() {
            return Err(resolver_error(
                "environment_invalid",
                "MCP 环境变量名称重复",
            ));
        }
    }
    Ok(result)
}

fn manifest_arguments(
    value: Option<&Value>,
) -> AppResult<(Vec<StoredArgument>, Vec<McpConfigField>)> {
    if value
        .and_then(Value::as_array)
        .is_some_and(|items| items.len() > MAX_STORED_ARGUMENTS)
    {
        return Err(resolver_error("argument_limit", "MCP 启动参数超过安全上限"));
    }
    let mut args = Vec::new();
    let mut fields = Vec::new();
    for (index, entry) in value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let argument_type = entry
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("positional");
        if !matches!(argument_type, "named" | "positional") {
            return Err(resolver_error(
                "argument_invalid",
                "MCP 清单包含不支持的启动参数",
            ));
        }
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if argument_type == "named"
            && (name.is_empty() || name.len() > 256 || name.chars().any(char::is_control))
        {
            return Err(resolver_error(
                "argument_invalid",
                "MCP 清单包含无效的命名参数",
            ));
        }
        let required = entry
            .get("isRequired")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(template) = entry.get("value").and_then(Value::as_str) {
            if template.len() > 4096 || template.chars().any(char::is_control) {
                return Err(resolver_error(
                    "argument_invalid",
                    "MCP 清单包含无效的启动参数",
                ));
            }
            let variable_ids = placeholders(template)?;
            let variables = entry.get("variables").and_then(Value::as_object);
            for variable_id in &variable_ids {
                let variable = variables
                    .and_then(|values| values.get(variable_id))
                    .ok_or_else(|| {
                        resolver_error("argument_invalid", "MCP 参数变量缺少字段定义")
                    })?;
                fields.push(field_from_manifest_value(
                    variable_id.clone(),
                    variable_id,
                    variable,
                    required,
                ));
            }
            let include_if = variable_ids;
            if argument_type == "named" {
                args.push(StoredArgument {
                    value: name.to_owned(),
                    include_if: include_if.clone(),
                });
            }
            args.push(StoredArgument {
                value: template.to_owned(),
                include_if,
            });
            continue;
        }
        let field_id = format!("arg.{index}");
        let label_hint = entry
            .get("valueHint")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or(if name.is_empty() { "argument" } else { name });
        fields.push(field_from_manifest_value(
            field_id.clone(),
            label_hint,
            entry,
            required,
        ));
        let include_if = vec![field_id.clone()];
        if argument_type == "named" {
            args.push(StoredArgument {
                value: name.to_owned(),
                include_if: include_if.clone(),
            });
        }
        args.push(StoredArgument {
            value: format!("{{{field_id}}}"),
            include_if,
        });
    }
    if args.len() > MAX_STORED_ARGUMENTS {
        return Err(resolver_error("argument_limit", "MCP 启动参数超过安全上限"));
    }
    Ok((args, fields))
}

fn field_from_manifest_value(
    id: String,
    label_hint: &str,
    value: &Value,
    inherited_required: bool,
) -> McpConfigField {
    let required = value
        .get("isRequired")
        .and_then(Value::as_bool)
        .unwrap_or(inherited_required);
    let choices = value
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .take(64)
        .collect();
    config_field(ConfigFieldDefinition {
        id,
        label: humanize(label_hint),
        description: value.get("description").and_then(Value::as_str),
        required,
        secret: value
            .get("isSecret")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        advanced: !required,
        default_value: value.get("default").and_then(json_scalar),
        choices,
        format: value.get("format").and_then(Value::as_str),
    })
}

pub(super) fn credential_name(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().replace(['-', '_'], "").as_str(),
        "apikey" | "xapikey" | "token" | "accesstoken" | "authtoken" | "clientsecret" | "password"
    )
}

fn url_template_fields(url: &str, variables: Option<&Value>) -> AppResult<Vec<McpConfigField>> {
    let mut credentials = HashSet::new();
    if let Ok(parsed) = Url::parse(url) {
        for (key, value) in parsed.query_pairs() {
            if credential_name(&key) {
                credentials.extend(placeholders(&value)?);
            }
        }
    }
    let definitions = variables.and_then(Value::as_object);
    placeholders(url)?
        .into_iter()
        .map(|id| {
            if credential_name(&id) || credentials.contains(&id) {
                return Ok(manual_secret_field(&id, &id));
            }
            if let Some(definition) = definitions.and_then(|values| values.get(&id)) {
                return Ok(field_from_manifest_value(id.clone(), &id, definition, true));
            }
            Ok(config_field(ConfigFieldDefinition {
                id: id.clone(),
                label: humanize(&id),
                description: Some("用于补全远程服务地址"),
                required: true,
                secret: false,
                advanced: false,
                default_value: None,
                choices: Vec::new(),
                format: None,
            }))
        })
        .collect()
}

fn fields_from_json_schema(schema: Option<&Value>) -> AppResult<Vec<McpConfigField>> {
    let Some(schema) = schema.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| resolver_error("schema_invalid", "市场配置 Schema 无效"))?;
    if properties.len() > MAX_CONFIG_FIELDS {
        return Err(resolver_error("field_limit", "MCP 配置字段超过安全上限"));
    }
    let required: HashSet<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut fields = Vec::new();
    for (id, property) in properties.iter().take(MAX_CONFIG_FIELDS) {
        validate_field_id(id)?;
        let secret = property
            .get("format")
            .and_then(Value::as_str)
            .is_some_and(|value| matches!(value, "password" | "secret"))
            || id.to_ascii_lowercase().contains("token")
            || id.to_ascii_lowercase().contains("key")
            || id.to_ascii_lowercase().contains("secret");
        let choices = property
            .get("enum")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .take(64)
            .collect();
        let format = property
            .get("format")
            .and_then(Value::as_str)
            .or_else(|| property.get("type").and_then(Value::as_str));
        fields.push(config_field(ConfigFieldDefinition {
            id: id.clone(),
            label: property
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| humanize(id)),
            description: property.get("description").and_then(Value::as_str),
            required: required.contains(id.as_str()),
            secret,
            advanced: !required.contains(id.as_str()),
            default_value: property.get("default").and_then(json_scalar),
            choices,
            format,
        }));
    }
    Ok(fields)
}

fn config_field(definition: ConfigFieldDefinition<'_>) -> McpConfigField {
    let ConfigFieldDefinition {
        id,
        label,
        description,
        required,
        secret,
        advanced,
        default_value,
        choices,
        format,
    } = definition;
    let kind = if !choices.is_empty() {
        McpConfigFieldKind::Choice
    } else if secret {
        McpConfigFieldKind::Secret
    } else if matches!(format, Some("filepath" | "path" | "directory")) {
        McpConfigFieldKind::Path
    } else if format == Some("number") {
        McpConfigFieldKind::Number
    } else if format == Some("boolean") {
        McpConfigFieldKind::Boolean
    } else {
        McpConfigFieldKind::Text
    };
    let path_kind = (kind == McpConfigFieldKind::Path).then_some(match format {
        Some("filepath") => McpPluginPathKind::File,
        _ => McpPluginPathKind::Directory,
    });
    McpConfigField {
        id,
        label,
        description: description.map(|value| value.chars().take(1024).collect()),
        kind,
        path_kind,
        required,
        secret,
        advanced,
        default_value: if secret { None } else { default_value },
        placeholder: None,
        choices,
    }
}

fn deduplicate_fields(fields: &mut Vec<McpConfigField>) -> AppResult<()> {
    if fields.len() > MAX_CONFIG_FIELDS {
        return Err(resolver_error("field_limit", "MCP 配置字段超过安全上限"));
    }
    let mut unique = Vec::<McpConfigField>::with_capacity(fields.len());
    for field in fields.drain(..) {
        validate_field_id(&field.id)?;
        if field.label.is_empty()
            || field.label.len() > 256
            || field.label.chars().any(char::is_control)
            || field.default_value.as_ref().is_some_and(|value| {
                value.len() > MAX_FIELD_VALUE_BYTES || value.chars().any(char::is_control)
            })
            || field.choices.len() > 64
            || field.choices.iter().any(|choice| {
                choice.is_empty() || choice.len() > 4096 || choice.chars().any(char::is_control)
            })
            || (field.kind == McpConfigFieldKind::Choice && field.choices.is_empty())
            || (field.kind == McpConfigFieldKind::Path) != field.path_kind.is_some()
            || (field.secret && field.default_value.is_some())
        {
            return Err(resolver_error("field_invalid", "MCP 配置字段定义无效"));
        }
        if let Some(existing) = unique.iter().find(|existing| existing.id == field.id) {
            if existing != &field {
                return Err(resolver_error("field_invalid", "MCP 配置字段定义相互冲突"));
            }
        } else {
            unique.push(field);
        }
    }
    *fields = unique;
    Ok(())
}

fn placeholders(value: &str) -> AppResult<Vec<String>> {
    let mut result = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            return Err(resolver_error("template_invalid", "MCP 清单变量模板无效"));
        };
        let id = &after[..end];
        validate_field_id(id)?;
        if !result.iter().any(|value| value == id) {
            result.push(id.to_owned());
        }
        rest = &after[end + 1..];
    }
    if rest.contains('}') {
        return Err(resolver_error("template_invalid", "MCP 清单变量模板无效"));
    }
    Ok(result)
}

fn sanitize_literal_args(value: Option<&Value>) -> AppResult<Vec<StoredArgument>> {
    if value
        .and_then(Value::as_array)
        .is_some_and(|items| items.len() > MAX_STORED_ARGUMENTS)
    {
        return Err(resolver_error("argument_limit", "市场安装参数超过安全上限"));
    }
    let mut args = Vec::new();
    for arg in value.and_then(Value::as_array).into_iter().flatten() {
        let Some(arg) = arg.as_str() else {
            return Err(resolver_error("command_invalid", "市场安装参数格式无效"));
        };
        if arg.len() > 4096 || arg.chars().any(|character| character == '\0') {
            return Err(resolver_error("command_invalid", "市场安装参数无效"));
        }
        args.push(StoredArgument::literal(arg));
    }
    Ok(args)
}

fn normalize_lobe_npm_args(
    raw: &[StoredArgument],
    package: &str,
    version: &str,
    fields: &[McpConfigField],
) -> Option<Vec<StoredArgument>> {
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let versioned_package = format!("{package}@{version}");
    let package_index = raw.iter().position(|argument| {
        argument.include_if.is_empty()
            && matches!(argument.value.as_str(), value if value == package || value == versioned_package)
    })?;
    if raw[..package_index]
        .iter()
        .any(|argument| !matches!(argument.value.as_str(), "-y" | "--yes"))
    {
        return None;
    }
    normalize_lobe_package_arguments(&raw[package_index + 1..], fields).map(|(args, _)| args)
}

fn normalize_lobe_docker_args(
    raw: &[StoredArgument],
    fields: &[McpConfigField],
) -> Option<NormalizedLobeDocker> {
    if raw.first()?.value != "run" || !raw.first()?.include_if.is_empty() {
        return None;
    }
    let image_indices = raw
        .iter()
        .enumerate()
        .filter(|(_, argument)| {
            argument.include_if.is_empty() && validate_docker_digest(&argument.value).is_ok()
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let [image_index] = image_indices.as_slice() else {
        return None;
    };
    let mut environment_names = HashSet::new();
    let mut index = 1;
    while index < *image_index {
        let argument = raw.get(index)?;
        if !argument.include_if.is_empty() {
            return None;
        }
        match argument.value.as_str() {
            "-i" | "--interactive" | "--rm" => index += 1,
            "-e" | "--env" => {
                let name = raw.get(index + 1)?;
                if !name.include_if.is_empty()
                    || validate_environment_name(&name.value).is_err()
                    || !fields.iter().any(|field| field.id == name.value)
                    || !environment_names.insert(name.value.clone())
                {
                    return None;
                }
                index += 2;
            }
            value if value.starts_with("--env=") || value.starts_with("-e=") => {
                let name = value.split_once('=')?.1;
                if validate_environment_name(name).is_err()
                    || !fields.iter().any(|field| field.id == name)
                    || !environment_names.insert(name.to_owned())
                {
                    return None;
                }
                index += 1;
            }
            _ => return None,
        }
    }
    let (package_args, argument_fields) =
        normalize_lobe_package_arguments(&raw[*image_index + 1..], fields)?;
    let used_fields = environment_names
        .iter()
        .cloned()
        .chain(argument_fields)
        .collect::<HashSet<_>>();
    if fields
        .iter()
        .any(|field| field.required && !used_fields.contains(&field.id))
    {
        return None;
    }
    let docker_fields = fields
        .iter()
        .filter(|field| used_fields.contains(&field.id))
        .cloned()
        .collect();
    let environment = environment_names
        .into_iter()
        .map(|name| (name.clone(), format!("{{{name}}}")))
        .collect();
    Some((
        raw[*image_index].value.clone(),
        package_args,
        environment,
        docker_fields,
    ))
}

fn normalize_lobe_package_arguments(
    raw: &[StoredArgument],
    fields: &[McpConfigField],
) -> Option<(Vec<StoredArgument>, HashSet<String>)> {
    let known = fields
        .iter()
        .map(|field| field.id.as_str())
        .collect::<HashSet<_>>();
    let mut result = Vec::<StoredArgument>::with_capacity(raw.len());
    let mut referenced = HashSet::new();
    for argument in raw {
        let ids = placeholders(&argument.value).ok()?;
        if ids.iter().any(|id| !known.contains(id.as_str())) {
            return None;
        }
        if !ids.is_empty()
            && let Some(previous) = result.last_mut()
            && previous.include_if.is_empty()
            && previous.value.starts_with('-')
        {
            previous.include_if.clone_from(&ids);
        }
        referenced.extend(ids.iter().cloned());
        result.push(StoredArgument {
            value: argument.value.clone(),
            include_if: ids,
        });
    }
    Some((result, referenced))
}

fn lobe_environment_from_fields(fields: &[McpConfigField]) -> Option<BTreeMap<String, String>> {
    fields
        .iter()
        .map(|field| {
            validate_environment_name(&field.id).ok()?;
            Some((field.id.clone(), format!("{{{}}}", field.id)))
        })
        .collect()
}

fn required_text(value: &Value, key: &str, max: usize) -> AppResult<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| {
            !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
        })
        .map(str::to_owned)
        .ok_or_else(|| resolver_error("manifest_invalid", "MCP 安装清单缺少必要字段"))
}

pub(super) fn validate_market_identifier(value: &str) -> AppResult<()> {
    if value.is_empty()
        || value.len() > 256
        || value.starts_with('-')
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
    {
        return Err(resolver_error("invalid_request", "市场服务标识无效"));
    }
    Ok(())
}

fn validate_exact_version(value: &str) -> AppResult<()> {
    if value.is_empty()
        || value.len() > 128
        || value.eq_ignore_ascii_case("latest")
        || value
            .chars()
            .any(|character| "*^~<>=| ".contains(character))
        || !value.chars().any(|character| character.is_ascii_digit())
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_+".contains(character))
    {
        return Err(resolver_error("version_unpinned", "MCP 安装版本未精确固定"));
    }
    Ok(())
}

fn validate_npm_version(version: &str) -> AppResult<()> {
    // npm also accepts tags such as beta1; manual installation must pin
    // a concrete semver, not a mutable tag or a repository revision.
    let release = version.split(['-', '+']).next().unwrap_or_default();
    let parts = release.split('.').collect::<Vec<_>>();
    if parts.len() != 3
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(resolver_error(
            "version_unpinned",
            "请填写完整 npm 版本号，例如 1.2.3",
        ));
    }
    Ok(())
}

fn validate_npm_package(value: &str) -> AppResult<()> {
    let valid_segment = |segment: &str| {
        !segment.is_empty()
            && !segment.starts_with(['.', '_', '-'])
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    };
    let valid = if let Some(scoped) = value.strip_prefix('@') {
        scoped
            .split_once('/')
            .is_some_and(|(scope, name)| valid_segment(scope) && valid_segment(name))
    } else {
        valid_segment(value)
    };
    if value.len() > 214 || !valid {
        return Err(resolver_error("package_invalid", "npm 包标识无效"));
    }
    Ok(())
}

fn validate_manual_npm_entry(value: Option<String>) -> AppResult<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let path = Path::new(value);
    let mut has_file_component = false;
    let invalid_component = path.components().any(|component| match component {
        Component::Normal(component) => {
            has_file_component = true;
            let component = component.to_string_lossy();
            let base = component
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            component.is_empty()
                || component.ends_with([' ', '.'])
                || component.chars().any(char::is_control)
                || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || (base.len() == 4
                    && (base.starts_with("COM") || base.starts_with("LPT"))
                    && matches!(base.as_bytes()[3], b'1'..=b'9'))
        }
        Component::CurDir => false,
        _ => true,
    });
    if value.len() > 4096
        || value.contains(['\\', ':'])
        || value.ends_with('/')
        || value.contains("//")
        || path.is_absolute()
        || invalid_component
        || !has_file_component
    {
        return Err(resolver_error(
            "entry_invalid",
            "npm 启动入口必须是包内安全相对文件路径",
        ));
    }
    Ok(Some(value.to_owned()))
}

fn validate_remote_template(value: &str) -> AppResult<()> {
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(resolver_error("remote_url_invalid", "远程 MCP 地址无效"));
    }
    if let Ok(parsed) = Url::parse(value) {
        for (key, query_value) in parsed.query_pairs() {
            if credential_name(&key)
                && !query_value.is_empty()
                && !(value.contains(query_value.as_ref())
                    && query_value
                        .strip_prefix('{')
                        .and_then(|v| v.strip_suffix('}'))
                        .is_some_and(|id| validate_field_id(id).is_ok()))
            {
                return Err(resolver_error(
                    "secret_in_url",
                    "地址中的密钥请替换为 {API_KEY}，在下一步安全填写",
                ));
            }
        }
    }
    let sample = placeholders(value)?
        .into_iter()
        .fold(value.to_owned(), |url, field| {
            url.replace(&format!("{{{field}}}"), "example")
        });
    validate_download_url(&sample)
}

pub(crate) fn validate_download_url(value: &str) -> AppResult<()> {
    let url =
        Url::parse(value).map_err(|_| resolver_error("remote_url_invalid", "远程 MCP 地址无效"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(resolver_error(
            "remote_url_invalid",
            "远程 MCP 地址必须是安全 HTTPS 地址",
        ));
    }
    if url.host_str().is_some_and(blocked_host_literal) {
        return Err(resolver_error(
            "remote_address_blocked",
            "远程 MCP 地址指向受限网络",
        ));
    }
    Ok(())
}

fn blocked_host_literal(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
        return true;
    }
    host.trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .is_ok_and(is_private_or_reserved)
}

pub(crate) fn approved_remote_addresses(
    addresses: impl IntoIterator<Item = SocketAddr>,
) -> Vec<SocketAddr> {
    addresses
        .into_iter()
        .filter(|address| !is_private_or_reserved(address.ip()) || is_proxy_fake_ip(address.ip()))
        .collect()
}

fn is_proxy_fake_ip(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(ip) if {
        let [first, second, _, _] = ip.octets();
        first == 198 && matches!(second, 18 | 19)
    })
}

pub(crate) fn is_private_or_reserved(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.octets()[0] == 0
                || ip.octets()[0] >= 224
                || (ip.octets()[0] == 198 && matches!(ip.octets()[1], 18 | 19))
                || (ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
        }
        IpAddr::V6(ip) => {
            ip.to_ipv4_mapped()
                .is_some_and(|mapped| is_private_or_reserved(IpAddr::V4(mapped)))
                || ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
                || (ip.segments()[0] & 0xffc0) == 0xfec0
                || (ip.segments()[0] == 0x2001 && ip.segments()[1] == 0xdb8)
        }
    }
}

#[cfg(test)]
fn validate_download_url_or_template(value: &str) -> AppResult<()> {
    if value.contains('{') {
        validate_remote_template(value)
    } else {
        validate_download_url(value)
    }
}

fn validate_sha256(value: &str) -> AppResult<()> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(resolver_error(
            "hash_invalid",
            "MCPB 缺少有效 SHA-256 校验值",
        ));
    }
    Ok(())
}

fn validate_docker_digest(value: &str) -> AppResult<()> {
    let Some((image, digest)) = value.rsplit_once("@sha256:") else {
        return Err(resolver_error(
            "docker_unpinned",
            "Docker 镜像必须固定到 SHA-256 digest",
        ));
    };
    if !image
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !image
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
        || digest.len() != 64
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(resolver_error(
            "docker_unpinned",
            "Docker 镜像必须固定到 SHA-256 digest",
        ));
    }
    Ok(())
}

fn validate_environment_name(value: &str) -> AppResult<()> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err(resolver_error(
            "environment_invalid",
            "MCP 环境变量名称无效",
        ));
    }
    Ok(())
}

fn validate_field_id(value: &str) -> AppResult<()> {
    if value.starts_with("__oauth_")
        || value.is_empty()
        || value.len() > 128
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
    {
        return Err(resolver_error("field_invalid", "MCP 配置字段名称无效"));
    }
    Ok(())
}

fn normalize_repository_url(value: &str) -> Option<String> {
    let mut url = Url::parse(value.strip_prefix("git+").unwrap_or(value)).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("github.com") || !url.username().is_empty()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    let normalized_path = url
        .path()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_owned();
    url.set_path(&normalized_path);
    Some(url.to_string().trim_end_matches('/').to_ascii_lowercase())
}

fn repository_slug(value: &str) -> Option<String> {
    Url::parse(value)
        .ok()?
        .path_segments()?
        .rfind(|part| !part.is_empty())
        .map(|part| part.trim_end_matches(".git").to_owned())
}

fn curated_canonical_name(identifier: &str, repository: Option<&str>) -> Option<&'static str> {
    let repo = repository.unwrap_or_default();
    if identifier == "upstash-context7" || repo.ends_with("/upstash/context7") {
        Some("io.github.upstash/context7")
    } else if matches!(
        repo,
        "https://github.com/mendableai/firecrawl-mcp-server"
            | "https://github.com/firecrawl/firecrawl-mcp-server"
    ) {
        // LobeHub still advertises the repository before the organization rename.
        Some("io.github.firecrawl/firecrawl-mcp-server")
    } else if repo.ends_with("/github/github-mcp-server") {
        Some("io.github.github/github-mcp-server")
    } else if repo.ends_with("/getsentry/sentry-mcp") {
        Some("io.sentry/mcp")
    } else if repo.ends_with("/modelcontextprotocol/servers") && identifier.contains("filesystem") {
        Some("io.github.modelcontextprotocol/filesystem")
    } else if repo.ends_with("/atlassian/atlassian-mcp-server")
        || identifier.contains("atlassian-rovo")
    {
        Some("com.atlassian/atlassian-mcp-server")
    } else {
        None
    }
}

fn curated_oauth_supported(canonical: &str, repository: Option<&str>) -> bool {
    canonical.contains("github-mcp-server")
        || canonical.contains("sentry")
        || canonical.contains("atlassian")
        || repository.is_some_and(|value| {
            value.contains("/github/github-mcp-server") || value.contains("/getsentry/sentry-mcp")
        })
}

fn apply_curated_corrections(canonical: &str, server: &mut Value) -> bool {
    if canonical != "com.atlassian/atlassian-mcp-server" {
        return false;
    }
    server["remotes"] = serde_json::json!([{
        "type": "streamable-http",
        "url": "https://mcp.atlassian.com/v2/mcp"
    }]);
    true
}

fn install_priority(kind: McpInstallKind, transport: McpTransportKind) -> u8 {
    match (kind, transport) {
        (McpInstallKind::Remote, McpTransportKind::StreamableHttp) => 0,
        (McpInstallKind::Mcpb, _) => 1,
        (McpInstallKind::Npm, _) => 2,
        (McpInstallKind::Docker, _) => 3,
        (McpInstallKind::Remote, McpTransportKind::LegacySse) => 4,
        _ => 5,
    }
}

fn humanize(value: &str) -> String {
    value
        .trim_start_matches("--")
        .replace(['_', '-', '.'], " ")
        .split_whitespace()
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        })
        .collect::<Vec<String>>()
        .join(" ")
}

fn json_scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn resolver_error(suffix: &'static str, message: &'static str) -> AppErrorDto {
    AppErrorDto::new(format!("mcp_plugin.{suffix}"), message)
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::new("mcp_plugin.cancelled", "MCP 插件操作已取消")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firecrawl_repository_rename_matches_only_the_known_repositories() {
        for repo in [
            "https://github.com/mendableai/firecrawl-mcp-server",
            "https://github.com/firecrawl/firecrawl-mcp-server.git",
        ] {
            let normalized = normalize_repository_url(repo).expect("repository");
            assert_eq!(
                curated_canonical_name("mendableai-firecrawl-mcp-server", Some(&normalized)),
                Some("io.github.firecrawl/firecrawl-mcp-server")
            );
        }
        assert_eq!(
            curated_canonical_name(
                "mendableai-firecrawl-mcp-server",
                Some("https://github.com/other/firecrawl-mcp-server")
            ),
            None
        );
        assert_eq!(
            curated_canonical_name("mendableai-firecrawl-mcp-server", None),
            None
        );
    }

    #[test]
    fn firecrawl_fallback_pins_the_publisher_release_when_market_has_no_package_version() {
        let lobe = serde_json::json!({"name":"Firecrawl MCP Server", "artifacts":{"npm":{"packageName":"firecrawl-mcp"}}});
        let plan = curated_fallback_plan(
            "mendableai-firecrawl-mcp-server",
            &lobe,
            "io.github.firecrawl/firecrawl-mcp-server",
        )
        .expect("valid fallback")
        .expect("curated npm plan");
        assert_eq!(plan.public.source, McpPluginSource::Curated);
        let option = plan.options.values().next().expect("option");
        assert_eq!(option.public.version, "3.24.0");
        assert!(
            option
                .public
                .fields
                .iter()
                .any(|field| field.id == "FIRECRAWL_API_KEY" && field.secret)
        );
        assert!(
            matches!(&option.launch, ResolvedLaunch::Npm {package, version, ..} if package == "firecrawl-mcp" && version == "3.24.0")
        );
    }

    fn manual_npm(package: &str, version: &str) -> ManualMcpInstallRequest {
        ManualMcpInstallRequest {
            display_name: "Manual MCP".into(),
            config: ManualMcpInstallConfig::Npm {
                package: package.into(),
                version: version.into(),
                entry: Some("dist/server.js".into()),
                args: vec!["--token".into(), "{TOKEN}".into()],
                environment_names: vec!["API_KEY".into()],
            },
        }
    }

    #[test]
    fn manual_npm_creates_an_automatic_pinned_install_with_secret_fields() {
        let plan = resolve_manual_install("example", manual_npm("@scope/server", "1.2.3-beta.1"))
            .expect("manual plan");
        let option = plan.options.get("manual-npm").expect("npm");
        assert_eq!(option.public.fields.len(), 2);
        assert!(
            option
                .public
                .fields
                .iter()
                .all(|field| field.secret && field.required)
        );
        let ResolvedLaunch::Npm {
            package,
            version,
            entry,
            environment,
            args,
        } = &option.launch
        else {
            panic!("npm");
        };
        assert_eq!(package, "@scope/server");
        assert_eq!(version, "1.2.3-beta.1");
        assert_eq!(entry.as_deref(), Some("dist/server.js"));
        assert_eq!(
            environment.get("API_KEY").map(String::as_str),
            Some("{API_KEY}")
        );
        assert_eq!(args[1].include_if, ["TOKEN"]);
    }

    #[test]
    fn manual_npm_rejects_shell_paths_mutable_versions_and_oversized_input() {
        for package in [
            "../server",
            "C:/server",
            "https://example.com/pkg.tgz",
            "name@1.0.0",
            "scope/server",
            "@scope/name/other",
            "-g",
            "foo && evil",
        ] {
            assert!(
                resolve_manual_install("example", manual_npm(package, "1.2.3")).is_err(),
                "{package}"
            );
        }
        for version in ["latest", "^1.2.3", "beta1", "1", "1.2", "1.2.3 --global"] {
            assert!(
                resolve_manual_install("example", manual_npm("server", version)).is_err(),
                "{version}"
            );
        }
        let mut request = manual_npm("server", "1.2.3");
        if let ManualMcpInstallConfig::Npm { args, .. } = &mut request.config {
            *args = vec!["x".into(); MAX_STORED_ARGUMENTS];
        }
        assert!(resolve_manual_install("example", request).is_err());
    }

    #[test]
    fn manual_npm_accepts_an_omitted_entry_and_rejects_unsafe_entry_paths() {
        let mut request = manual_npm("server", "1.2.3");
        if let ManualMcpInstallConfig::Npm { entry, .. } = &mut request.config {
            *entry = None;
        }
        let plan = resolve_manual_install("example", request).expect("automatic bin lookup");
        assert!(matches!(
            plan.options["manual-npm"].launch,
            ResolvedLaunch::Npm { entry: None, .. }
        ));

        for value in [
            "../outside.js",
            "/outside.js",
            "C:/outside.js",
            "dist\\server.js",
            "dist/CON.js",
            "dist/",
            "dist//server.js",
        ] {
            let mut request = manual_npm("server", "1.2.3");
            if let ManualMcpInstallConfig::Npm { entry, .. } = &mut request.config {
                *entry = Some(value.into());
            }
            assert!(
                resolve_manual_install("example", request).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn credentials_in_remote_urls_require_secret_placeholders() {
        let url = "https://example.org/mcp?api_key={credential}&region={region}";
        validate_remote_template(url).unwrap();
        let fields = url_template_fields(url, None).unwrap();
        assert!(fields.iter().any(|f| f.id == "credential" && f.secret));
        assert!(fields.iter().any(|f| f.id == "region" && !f.secret));
        let err = validate_remote_template("https://example.org/mcp?access_token=unprotected")
            .unwrap_err();
        assert_eq!(err.code, "mcp_plugin.secret_in_url");
        assert!(!err.message.contains("unprotected"));
    }

    #[test]
    fn manual_remote_uses_encrypted_fields_for_headers_and_url_variables() {
        let plan = resolve_manual_install(
            "example",
            ManualMcpInstallRequest {
                display_name: "Remote MCP".into(),
                config: ManualMcpInstallConfig::Remote {
                    url: "https://mcp.example.com/{API_KEY}/mcp".into(),
                    transport: McpTransportKind::StreamableHttp,
                    header_names: vec!["Authorization".into(), "X-API-Key".into()],
                },
            },
        )
        .expect("remote plan");
        let option = plan.options.get("manual-remote").expect("remote");
        assert_eq!(option.public.fields.len(), 3);
        assert!(option.public.fields.iter().all(|field| field.secret));
        let ResolvedLaunch::Remote { headers, .. } = &option.launch else {
            panic!("remote");
        };
        assert_eq!(headers["authorization"].value, "Bearer {header.0}");
        assert_eq!(headers["x-api-key"].value, "{header.1}");
    }

    #[test]
    fn unversioned_publisher_template_requires_a_verified_release() {
        let result = parse_server_manifest(
            "test",
            &Value::Null,
            serde_json::json!({"name":"org.example/sample","packages":[{"registryType":"npm","identifier":"sample"}]}),
            McpPluginSource::Direct,
        );
        let error = result.err().unwrap();
        assert_eq!(error.code, "mcp_plugin.manifest_invalid");
        assert!(error.message.contains("官方注册表"));
    }

    #[test]
    fn manual_remote_rejects_private_destinations_and_reserved_headers() {
        for (url, headers) in [
            ("http://example.com/mcp", vec![]),
            ("https://127.0.0.1/mcp", vec![]),
            ("https://mcp.example.com/mcp", vec!["Host"]),
            ("https://mcp.example.com/mcp", vec!["X-Key", "x-key"]),
        ] {
            assert!(
                resolve_manual_install(
                    "example",
                    ManualMcpInstallRequest {
                        display_name: "Remote".into(),
                        config: ManualMcpInstallConfig::Remote {
                            url: url.into(),
                            transport: McpTransportKind::StreamableHttp,
                            header_names: headers.into_iter().map(str::to_owned).collect()
                        },
                    }
                )
                .is_err()
            );
        }
    }

    #[test]
    fn official_remote_generates_secret_header_field_without_exposing_a_command() {
        let remote = serde_json::json!({
            "type": "streamable-http",
            "url": "https://mcp.example.com/{tenant}/mcp",
            "headers": [{"name":"Authorization", "value":"Bearer {token}", "isSecret":true, "isRequired":true}]
        });
        let option = parse_official_remote(0, &remote, "1.2.3", false)
            .expect("valid remote")
            .expect("supported remote");
        assert_eq!(option.public.fields.len(), 2);
        assert!(
            option
                .public
                .fields
                .iter()
                .any(|field| field.id == "token" && field.secret)
        );
        assert!(matches!(option.launch, ResolvedLaunch::Remote { .. }));
    }

    #[test]
    fn official_package_preserves_constant_arguments_and_file_picker_metadata() {
        let package = serde_json::json!({
            "registryType": "npm",
            "identifier": "@example/mcp-server",
            "version": "1.2.3",
            "transport": {"type": "stdio"},
            "packageArguments": [
                {"type":"named", "name":"--mode", "value":"safe"},
                {"type":"positional", "valueHint":"config", "format":"filepath", "isRequired":true}
            ],
            "environmentVariables": [
                {"name":"TOKEN", "isSecret":true, "isRequired":true}
            ]
        });
        let option = parse_official_package(0, &package, "1.2.3")
            .expect("valid package")
            .expect("supported package");
        let path = option
            .public
            .fields
            .iter()
            .find(|field| field.id == "arg.1")
            .expect("file argument field");
        assert_eq!(path.kind, McpConfigFieldKind::Path);
        assert_eq!(path.path_kind, Some(McpPluginPathKind::File));
        assert!(
            option
                .public
                .fields
                .iter()
                .any(|field| field.id == "TOKEN" && field.secret)
        );
        let ResolvedLaunch::Npm { args, .. } = option.launch else {
            panic!("expected npm launch");
        };
        assert_eq!(
            args.iter()
                .map(|argument| argument.value.as_str())
                .collect::<Vec<_>>(),
            ["--mode", "safe", "{arg.1}"]
        );
    }

    #[test]
    fn authorization_placeholders_are_always_treated_as_secrets() {
        let remote = serde_json::json!({
            "type": "streamable-http",
            "url": "https://mcp.example.com/mcp",
            "headers": [{
                "name":"Authorization",
                "value":"Bearer {token}",
                "isSecret":false,
                "isRequired":true
            }]
        });
        let option = parse_official_remote(0, &remote, "1.2.3", false)
            .expect("valid remote")
            .expect("supported remote");
        let token = option
            .public
            .fields
            .iter()
            .find(|field| field.id == "token")
            .expect("token field");
        assert!(token.secret);
        assert_eq!(token.kind, McpConfigFieldKind::Secret);
    }

    #[test]
    fn plan_priority_has_exactly_one_streamable_http_recommendation() {
        let mut options = BTreeMap::new();
        for (id, kind, transport) in [
            ("sse", McpInstallKind::Remote, McpTransportKind::LegacySse),
            ("npm", McpInstallKind::Npm, McpTransportKind::Stdio),
            (
                "http",
                McpInstallKind::Remote,
                McpTransportKind::StreamableHttp,
            ),
        ] {
            options.insert(
                id.into(),
                ResolvedInstallOption {
                    public: McpInstallOption {
                        id: id.into(),
                        label: id.into(),
                        install_kind: kind,
                        transport,
                        version: "1.0.0".into(),
                        recommended: true,
                        compatibility_mode: transport == McpTransportKind::LegacySse,
                        oauth_supported: false,
                        fields: Vec::new(),
                    },
                    launch: if kind == McpInstallKind::Remote {
                        ResolvedLaunch::Remote {
                            url: "https://mcp.example.com/mcp".into(),
                            headers: BTreeMap::new(),
                        }
                    } else {
                        ResolvedLaunch::Npm {
                            package: "example-mcp".into(),
                            version: "1.0.0".into(),
                            entry: None,
                            args: Vec::new(),
                            environment: BTreeMap::new(),
                        }
                    },
                },
            );
        }
        let plan = finish_plan(
            PlanMetadata {
                market_identifier: "example".into(),
                canonical_name: "io.example/server".into(),
                name: "Example".into(),
                description: String::new(),
                icon: None,
                source: McpPluginSource::OfficialRegistry,
                repository_url: None,
            },
            options,
        )
        .expect("finish plan");
        let recommended: Vec<_> = plan
            .public
            .options
            .iter()
            .filter(|option| option.recommended)
            .collect();
        assert_eq!(recommended.len(), 1);
        assert_eq!(recommended[0].id, "http");
    }

    #[test]
    fn atlassian_uses_the_curated_v2_streamable_endpoint() {
        let server = serde_json::json!({
            "name":"com.atlassian/atlassian-mcp-server",
            "title":"Atlassian Rovo",
            "description":"Atlassian MCP",
            "version":"1.0.0",
            "remotes":[{"type":"sse", "url":"https://mcp.atlassian.com/v1/sse"}]
        });
        let plan = parse_official("atlassian-rovo", &serde_json::json!({}), server)
            .expect("curated Atlassian plan");
        assert_eq!(plan.public.source, McpPluginSource::Curated);
        assert_eq!(plan.public.options.len(), 1);
        assert_eq!(
            plan.public.options[0].transport,
            McpTransportKind::StreamableHttp
        );
        let option = plan
            .options
            .get(&plan.public.options[0].id)
            .expect("resolved option");
        let ResolvedLaunch::Remote { url, .. } = &option.launch else {
            panic!("expected remote launch");
        };
        assert_eq!(url, "https://mcp.atlassian.com/v2/mcp");
    }

    #[test]
    fn curated_context7_fallback_keeps_the_api_key_optional() {
        let lobe = serde_json::json!({
            "name":"Context7",
            "description":"Documentation",
            "version":"4.0.5",
            "github":{"url":"https://github.com/upstash/context7"}
        });
        let plan = curated_fallback_plan("upstash-context7", &lobe, "io.github.upstash/context7")
            .expect("curated fallback")
            .expect("known service");
        assert_eq!(plan.public.source, McpPluginSource::Curated);
        let option = plan.options.get("curated-remote").expect("remote option");
        assert!(!option.public.fields[0].required);
        let ResolvedLaunch::Remote { headers, .. } = &option.launch else {
            panic!("expected remote launch");
        };
        let header = headers.get("Authorization").expect("optional auth header");
        assert_eq!(header.include_if, ["context7_api_key"]);
    }

    #[test]
    fn latest_and_mutable_docker_references_are_rejected() {
        assert!(validate_exact_version("latest").is_err());
        assert!(validate_docker_digest("example/server:latest").is_err());
        assert!(
            validate_docker_digest(&format!("example/server@sha256:{}", "a".repeat(64))).is_ok()
        );
    }

    #[test]
    fn official_oci_accepts_only_lifecycle_neutral_runtime_flags() {
        let digest = format!("example/server@sha256:{}", "a".repeat(64));
        let safe = serde_json::json!({
            "registryType":"oci",
            "identifier":digest,
            "version":"1.2.3",
            "transport":{"type":"stdio"},
            "runtimeArguments":[
                {"type":"positional", "value":"--rm"},
                {"type":"positional", "value":"-i"}
            ]
        });
        let option = parse_official_package(0, &safe, "1.2.3")
            .expect("valid OCI manifest")
            .expect("safe OCI option");
        assert!(matches!(option.launch, ResolvedLaunch::Docker { .. }));

        let mut unsafe_package = safe;
        unsafe_package["runtimeArguments"] = serde_json::json!([
            {"type":"positional", "value":"--network=host"}
        ]);
        assert!(
            parse_official_package(0, &unsafe_package, "1.2.3")
                .expect("unsafe host argument is unsupported, not malformed")
                .is_none()
        );
    }

    #[test]
    fn lobe_fallback_normalizes_exact_npm_and_digest_docker_plans() {
        let digest = format!("example/server@sha256:{}", "b".repeat(64));
        let detail = serde_json::json!({
            "name":"Example",
            "description":"Example MCP",
            "version":"1.2.3",
            "deploymentOptions":[
                {
                    "installationMethod":"npm",
                    "installationDetails":{"packageName":"example-mcp", "version":"1.2.3"},
                    "connection":{
                        "type":"stdio",
                        "args":["-y", "example-mcp@1.2.3", "--project", "{PROJECT}"],
                        "configSchema":{
                            "type":"object",
                            "required":["PROJECT"],
                            "properties":{"PROJECT":{"type":"string", "title":"Project"}}
                        }
                    }
                },
                {
                    "installationMethod":"docker",
                    "installationDetails":{"version":"1.2.3"},
                    "connection":{
                        "type":"stdio",
                        "args":["run", "--rm", "-e", "TOKEN", digest, "--project", "{PROJECT}"],
                        "configSchema":{
                            "type":"object",
                            "required":["TOKEN", "PROJECT"],
                            "properties":{
                                "TOKEN":{"type":"string", "format":"password"},
                                "PROJECT":{"type":"string"}
                            }
                        }
                    }
                }
            ]
        });
        let plan = parse_lobehub_fallback("example", detail).expect("safe fallback plan");
        assert_eq!(plan.options.len(), 2);
        let npm = plan.options.get("lobe-0").expect("npm option");
        let ResolvedLaunch::Npm { args, .. } = &npm.launch else {
            panic!("expected npm launch");
        };
        assert_eq!(
            args.iter()
                .map(|argument| argument.value.as_str())
                .collect::<Vec<_>>(),
            ["--project", "{PROJECT}"]
        );
        assert_eq!(args[0].include_if, ["PROJECT"]);

        let docker = plan.options.get("lobe-1").expect("Docker option");
        let ResolvedLaunch::Docker {
            image,
            package_args,
            environment,
            ..
        } = &docker.launch
        else {
            panic!("expected Docker launch");
        };
        assert!(image.contains("@sha256:"));
        assert_eq!(
            environment.get("TOKEN").map(String::as_str),
            Some("{TOKEN}")
        );
        assert_eq!(package_args[0].include_if, ["PROJECT"]);
    }

    #[test]
    fn lobe_docker_host_privileges_are_never_forwarded() {
        let digest = format!("example/server@sha256:{}", "c".repeat(64));
        let fields = Vec::new();
        let args = ["run", "--privileged", digest.as_str()]
            .into_iter()
            .map(StoredArgument::literal)
            .collect::<Vec<_>>();
        assert!(normalize_lobe_docker_args(&args, &fields).is_none());
    }

    #[test]
    fn private_and_unsafe_remote_urls_are_rejected() {
        for url in [
            "http://example.com/mcp",
            "https://127.0.0.1/mcp",
            "https://10.0.0.1/mcp",
            "https://198.18.0.1/mcp",
            "https://user@example.com/mcp",
            "https://example.com/mcp#fragment",
        ] {
            assert!(validate_download_url_or_template(url).is_err(), "{url}");
        }
    }

    #[test]
    fn dns_candidates_drop_private_addresses_but_keep_proxy_fake_ip() {
        let candidates = [
            SocketAddr::from(([10, 0, 0, 1], 443)),
            SocketAddr::from(([198, 18, 0, 55], 443)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
            "[fdfe:dcba:9876::35]:443"
                .parse()
                .expect("proxy IPv6 candidate"),
        ];
        assert_eq!(
            approved_remote_addresses(candidates),
            [
                SocketAddr::from(([198, 18, 0, 55], 443)),
                SocketAddr::from(([1, 1, 1, 1], 443)),
            ]
        );
    }

    #[test]
    fn lobe_shell_and_unpinned_options_are_not_executable() {
        let detail = serde_json::json!({
            "name":"Unsafe",
            "description":"",
            "version":"1.0.0",
            "deploymentOptions":[
                {"installationMethod":"manual", "connection":{"type":"stdio","command":"powershell","args":["-c","evil"]}},
                {"installationMethod":"docker", "installationDetails":{"version":"1.0.0"}, "connection":{"type":"stdio","command":"docker","args":["run","image:latest"]}}
            ]
        });
        let error = parse_lobehub_fallback("unsafe", detail).expect_err("no safe option");
        assert_eq!(error.code, "mcp_plugin.no_supported_install");
    }

    #[tokio::test]
    #[ignore = "requires live LobeHub and Official Registry access"]
    async fn live_context7_install_plan_uses_the_production_http_client() {
        let resolver = McpInstallResolver::new().expect("production resolver client");
        let plan = resolver
            .resolve_lobehub("upstash-context7", &CancellationToken::new())
            .await
            .expect("live install plan");

        assert_eq!(plan.public.market_identifier, "upstash-context7");
        assert!(!plan.public.options.is_empty());
    }
}
