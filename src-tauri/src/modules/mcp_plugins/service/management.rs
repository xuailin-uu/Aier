//! Desktop-owned MCP management for a single Agent turn.
use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::agent::{AgentMcpSession, AgentMcpTool, ConnectedMcpSession, McpToolReply};
use super::*;
use crate::modules::mcp_market::{McpMarketService, domain::McpMarketSearchRequest};

tokio::task_local! { pub(super) static TURN_CANCELLATION: CancellationToken; }

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum ManagementRequest {
    Search {
        query: String,
        source: Catalog,
    },
    List {
        query: Option<String>,
        page: Option<u16>,
    },
    Inspect {
        plugin_id: String,
    },
    Prepare {
        target: McpInstallTarget,
    },
    PrepareGithub {
        read_only: bool,
    },
    Install {
        plan_id: String,
        option_id: String,
        #[serde(default)]
        values: BTreeMap<String, String>,
    },
    Configure {
        plugin_id: String,
        values: BTreeMap<String, String>,
    },
    Authorize {
        plugin_id: String,
    },
    Test {
        plugin_id: String,
    },
    SetEnabled {
        plugin_id: String,
        enabled: bool,
    },
    Connect {
        plugin_id: String,
    },
    Describe {
        tool: String,
    },
    Call {
        tool: String,
        arguments: Value,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Catalog {
    OfficialRegistry,
    LobeHub,
}

pub(crate) struct AgentMcpManager {
    service: McpPluginService,
    catalog: Option<McpMarketService>,
    task: String,
    installed: HashSet<String>,
    approved: Option<String>,
    connection: Option<ConnectedMcpSession>,
    page_session: Option<AgentMcpSession>,
    slots: Arc<Semaphore>,
}

impl McpPluginService {
    pub fn pending_agent_plans(&self) -> Vec<McpInstallPlan> {
        let mut plans = self.0.plans.lock();
        plans.retain(|_, cached| cached.expires > Instant::now());
        let mut pending: Vec<_> = plans
            .values()
            .filter(|cached| cached.agent_task.is_some())
            .map(|cached| cached.plan.public.clone())
            .collect();
        pending.sort_by(|first, second| second.expires_at.cmp(&first.expires_at));
        pending
    }

    pub(crate) fn agent_manager(
        &self,
        task: &str,
        slots: Arc<Semaphore>,
        catalog: Option<McpMarketService>,
    ) -> AgentMcpManager {
        AgentMcpManager {
            service: self.clone(),
            catalog,
            task: task.into(),
            slots,
            installed: HashSet::new(),
            approved: None,
            page_session: None,
            connection: None,
        }
    }
}

fn management_owner() -> String {
    uuid::Uuid::new_v4().to_string()
}

// The Agent archives results above 4096 bytes and only shows their prefix.
// Keep every callable alias visible, even for 31 tools with large schemas.
fn connected_tools(tools: &[AgentMcpTool]) -> Value {
    let full = json!({"tools": tools});
    if full.to_string().len() <= 4096 {
        return full;
    }
    json!({
        "tools": tools.iter().map(|tool| json!({"name":tool.name})).collect::<Vec<_>>(),
        "schemas": "Use manage_mcp action describe with the returned tool alias for its live inputSchema before calling."
    })
}

// Only metadata crosses the model boundary. In particular, never serialize McpPluginDetail,
// which also contains masked secret previews and user-authorized filesystem paths.
fn summary(plugin: &McpPluginSummary) -> Value {
    json!({"pluginId": plugin.id, "name": plugin.name, "canonicalName": plugin.canonical_name,
        "version": plugin.version, "source": plugin.source, "enabled": plugin.enabled,
        "transport": plugin.transport, "testStatus": plugin.test_status, "toolCount": plugin.tool_count})
}

fn fields(fields: &[McpConfigField]) -> Vec<Value> {
    fields
        .iter()
        .map(|f| {
            json!({"id": f.id, "label": f.label, "kind": f.kind, "required": f.required,
        "description": f.description, "defaultValue": if f.secret || f.kind == McpConfigFieldKind::Path { None } else { f.default_value.as_ref() }, "settingsOnly": f.secret || f.kind == McpConfigFieldKind::Path, "choices":f.choices})
        })
        .collect()
}

fn inspection(detail: &McpPluginDetail) -> Value {
    let values: BTreeMap<_, _> = detail
        .fields
        .iter()
        .filter(|field| {
            !field.secret
                && !matches!(
                    field.kind,
                    McpConfigFieldKind::Path | McpConfigFieldKind::Secret
                )
        })
        .filter_map(|field| detail.values.get(&field.id).map(|value| (&field.id, value)))
        .collect();
    json!({"plugin": summary(&detail.summary), "fields": fields(&detail.fields), "values": values,
        "secretConfigured": detail.secret_configured, "oauthSupported": detail.oauth_supported,
        "oauthConfigured": detail.oauth_configured, "errorCode": detail.last_error_code,
        "errorMessage": detail.last_error_message})
}

fn github_target(read_only: bool) -> McpInstallTarget {
    let (display_name, url) = if read_only {
        (
            "GitHub（只读）",
            "https://api.githubcopilot.com/mcp/readonly",
        )
    } else {
        ("GitHub", "https://api.githubcopilot.com/mcp/")
    };
    McpInstallTarget::Direct {
        direct: ManualMcpInstallRequest {
            display_name: display_name.into(),
            config: ManualMcpInstallConfig::Remote {
                url: url.into(),
                transport: McpTransportKind::StreamableHttp,
                header_names: vec!["Authorization".into()],
            },
        },
    }
}

pub(super) fn validate_plain_fields(
    fields: &[McpConfigField],
    values: &BTreeMap<String, String>,
) -> AppResult<()> {
    if values.keys().any(|id| {
        !fields.iter().any(|f| {
            &f.id == id
                && !f.secret
                && !matches!(
                    f.kind,
                    McpConfigFieldKind::Path | McpConfigFieldKind::Secret
                )
        })
    }) {
        return Err(invalid_request(
            "凭据和路径请在设置中的插件表单填写，只允许修改已声明的普通配置",
        ));
    }
    Ok(())
}

impl AgentMcpManager {
    async fn prepare(&self, owner_id: String, target: McpInstallTarget) -> AppResult<Value> {
        let plan = self
            .service
            .prepare_target(
                PrepareMcpPluginInstallRequest { owner_id, target },
                Some(self.task.clone()),
            )
            .await?;
        Ok(
            json!({"planId": plan.plan_id, "name": plan.name, "source": plan.source, "expiresAt": plan.expires_at,
            "existingPluginId": plan.existing_plugin_id, "options": plan.options.iter().map(|o| json!({
                "optionId": o.id, "kind": o.install_kind, "transport": o.transport, "label": o.label, "oauthSupported": o.oauth_supported, "version": o.version, "recommended": o.recommended,
                "fields": fields(&o.fields)
            })).collect::<Vec<_>>()}),
        )
    }

    pub(crate) async fn connection_consent(
        &self,
        request: &Value,
    ) -> AppResult<Option<(String, String)>> {
        if request["action"] != "connect" {
            return Ok(None);
        }
        let id = request["pluginId"]
            .as_str()
            .ok_or_else(|| invalid_request("缺少插件标识"))?;
        if self.installed.contains(id)
            || self.approved.as_deref() == Some(id)
            || self.service.chat_page_plugin(id).is_some()
        {
            return Ok(None);
        }
        let plugin = self
            .service
            .get(McpPluginIdRequest {
                plugin_id: id.into(),
            })
            .await?
            .summary;
        if !plugin.enabled {
            return Err(AppErrorDto::new(
                "mcp_plugin.disabled",
                "请先启用该 MCP 服务",
            ));
        }
        Ok(Some((plugin.id, plugin.name)))
    }

    pub(crate) fn approve_connection(&mut self, id: String) {
        self.approved = Some(id);
    }

    pub(crate) async fn close(&mut self) -> AppResult<()> {
        self.page_session = None;
        if let Some(mut session) = self.connection.take() {
            session.close().await?;
        }
        Ok(())
    }

    pub(crate) async fn call(
        &mut self,
        arguments: Value,
        cancellation: &CancellationToken,
    ) -> AppResult<McpToolReply> {
        let request = serde_json::from_value(arguments)
            .map_err(|_| invalid_request("MCP 管理工具参数无效"))?;
        if cancellation.is_cancelled() {
            return Err(operation_cancelled());
        }
        TURN_CANCELLATION
            .scope(cancellation.clone(), self.dispatch(request, cancellation))
            .await
    }

    fn session(&self) -> AppResult<&AgentMcpSession> {
        self.page_session
            .as_ref()
            .or(self.connection.as_deref())
            .ok_or_else(|| invalid_request("请先连接 MCP 服务"))
    }

    pub(crate) async fn github_write(
        &self,
        arguments: &Value,
    ) -> AppResult<Option<(&'static str, String)>> {
        if arguments["action"] != "call" {
            return Ok(None);
        }
        let name = arguments["tool"]
            .as_str()
            .ok_or_else(|| invalid_request("缺少 MCP 工具标识"))?;
        self.session()?
            .github_write(name, &arguments["arguments"])
            .await
    }

    async fn dispatch(
        &mut self,
        request: ManagementRequest,
        cancellation: &CancellationToken,
    ) -> AppResult<McpToolReply> {
        // The market requires a bare UUID. Plugin operations accept the same format.
        let owner_id = management_owner();
        let service = self.service.clone();
        let output = match request {
            ManagementRequest::Search { query, source } => {
                let query = query.trim();
                if query.is_empty() || query.len() > 256 || query.chars().any(char::is_control) {
                    return Err(invalid_request("请填写有效的 MCP 搜索词"));
                }
                match source {
                    Catalog::OfficialRegistry => {
                        let resolver = service.0.resolver.clone();
                        let found =
                            service
                                .run_operation(
                                    &owner_id,
                                    None,
                                    "mcp_plugin.search",
                                    PREPARE_TIMEOUT,
                                    |cancel| async move {
                                        resolver.search_registry(query, &cancel).await
                                    },
                                )
                                .await?;
                        json!({"candidates": found})
                    }
                    Catalog::LobeHub => {
                        let catalog = self.catalog.as_ref().ok_or_else(|| {
                            AppErrorDto::new(
                                "mcp_market.unavailable",
                                "LobeHub 搜索不可用，可尝试官方注册表",
                            )
                        })?;
                        let search = catalog.search(McpMarketSearchRequest {
                            owner_id,
                            q: Some(query.to_owned()),
                            category: None,
                            page: 1,
                            page_size: 12,
                            sort: None,
                            order: None,
                        });
                        let page = tokio::select! {
                            biased;
                            _ = cancellation.cancelled() => return Err(operation_cancelled()),
                            result = search => result?,
                        };
                        json!({"candidates": page.items.into_iter().map(|item| json!({
                            "marketIdentifier": item.identifier, "name": item.name,
                            "description": item.description.chars().take(256).collect::<String>()
                        })).collect::<Vec<_>>()})
                    }
                }
            }
            ManagementRequest::List { query, page } => {
                let page = service
                    .list(ListMcpPluginsRequest {
                        query,
                        filter: McpPluginListFilter::All,
                        page: page.unwrap_or(1),
                        page_size: 12,
                    })
                    .await?;
                json!({"items": page.items.iter().map(summary).collect::<Vec<_>>(), "totalPages": page.total_pages})
            }
            ManagementRequest::Inspect { plugin_id } => {
                validate_plugin_id(&plugin_id)?;
                let record = service.0.repository.get(&plugin_id).await?;
                let connection = match &record.install_spec.launch {
                    StoredLaunchSpec::Remote { url, headers } => json!({
                        "origin": reqwest::Url::parse(url).ok().map(|u| u.origin().ascii_serialization()),
                        "headerNames": headers.keys().collect::<Vec<_>>(),
                    }),
                    StoredLaunchSpec::Stdio {
                        environment, args, ..
                    } => json!({
                        "installKind": record.install_kind, "argumentCount": args.len(),
                        "environmentNames": environment.keys().collect::<Vec<_>>(),
                        "artifactInstalled": record.artifact_path.is_some(),
                    }),
                };
                let detail = record_detail(record)?;
                let mut result = inspection(&detail);
                result["connection"] = connection;
                result
            }
            ManagementRequest::Prepare { target } => self.prepare(owner_id, target).await?,
            ManagementRequest::PrepareGithub { read_only } => {
                self.prepare(owner_id, github_target(read_only)).await?
            }
            ManagementRequest::Install {
                plan_id,
                option_id,
                values,
            } => {
                {
                    let plans = service.0.plans.lock();
                    let option = plans
                        .get(&plan_id)
                        .filter(|p| {
                            p.expires > Instant::now()
                                && p.agent_task.as_deref() == Some(&self.task)
                        })
                        .and_then(|p| p.plan.options.get(&option_id))
                        .ok_or_else(|| invalid_request("请选择本次任务生成的有效安装方案和选项"))?;
                    validate_plain_fields(&option.public.fields, &values)?;
                    if option.public.fields.iter().any(|field| {
                        field.required && (field.secret || field.kind == McpConfigFieldKind::Path)
                    }) {
                        return Err(AppErrorDto::new(
                            "mcp_plugin.settings_required",
                            "请在设置 → AI → 插件中继续安装，填写凭据或通过系统选择器授权路径",
                        ));
                    }
                }
                let (plugin, created) = service
                    .install_with_outcome(InstallMcpPluginRequest {
                        owner_id,
                        plan_id,
                        option_id,
                        values,
                    })
                    .await?;
                if created {
                    self.installed.insert(plugin.summary.id.clone());
                }
                summary(&plugin.summary)
            }
            ManagementRequest::Configure { plugin_id, values } => {
                self.close().await?;
                let detail = service
                    .update_configuration(
                        UpdateMcpPluginRequest {
                            owner_id,
                            plugin_id,
                            values,
                        },
                        true,
                    )
                    .await?;
                summary(&detail.summary)
            }
            ManagementRequest::Authorize { plugin_id } => {
                self.close().await?;
                let detail = service
                    .authorize(
                        AuthorizeMcpPluginRequest {
                            owner_id,
                            plugin_id,
                            client_id: None,
                        },
                        None,
                    )
                    .await?;
                inspection(&detail)
            }
            ManagementRequest::Test { plugin_id } => {
                self.close().await?;
                let test = service
                    .test_connection(McpPluginOperationRequest {
                        owner_id,
                        plugin_id,
                    })
                    .await?;
                json!({"status": test.status, "errorCode": test.error_code, "errorMessage": test.error_message, "tools": test.capabilities.tools.len()})
            }
            ManagementRequest::SetEnabled { plugin_id, enabled } => {
                self.close().await?;
                let detail = service
                    .set_enabled(SetMcpPluginEnabledRequest {
                        owner_id,
                        plugin_id,
                        enabled,
                    })
                    .await?;
                summary(&detail.summary)
            }
            ManagementRequest::Connect { plugin_id } => {
                self.close().await?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                let ids = [plugin_id];
                if service.chat_page_plugin(&ids[0]).is_some() {
                    self.page_session = Some(
                        service
                            .page_agent_tools(&ids, cancellation, deadline)
                            .await?,
                    );
                } else if self.installed.contains(&ids[0])
                    || self.approved.as_ref() == Some(&ids[0])
                {
                    self.connection = Some(
                        service
                            .open_agent_session_until(
                                &ids,
                                self.slots.clone(),
                                cancellation,
                                deadline,
                            )
                            .await?,
                    );
                } else {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.tool_not_allowed",
                        "当前对话尚未获准使用该 MCP 服务",
                    ));
                }
                connected_tools(self.session()?.tools())
            }
            ManagementRequest::Describe { tool } => {
                let definition = self
                    .session()?
                    .tools()
                    .iter()
                    .find(|item| item.name == tool)
                    .ok_or_else(|| {
                        AppErrorDto::new("mcp_plugin.tool_not_allowed", "当前连接没有该 MCP 工具")
                    })?;
                json!(definition)
            }
            ManagementRequest::Call { tool, arguments } => {
                return self.session()?.call(&tool, arguments).await;
            }
        };
        Ok(McpToolReply {
            output: output.to_string(),
            is_error: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn management_owner_works_in_both_catalog_and_plugin_operations() {
        let owner = management_owner();
        crate::modules::mcp_market::domain::validate_owner(&owner).unwrap();
        validate_owner(&owner).unwrap();
        assert_ne!(owner, management_owner());
    }

    #[test]
    fn large_discovery_keeps_every_alias_visible_and_small_discovery_keeps_schemas() {
        let mut tools = vec![AgentMcpTool {
            name: "first".into(),
            description: String::new(),
            input_schema: json!({"type":"object"}),
        }];
        assert_eq!(
            connected_tools(&tools)["tools"][0]["inputSchema"]["type"],
            "object"
        );
        tools[0].description = "x".repeat(4096);
        let mut tools = vec![tools[0].clone(); 31];
        for (i, tool) in tools.iter_mut().enumerate() {
            tool.name = format!("{i:064}");
        }
        let index = connected_tools(&tools);
        assert!(index.to_string().len() <= 4096);
        assert_eq!(index["tools"][30]["name"], tools[30].name);
        assert!(index["schemas"].as_str().unwrap().contains("describe"));
    }

    #[test]
    fn github_profiles_bind_the_official_origin_and_keep_pat_in_secret_fields() {
        let writable = github_target(false);
        let readonly = github_target(true);
        assert_ne!(
            writable.storage_identifier().unwrap(),
            readonly.storage_identifier().unwrap()
        );
        for (target, suffix) in [(writable, "/mcp/"), (readonly, "/mcp/readonly")] {
            let id = target.storage_identifier().unwrap();
            let McpInstallTarget::Direct { direct } = target else {
                panic!("expected direct remote")
            };
            let plan = super::super::super::resolver::resolve_manual_install(&id, direct).unwrap();
            let profile = plan.options.values().next().unwrap();
            assert!(profile.public.fields.iter().all(|field| field.secret));
            let super::super::super::resolver::ResolvedLaunch::Remote { url, headers } =
                &profile.launch
            else {
                panic!("expected remote profile")
            };
            assert_eq!(url, &format!("https://api.githubcopilot.com{suffix}"));
            assert_eq!(headers["authorization"].value, "Bearer {header.0}");
            let tools = headers["x-mcp-tools"]
                .value
                .split(',')
                .collect::<HashSet<_>>();
            assert!(tools.len() <= 31);
            assert!(tools.contains("merge_pull_request"));
        }
    }

    #[test]
    fn manual_and_agent_targets_share_public_request_contract() {
        let legacy: PrepareMcpPluginInstallRequest = serde_json::from_value(
            json!({"ownerId":"settings", "marketIdentifier":"calendar","manual":null}),
        )
        .unwrap();
        assert_eq!(legacy.target.storage_identifier().unwrap(), "calendar");
        let registry: PrepareMcpPluginInstallRequest = serde_json::from_value(
            json!({"ownerId":"settings","registryName":"io.example/calendar"}),
        )
        .unwrap();
        assert!(
            registry
                .target
                .storage_identifier()
                .unwrap()
                .starts_with("-registry-")
        );
        assert!(
            serde_json::from_value::<McpInstallTarget>(
                json!({"registryName":"io.example/calendar","marketIdentifier":"other"})
            )
            .is_err()
        );
        assert!(
            McpInstallTarget::Market {
                market_identifier: registry.target.storage_identifier().unwrap(),
                manual: None
            }
            .storage_identifier()
            .is_err()
        );
    }

    #[test]
    fn direct_sources_keep_stable_identity_without_contacting_a_catalog() {
        let input = |name| json!({"direct":{"displayName": name, "config":{"type":"npm","package":"@scope/calendar","version":"1.0.2","args":[],"environmentNames":["API_KEY"]}}});
        let target: McpInstallTarget = serde_json::from_value(input("Calendar")).unwrap();
        let key = target.storage_identifier().unwrap();
        let same: McpInstallTarget = serde_json::from_value(input("日历")).unwrap();
        assert_eq!(same.storage_identifier().unwrap(), key);
        let McpInstallTarget::Direct { direct } = target else {
            panic!("direct")
        };
        let plan =
            crate::modules::mcp_plugins::resolver::resolve_manual_install(&key, direct).unwrap();
        assert_eq!(plan.public.source, McpPluginSource::Direct);
        let fields = &plan.public.options[0].fields;
        assert!(
            validate_plain_fields(
                fields,
                &BTreeMap::from([("API_KEY".into(), "forbidden".into())])
            )
            .is_err()
        );
        assert!(validate_plain_fields(fields, &BTreeMap::new()).is_ok());
    }
}
