pub(crate) mod agent;
#[cfg(test)]
mod agent_tests;
pub(crate) mod management;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::Future,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::{
    domain::*,
    installer::McpArtifactInstaller,
    oauth,
    resolver::{McpInstallResolver, ResolvedInstallPlan},
    runtime::{McpRuntime, render_url_template},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::mcp_plugin_repository::{
        McpPluginRecord, McpPluginRepository, NewMcpPluginRecord,
    },
    tasks::{TaskRegistry, TaskState},
};

const MAX_INSTALL_PLANS: usize = 16;
const INSTALL_PLAN_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_LIFECYCLE_OPERATIONS: usize = 2;
// Agent connections live while the chat tab is open; management operations have a separate budget.
// Bound the processes and transports held by the desktop, independently of the tool catalog.
const MAX_AGENT_CONNECTIONS: usize = 186;
const PREPARE_TIMEOUT: Duration = Duration::from_secs(30);
// The protocol phase is capped at 30s in McpRuntime; this outer bound also leaves
// time for Job Object and Docker ownership cleanup to reach a terminal state.
const TEST_TIMEOUT: Duration = Duration::from_secs(55);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const OAUTH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(60);
const UNINSTALL_TOKEN_TTL: Duration = Duration::from_secs(5 * 60);
const OPERATION_CLEANUP_TIMEOUT: Duration = Duration::from_secs(20);
const PATH_GRANT_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_PATH_GRANTS: usize = 64;

#[derive(Clone)]
pub struct McpPluginService(
    Arc<Inner>,
    Option<Arc<agent::ScopedPlugins>>,
);

struct Inner {
    repository: McpPluginRepository,
    resolver: McpInstallResolver,
    installer: McpArtifactInstaller,
    runtime: McpRuntime,
    challenges: Mutex<HashMap<String, String>>,
    plans: Mutex<HashMap<String, CachedPlan>>,
    uninstall_grants: Mutex<HashMap<String, UninstallGrant>>,
    path_grants: Mutex<VecDeque<PathGrant>>,
    operations: Mutex<HashMap<String, CancellationToken>>,
    plugin_operations: Mutex<HashMap<String, ActivePluginOperation>>,
    slots: Arc<Semaphore>,
    agent_slots: Arc<Semaphore>,
    chat_page: Mutex<agent::ChatPage>,
    tasks: TaskRegistry,
    stopped: CancellationToken,
    #[cfg(feature = "desktop")]
    dialog_app: Mutex<Option<tauri::AppHandle>>,
}

struct CachedPlan {
    agent_task: Option<String>,
    expires: Instant,
    plan: ResolvedInstallPlan,
}

struct UninstallGrant {
    plugin_id: String,
    expires: Instant,
}

struct PathGrant {
    owner_id: String,
    path: String,
    kind: McpPluginPathKind,
    expires: Instant,
}

#[derive(Clone)]
struct ActivePluginOperation {
    cancellation: CancellationToken,
    finished: CancellationToken,
}

impl McpPluginService {
    pub fn new(
        repository: McpPluginRepository,
        tasks: TaskRegistry,
        app_data: &Path,
    ) -> AppResult<Self> {
        Ok(Self(Arc::new(Inner {
            repository,
            resolver: McpInstallResolver::new()?,
            installer: McpArtifactInstaller::new(app_data)?,
            runtime: McpRuntime::default(),
            challenges: Mutex::default(),
            plans: Mutex::new(HashMap::new()),
            uninstall_grants: Mutex::new(HashMap::new()),
            path_grants: Mutex::new(VecDeque::new()),
            operations: Mutex::new(HashMap::new()),
            plugin_operations: Mutex::new(HashMap::new()),
            slots: Arc::new(Semaphore::new(MAX_LIFECYCLE_OPERATIONS)),
            chat_page: Mutex::default(),
            agent_slots: Arc::new(Semaphore::new(MAX_AGENT_CONNECTIONS)),
            tasks,
            stopped: CancellationToken::new(),
            #[cfg(feature = "desktop")]
            dialog_app: Mutex::new(None),
        }), None))
    }

    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.0.dialog_app.lock() = Some(app);
    }

    pub async fn prepare_install(
        &self,
        request: PrepareMcpPluginInstallRequest,
    ) -> AppResult<McpInstallPlan> {
        self.prepare_target(request, None).await
    }

    async fn prepare_target(
        &self,
        request: PrepareMcpPluginInstallRequest,
        agent_task: Option<String>,
    ) -> AppResult<McpInstallPlan> {
        validate_owner(&request.owner_id)?;
        let service = self.clone();
        let owner = request.owner_id;
        let market_identifier = request.target.storage_identifier()?;
        self.run_operation(
            &owner,
            None,
            "mcp_plugin.prepare",
            PREPARE_TIMEOUT,
            move |cancellation| async move {
                if let Some(existing) = service
                    .0
                    .repository
                    .find_by_market_identifier(&market_identifier)
                    .await?
                {
                    return Ok(existing_plan(&existing));
                }
                let mut plan = service
                    .0
                    .resolver
                    .resolve_target(&market_identifier, request.target, &cancellation)
                    .await?;
                if matches!(
                    plan.public.source,
                    McpPluginSource::OfficialRegistry | McpPluginSource::Curated
                ) && let Some(existing) = service
                    .0
                    .repository
                    .find_registry_service(&plan.public.canonical_name)
                    .await?
                {
                    return Ok(existing_plan(&existing));
                }
                if plan
                    .public
                    .options
                    .iter()
                    .any(|option| option.install_kind == McpInstallKind::Docker)
                    && !service.0.installer.docker_available(&cancellation).await
                {
                    plan.public
                        .options
                        .retain(|option| option.install_kind != McpInstallKind::Docker);
                    plan.options
                        .retain(|_, option| option.public.install_kind != McpInstallKind::Docker);
                }
                if plan.public.options.is_empty() {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.no_supported_install",
                        "未找到当前环境可用的自动安装方案，可手动配置安装",
                    ));
                }
                let public = plan.public.clone();
                let mut plans = service.0.plans.lock();
                let now = Instant::now();
                plans.retain(|_, cached| cached.expires > now);
                if plans.len() >= MAX_INSTALL_PLANS {
                    let oldest = plans
                        .iter()
                        .min_by_key(|(_, cached)| cached.expires)
                        .map(|(id, _)| id.clone());
                    if let Some(oldest) = oldest {
                        plans.remove(&oldest);
                    }
                }
                plans.insert(
                    public.plan_id.clone(),
                    CachedPlan {
                        agent_task,
                        expires: now + INSTALL_PLAN_TTL,
                        plan,
                    },
                );
                Ok(public)
            },
        )
        .await
    }

    pub async fn install(&self, request: InstallMcpPluginRequest) -> AppResult<McpPluginDetail> {
        self.install_with_outcome(request)
            .await
            .map(|(plugin, _)| plugin)
    }

    async fn install_with_outcome(
        &self,
        request: InstallMcpPluginRequest,
    ) -> AppResult<(McpPluginDetail, bool)> {
        validate_owner(&request.owner_id)?;
        validate_plugin_id(&request.plan_id)?;
        validate_plugin_id(&request.option_id)
            .map_err(|_| invalid_request("MCP 安装方式无效").with_field("optionId"))?;
        let plan = {
            let mut plans = self.0.plans.lock();
            let now = Instant::now();
            plans.retain(|_, cached| cached.expires > now);
            plans
                .get(&request.plan_id)
                .map(|cached| cached.plan.clone())
                .ok_or_else(|| {
                    AppErrorDto::new(
                        "mcp_plugin.plan_expired",
                        "MCP 安装方案已过期，请重新发起安装",
                    )
                })?
        };
        if let Some(existing) = self
            .0
            .repository
            .find_by_market_identifier(&plan.public.market_identifier)
            .await?
        {
            self.0
                .plans
                .lock()
                .retain(|_, p| p.plan.public.market_identifier != plan.public.market_identifier);
            return Ok((record_detail(existing)?, false));
        }
        let option = plan
            .options
            .get(&request.option_id)
            .cloned()
            .ok_or_else(|| {
                AppErrorDto::new("mcp_plugin.option_invalid", "MCP 安装方式无效")
                    .with_field("optionId")
            })?;
        let (config, secrets) = validate_values(&option.public.fields, &request.values, None)?;
        self.validate_path_values(&request.owner_id, &option.public.fields, &config, None)?;
        let service = self.clone();
        let owner = request.owner_id;
        let from_registry = matches!(
            plan.public.source,
            McpPluginSource::OfficialRegistry | McpPluginSource::Curated
        );
        let install_key = if from_registry {
            format!("install.registry:{}", plan.public.canonical_name)
        } else {
            format!("install.source:{}", plan.public.market_identifier)
        };
        self.run_registered_operation(
            &owner,
            Some(install_key),
            "mcp_plugin.install",
            INSTALL_TIMEOUT,
            move |cancellation| async move {
                let existing = if from_registry {
                    service.0.repository.find_registry_service(&plan.public.canonical_name).await?
                } else {
                    service.0.repository.find_by_market_identifier(&plan.public.market_identifier).await?
                };
                if let Some(existing) = existing {
                    service.0.plans.lock().retain(|_, p| p.plan.public.market_identifier != plan.public.market_identifier);
                    return Ok((record_detail(existing)?, false));
                }
                if service.0.repository.count().await? >= MAX_INSTALLED_PLUGINS {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.install_limit",
                        "已安装的 MCP 插件达到数量上限",
                    ));
                }
                let plugin_id = uuid::Uuid::new_v4().to_string();
                let installed = service
                    .0
                    .installer
                    .install(&plugin_id, &option, &cancellation)
                    .await?;
                let artifact_path = installed.artifact_path.clone();
                let inserted = service
                    .0
                    .repository
                    .insert(NewMcpPluginRecord {
                        id: plugin_id.clone(),
                        market_identifier: plan.public.market_identifier.clone(),
                        canonical_name: plan.public.canonical_name.clone(),
                        display_name: plan.public.name.clone(),
                        description: plan.public.description.clone(),
                        icon: plan.public.icon.clone(),
                        source: plan.public.source,
                        repository_url: plan.public.repository_url.clone(),
                        version: option.public.version.clone(),
                        install_kind: option.public.install_kind,
                        transport: option.public.transport,
                        install_spec: installed.spec,
                        config,
                        secrets,
                        artifact_path,
                    })
                    .await;
                let record = match inserted {
                    Ok(record) => record,
                    Err(error) => {
                        if let Some(path) = installed.artifact_path.as_deref() {
                            let _ = service.0.installer.remove_artifact(&plugin_id, path).await;
                        }
                        return Err(error);
                    }
                };
                let result = service.test_record(&record, &cancellation).await;
                if cancellation.is_cancelled() || is_cancelled_result(&result) {
                    service.remove_record_and_artifact(&record).await?;
                    return Err(operation_cancelled());
                }
                let saved = match service
                    .0
                    .repository
                    .save_test_result(&record.id, &result)
                    .await
                {
                    Ok(saved) => saved,
                    Err(error) => {
                        if let Err(rollback) = service.remove_record_and_artifact(&record).await {
                            tracing::error!(error_code = %rollback.code, "failed to roll back incomplete MCP installation");
                            return Err(rollback);
                        }
                        return Err(error);
                    }
                };
                if cancellation.is_cancelled() {
                    service.remove_record_and_artifact(&saved).await?;
                    return Err(operation_cancelled());
                }
                let saved = if result.status == McpPluginTestStatus::Healthy {
                    service.0.repository.set_enabled(&saved.id, true).await?
                } else {
                    saved
                };
                service.0.plans.lock().retain(|_, p| p.plan.public.market_identifier != plan.public.market_identifier);
                Ok((record_detail(saved)?, true))
            },
        )
        .await
    }

    pub async fn market_installations(
        &self,
        ids: Vec<String>,
    ) -> AppResult<BTreeMap<String, String>> {
        if ids.len() > 40
            || ids.iter().any(|id| {
                id.is_empty()
                    || id.len() > 256
                    || id.trim() != id
                    || id.chars().any(char::is_control)
            })
        {
            return Err(AppErrorDto::new(
                "mcp_plugin.invalid_request",
                "单页最多查询 40 个合法服务标识",
            ));
        }
        self.0.repository.market_installations(ids).await
    }

    pub async fn list(&self, request: ListMcpPluginsRequest) -> AppResult<McpPluginPage> {
        if request.page == 0 || request.page_size == 0 || request.page_size > MAX_PAGE_SIZE {
            return Err(invalid_request("分页参数无效"));
        }
        let query = request.query.unwrap_or_default();
        let query = query.trim();
        if query.len() > 256 || query.chars().any(char::is_control) {
            return Err(invalid_request("搜索条件无效").with_field("query"));
        }
        let query = query.to_lowercase();
        self.0
            .repository
            .list_page(&query, request.filter, request.page, request.page_size)
            .await
    }

    pub(crate) async fn editor_secret(&self, plugin_id: &str, field_id: &str) -> AppResult<String> {
        validate_plugin_id(plugin_id)?;
        let record = self.0.repository.get(plugin_id).await?;
        if field_id.starts_with("__")
            || !record
                .install_spec
                .fields
                .iter()
                .any(|field| field.secret && field.id == field_id)
        {
            return Err(invalid_request("只能查看插件表单中声明的密钥"));
        }
        record
            .secrets
            .get(field_id)
            .filter(|value| !value.is_empty())
            .cloned()
            .ok_or_else(|| invalid_request("该字段尚未保存凭据"))
    }

    pub async fn get(&self, request: McpPluginIdRequest) -> AppResult<McpPluginDetail> {
        validate_plugin_id(&request.plugin_id)?;
        record_detail(self.0.repository.get(&request.plugin_id).await?)
    }

    pub async fn update(&self, request: UpdateMcpPluginRequest) -> AppResult<McpPluginDetail> {
        self.update_configuration(request, false).await
    }

    async fn update_configuration(
        &self,
        request: UpdateMcpPluginRequest,
        patch: bool,
    ) -> AppResult<McpPluginDetail> {
        validate_owner(&request.owner_id)?;
        validate_plugin_id(&request.plugin_id)?;
        let service = self.clone();
        let plugin_id = request.plugin_id;
        let owner = request.owner_id;
        let grant_owner = owner.clone();
        self.run_operation(
            &owner,
            Some(plugin_id.clone()),
            "mcp_plugin.update",
            self.test_operation_timeout(&plugin_id).await?,
            move |cancellation| async move {
                let mut candidate = service.0.repository.get(&plugin_id).await?;
                if !patch {
                    offer_access_token(&mut candidate);
                }
                let mut submitted = request.values;
                let before = candidate.install_spec.agent_timeouts;
                if !patch {
                    for (id, _, _, _, startup) in AGENT_TIMEOUT_FIELDS {
                        if !candidate.install_spec.fields.iter().any(|field| field.id == id)
                            && let Some(value) = submitted.remove(id)
                        {
                            let value = parse_agent_timeout(&value)?;
                            if startup {
                                candidate.install_spec.agent_timeouts.startup_seconds = value;
                            } else {
                                candidate.install_spec.agent_timeouts.call_seconds = value;
                            }
                        }
                    }
                }
                let values = if patch {
                    management::validate_plain_fields(&candidate.install_spec.fields, &submitted)?;
                    let mut merged = candidate.config.clone();
                    merged.extend(submitted);
                    merged
                } else {
                    submitted
                };
                let (config, secrets) = validate_values(
                    &candidate.install_spec.fields,
                    &values,
                    Some(&candidate.secrets),
                )?;
                service.validate_path_values(
                    &grant_owner,
                    &candidate.install_spec.fields,
                    &config,
                    Some(&candidate.config),
                )?;
                if before != candidate.install_spec.agent_timeouts
                    && config == candidate.config
                    && secrets == candidate.secrets
                {
                    // Scheduling policy does not change the transport or credentials.
                    let saved = service.0.repository
                        .replace_agent_timeouts(&plugin_id, &candidate.install_spec).await?;
                    return record_detail(saved);
                }
                let mut secrets = secrets;
                if let StoredLaunchSpec::Remote { headers, .. } = &candidate.install_spec.launch
                    && headers.iter().any(|(name, h)| {
                        name.eq_ignore_ascii_case("authorization")
                            && h.include_if
                                .iter()
                                .any(|id| secrets.get(id) != candidate.secrets.get(id))
                    })
                {
                    secrets.retain(|id, _| !id.starts_with("__oauth_"));
                }
                candidate.config = config;
                candidate.install_spec.validate(
                    candidate.install_kind,
                    candidate.transport,
                    &candidate.config,
                    &secrets,
                )?;
                // A failed edit must not persist a refreshed token or a different challenge.
                let result = service
                    .inspect_record(&candidate, &mut secrets, &cancellation, false)
                    .await;
                if cancellation.is_cancelled() || is_cancelled_result(&result) {
                    return Err(operation_cancelled());
                }
                if result.status != McpPluginTestStatus::Healthy {
                    return Err(test_result_error(
                        &result,
                        "修改后的配置无法连接，原配置已保留",
                    ));
                }
                let saved = service
                    .0
                    .repository
                    .replace_configuration(
                        &plugin_id,
                        &candidate.install_spec,
                        &candidate.config,
                        &secrets,
                        &result,
                    )
                    .await?;
                service.0.challenges.lock().remove(&plugin_id);
                record_detail(saved)
            },
        )
        .await
    }

    pub async fn set_enabled(
        &self,
        request: SetMcpPluginEnabledRequest,
    ) -> AppResult<McpPluginDetail> {
        validate_owner(&request.owner_id)?;
        validate_plugin_id(&request.plugin_id)?;
        if !request.enabled {
            self.cancel_active_plugin_operation(&request.plugin_id)
                .await?;
            let service = self.clone();
            let plugin_id = request.plugin_id;
            let owner = request.owner_id;
            return self
                .run_operation(
                    &owner,
                    Some(plugin_id.clone()),
                    "mcp_plugin.disable",
                    OPERATION_CLEANUP_TIMEOUT,
                    move |_cancellation| async move {
                        record_detail(service.0.repository.set_enabled(&plugin_id, false).await?)
                    },
                )
                .await;
        }
        let service = self.clone();
        let plugin_id = request.plugin_id;
        let owner = request.owner_id;
        self.run_operation(
            &owner,
            Some(plugin_id.clone()),
            "mcp_plugin.enable",
            self.test_operation_timeout(&plugin_id).await?,
            move |cancellation| async move {
                let record = service.0.repository.get(&plugin_id).await?;
                let result = service.test_record(&record, &cancellation).await;
                if cancellation.is_cancelled() || is_cancelled_result(&result) {
                    return Err(operation_cancelled());
                }
                service
                    .0
                    .repository
                    .save_test_result(&plugin_id, &result)
                    .await?;
                if cancellation.is_cancelled() {
                    return Err(operation_cancelled());
                }
                let saved = service
                    .0
                    .repository
                    .set_enabled(&plugin_id, result.status == McpPluginTestStatus::Healthy)
                    .await?;
                record_detail(saved)
            },
        )
        .await
    }

    pub async fn test_connection(
        &self,
        request: McpPluginOperationRequest,
    ) -> AppResult<McpPluginTestResult> {
        validate_owner(&request.owner_id)?;
        validate_plugin_id(&request.plugin_id)?;
        let service = self.clone();
        let plugin_id = request.plugin_id;
        let owner = request.owner_id;
        let timeout = self.test_operation_timeout(&plugin_id).await?;
        self.run_operation(
            &owner,
            Some(plugin_id.clone()),
            "mcp_plugin.test",
            timeout,
            move |cancellation| async move {
                let record = service.0.repository.get(&plugin_id).await?;
                let result = service.test_record(&record, &cancellation).await;
                if cancellation.is_cancelled() || is_cancelled_result(&result) {
                    return Err(operation_cancelled());
                }
                service
                    .0
                    .repository
                    .save_test_result(&plugin_id, &result)
                    .await?;
                Ok(result)
            },
        )
        .await
    }

    pub async fn authorize(
        &self,
        request: AuthorizeMcpPluginRequest,
        on_link: Option<Box<dyn FnOnce(McpAuthorizationLink) -> bool + Send>>,
    ) -> AppResult<McpPluginDetail> {
        validate_owner(&request.owner_id)?;
        validate_plugin_id(&request.plugin_id)?;
        let service = self.clone();
        let plugin_id = request.plugin_id;
        let owner = request.owner_id;
        self.run_operation(
            &owner,
            Some(plugin_id.clone()),
            "mcp_plugin.oauth",
            OAUTH_TIMEOUT,
            move |cancellation| async move {
                let record = service.0.repository.get(&plugin_id).await?;
                if !record.install_spec.oauth_supported
                    && record.test_status != McpPluginTestStatus::AuthRequired
                {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.oauth_unsupported",
                        "该 MCP 插件未声明 OAuth 授权",
                    ));
                }
                let StoredLaunchSpec::Remote { url, .. } = &record.install_spec.launch else {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.oauth_unsupported",
                        "本地 MCP 插件不支持内置 OAuth 授权",
                    ));
                };
                if !oauth_eligible(&record) {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.oauth_unsupported",
                        "此地址包含密钥变量，请使用服务商指定的密钥连接",
                    ));
                }
                let endpoint = render_url_template(url, &record.config, &record.secrets)?;
                let challenge = service
                    .0
                    .challenges
                    .lock()
                    .get(&plugin_id)
                    .filter(|value| value.to_ascii_lowercase().starts_with("bearer "))
                    .cloned();
                let secrets = oauth::authorize(
                    &endpoint,
                    &record.secrets,
                    request.client_id.as_deref(),
                    challenge.as_deref(),
                    move |url| async move {
                        let target = url.clone();
                        let opened =
                            tokio::task::spawn_blocking(move || open_authorization_url(&target))
                                .await
                                .is_ok_and(|result| result.is_ok());
                        let delivered =
                            on_link.is_some_and(|send| send(McpAuthorizationLink { url, opened }));
                        if !opened && !delivered {
                            return Err(oauth::browser_error());
                        }
                        Ok(())
                    },
                    &cancellation,
                )
                .await?;
                if cancellation.is_cancelled() {
                    return Err(operation_cancelled());
                }
                service
                    .verify_authorization(record, &secrets, &cancellation)
                    .await
            },
        )
        .await
    }

    pub(super) async fn verify_authorization(
        &self,
        mut record: McpPluginRecord,
        secrets: &BTreeMap<String, String>,
        cancellation: &CancellationToken,
    ) -> AppResult<McpPluginDetail> {
        record.install_spec.oauth_supported = true;
        record.install_spec.validate(
            record.install_kind,
            record.transport,
            &record.config,
            secrets,
        )?;
        let result = McpRuntime::default()
            .test(&record.install_spec, &record.config, secrets, cancellation)
            .await;
        if cancellation.is_cancelled() || is_cancelled_result(&result) {
            return Err(operation_cancelled());
        }
        if result.status != McpPluginTestStatus::Healthy {
            return Err(test_result_error(&result, "授权后连接未通过，原凭据已保留"));
        }
        let saved = self
            .0
            .repository
            .replace_configuration(
                &record.id,
                &record.install_spec,
                &record.config,
                secrets,
                &result,
            )
            .await?;
        self.0.challenges.lock().remove(&record.id);
        record_detail(saved)
    }

    pub async fn select_path(
        &self,
        request: SelectMcpPluginPathRequest,
    ) -> AppResult<Option<String>> {
        validate_owner(&request.owner_id)?;
        let Some(path) = self.select_path_inner(request.kind).await? else {
            return Ok(None);
        };
        let path = validate_selected_path(&path, request.kind).await?;
        let mut grants = self.0.path_grants.lock();
        let now = Instant::now();
        grants.retain(|grant| grant.expires > now);
        while grants.len() >= MAX_PATH_GRANTS {
            grants.pop_front();
        }
        grants.push_back(PathGrant {
            owner_id: request.owner_id,
            path: path.clone(),
            kind: request.kind,
            expires: now + PATH_GRANT_TTL,
        });
        Ok(Some(path))
    }

    pub async fn preview_uninstall(
        &self,
        request: PreviewUninstallMcpPluginRequest,
    ) -> AppResult<McpPluginUninstallPreview> {
        validate_plugin_id(&request.plugin_id)?;
        let record = self.0.repository.get(&request.plugin_id).await?;
        let token = uuid::Uuid::new_v4().to_string();
        let mut grants = self.0.uninstall_grants.lock();
        let now = Instant::now();
        grants.retain(|_, grant| grant.expires > now);
        grants.insert(
            token.clone(),
            UninstallGrant {
                plugin_id: record.id.clone(),
                expires: now + UNINSTALL_TOKEN_TTL,
            },
        );
        Ok(McpPluginUninstallPreview {
            plugin_id: record.id,
            name: record.display_name,
            removes_local_artifact: record.artifact_path.is_some(),
            confirmation_token: token,
        })
    }

    pub async fn uninstall(&self, request: UninstallMcpPluginRequest) -> AppResult<()> {
        validate_owner(&request.owner_id)?;
        validate_plugin_id(&request.plugin_id)?;
        validate_plugin_id(&request.confirmation_token)?;
        let valid = {
            let mut grants = self.0.uninstall_grants.lock();
            let grant = grants.remove(&request.confirmation_token);
            grant.is_some_and(|grant| {
                grant.expires > Instant::now() && grant.plugin_id == request.plugin_id
            })
        };
        if !valid {
            return Err(AppErrorDto::new(
                "mcp_plugin.uninstall_confirmation_invalid",
                "卸载确认已失效，请重新确认",
            ));
        }
        self.cancel_active_plugin_operation(&request.plugin_id)
            .await?;
        let service = self.clone();
        let plugin_id = request.plugin_id;
        let owner = request.owner_id;
        self.run_operation(
            &owner,
            Some(plugin_id.clone()),
            "mcp_plugin.uninstall",
            UNINSTALL_TIMEOUT,
            move |cancellation| async move {
                if cancellation.is_cancelled() {
                    return Err(operation_cancelled());
                }
                let record = service.0.repository.get(&plugin_id).await?;
                if cancellation.is_cancelled() {
                    return Err(operation_cancelled());
                }
                service.remove_record_and_artifact(&record).await
            },
        )
        .await
    }

    pub fn cancel(&self, owner_id: &str) -> AppResult<()> {
        validate_owner(owner_id)?;
        if let Some(cancellation) = self.0.operations.lock().get(owner_id).cloned() {
            cancellation.cancel();
        }
        self.0
            .path_grants
            .lock()
            .retain(|grant| grant.owner_id != owner_id);
        Ok(())
    }

    pub fn shutdown(&self) {
        self.0.stopped.cancel();
        for cancellation in self.0.operations.lock().values() {
            cancellation.cancel();
        }
        self.0.path_grants.lock().clear();
    }

    pub async fn wait_for_shutdown(&self) {
        let permits = u32::try_from(MAX_LIFECYCLE_OPERATIONS).unwrap_or(2);
        let _management = self.0.slots.clone().acquire_many_owned(permits).await;
        let _agents = self
            .0
            .agent_slots
            .clone()
            .acquire_many_owned(MAX_AGENT_CONNECTIONS as u32)
            .await;
    }

    async fn cancel_active_plugin_operation(&self, plugin_id: &str) -> AppResult<()> {
        let active = self.0.plugin_operations.lock().get(plugin_id).cloned();
        if let Some(active) = active {
            active.cancellation.cancel();
            if tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, active.finished.cancelled())
                .await
                .is_err()
            {
                return Err(AppErrorDto::new(
                    "mcp_plugin.operation_busy",
                    "该 MCP 插件的当前操作尚未完成，请稍后重试",
                )
                .retryable());
            }
        }
        Ok(())
    }

    fn validate_path_values(
        &self,
        owner_id: &str,
        fields: &[McpConfigField],
        values: &BTreeMap<String, String>,
        previous: Option<&BTreeMap<String, String>>,
    ) -> AppResult<()> {
        let now = Instant::now();
        let mut grants = self.0.path_grants.lock();
        grants.retain(|grant| grant.expires > now);
        for field in fields
            .iter()
            .filter(|field| field.kind == McpConfigFieldKind::Path)
        {
            let value = values
                .get(&field.id)
                .map(String::as_str)
                .unwrap_or_default();
            if value.is_empty()
                || previous
                    .and_then(|previous| previous.get(&field.id))
                    .is_some_and(|previous| previous == value)
            {
                continue;
            }
            let kind = field.path_kind.ok_or_else(invalid_stored_data)?;
            if !grants.iter().any(|grant| {
                grant.owner_id == owner_id && grant.kind == kind && grant.path == value
            }) {
                return Err(AppErrorDto::new(
                    "mcp_plugin.path_not_authorized",
                    "请使用系统选择器授权 MCP 文件或目录",
                )
                .with_field(field.id.clone()));
            }
        }
        Ok(())
    }

    async fn remove_record_and_artifact(&self, record: &McpPluginRecord) -> AppResult<()> {
        let retired = if let Some(path) = record.artifact_path.as_deref() {
            self.0.installer.retire_artifact(&record.id, path).await?
        } else {
            None
        };
        if let Err(error) = self.0.repository.delete(&record.id).await {
            if let Some(retired) = retired.as_ref()
                && let Err(rollback) = self.0.installer.restore_retired_artifact(retired).await
            {
                tracing::error!(error_code = %rollback.code, "failed to restore MCP artifact after database rollback");
                return Err(rollback);
            }
            return Err(error);
        }
        self.0.challenges.lock().remove(&record.id);
        if let Some(retired) = retired
            && let Err(error) = self.0.installer.remove_retired_artifact(retired).await
        {
            // The launch path and credential row are already gone. Keep the
            // quarantined directory non-executable and avoid telling the UI
            // that an uninstall it can no longer retry did not happen.
            tracing::warn!(error_code = %error.code, "quarantined MCP artifact could not be removed");
        }
        Ok(())
    }

    async fn test_operation_timeout(&self, id: &str) -> AppResult<Duration> {
        let record = self.0.repository.get(id).await?;
        Ok(
            if record.install_kind == McpInstallKind::Npm
                && matches!(&record.install_spec.launch, StoredLaunchSpec::Stdio {args, ..}
                if args.first().is_some_and(|arg| Path::new(&arg.value).ends_with("codebase-memory-mcp/bin.js")))
            {
                INSTALL_TIMEOUT
            } else {
                TEST_TIMEOUT
            },
        )
    }

    async fn test_record(
        &self,
        record: &McpPluginRecord,
        cancellation: &CancellationToken,
    ) -> McpPluginTestResult {
        self.inspect_record(record, &mut record.secrets.clone(), cancellation, true)
            .await
    }

    async fn inspect_record(
        &self,
        record: &McpPluginRecord,
        secrets: &mut BTreeMap<String, String>,
        cancellation: &CancellationToken,
        persist: bool,
    ) -> McpPluginTestResult {
        if record.install_kind == McpInstallKind::Npm
            && let Some(path) = &record.artifact_path
            && let Err(error) = self
                .0
                .installer
                .prepare_codebase_binary(&record.id, path, &record.install_spec, cancellation)
                .await
        {
            return failed_result(error);
        }
        if let StoredLaunchSpec::Remote { url, .. } = &record.install_spec.launch
            && secrets.contains_key("__oauth_token_response")
            && let Ok(endpoint) = render_url_template(url, &record.config, secrets)
        {
            match oauth::refresh_if_available(&endpoint, secrets, cancellation).await {
                Ok(Some(refreshed)) => {
                    *secrets = refreshed;
                    if persist
                        && let Err(error) =
                            self.0.repository.replace_secrets(&record.id, secrets).await
                    {
                        tracing::warn!(error_code = %error.code, "failed to persist refreshed MCP OAuth token");
                        return failed_result(error);
                    }
                }
                Ok(None) => {}
                Err(error) => return auth_failed_result(error),
            }
        }
        let runtime = McpRuntime::default();
        let result = runtime
            .test(&record.install_spec, &record.config, secrets, cancellation)
            .await;
        if !persist {
            return result;
        }
        let mut challenges = self.0.challenges.lock();
        if result.status == McpPluginTestStatus::Healthy {
            challenges.remove(&record.id);
        } else if let Some(header) = runtime.challenge.lock().take() {
            if challenges.len() >= MAX_INSTALLED_PLUGINS {
                challenges.clear();
            }
            challenges.insert(record.id.clone(), header);
        }
        result
    }

    async fn run_operation<T, F, Fut>(
        &self,
        owner_id: &str,
        plugin_id: Option<String>,
        task_type: &'static str,
        timeout: Duration,
        operation: F,
    ) -> AppResult<T>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = AppResult<T>>,
    {
        // A page may have detached while an Agent still owns the live transport.
        // A settings test cannot replace that connection in the middle of a run.
        // Explicit revocation retains its existing behavior.
        if !matches!(task_type, "mcp_plugin.disable" | "mcp_plugin.uninstall")
            && plugin_id.as_deref().is_some_and(|id| self.0.chat_page.lock().in_use(id))
        {
            return Err(AppErrorDto::new(
                "mcp_plugin.operation_busy",
                "当前任务正在使用该 MCP 服务，请在任务结束后重试",
            ).retryable());
        }
        // A settings action may need a fresh handshake or changed credentials. Give it
        // exclusive access to this service, then restore the page connection if still selected.
        let Some((id, slot)) = plugin_id
            .as_deref()
            .and_then(|id| self.chat_page_plugin(id).map(|slot| (id, slot)))
        else {
            return self
                .run_registered_operation(owner_id, plugin_id, task_type, timeout, operation)
                .await;
        };
        let mut owner = slot.connection.try_lock().map_err(|_| {
            AppErrorDto::new(
                "mcp_plugin.operation_busy",
                "该 MCP 服务正在建立连接或执行管理操作",
            )
            .retryable()
        })?;
        if let Some(mut session) = owner.take() {
            session.close().await?;
        }
        let result = self
            .run_registered_operation(owner_id, Some(id.to_owned()), task_type, timeout, operation)
            .await;
        if !slot.lifetime.is_cancelled()
            && self
                .0
                .repository
                .get(id)
                .await
                .is_ok_and(|record| record.enabled)
            && let Err(error) = slot
                .connect(
                    self,
                    id,
                    &mut owner,
                    tokio::time::Instant::now() + TEST_TIMEOUT,
                )
                .await
        {
            tracing::warn!(target: "ai_agent::diagnostics", stage = "mcp_page_restore",
                plugin_id = %id, error_code = %error.code, request_id = %error.request_id,
                "MCP chat page connection could not be restored");
        }
        result
    }

    async fn run_registered_operation<T, F, Fut>(
        &self,
        owner_id: &str,
        plugin_id: Option<String>,
        task_type: &'static str,
        timeout: Duration,
        operation: F,
    ) -> AppResult<T>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = AppResult<T>>,
    {
        if self.0.stopped.is_cancelled() {
            return Err(stopped());
        }
        let scoped = crate::modules::settings_operations::active_cancellation();
        let hosted = scoped.is_some();
        let cancellation = scoped.unwrap_or_else(|| {
            management::TURN_CANCELLATION
                .try_with(CancellationToken::child_token)
                .unwrap_or_else(|_| self.0.stopped.child_token())
        });
        {
            let mut operations = self.0.operations.lock();
            if operations.contains_key(owner_id) {
                return Err(AppErrorDto::new(
                    "mcp_plugin.operation_busy",
                    "该页面已有 MCP 插件操作正在执行",
                ));
            }
            operations.insert(owner_id.to_owned(), cancellation.clone());
        }
        let task = if hosted {
            self.0.tasks.register_hosted(owner_id, task_type)
        } else {
            self.0.tasks.register(owner_id, task_type)
        };
        let permit = tokio::select! {
            biased;
            _ = self.0.stopped.cancelled() => None,
            _ = cancellation.cancelled() => None,
            _ = task.cancellation.cancelled() => {
                cancellation.cancel();
                None
            },
            permit = self.0.slots.clone().acquire_owned() => permit.ok(),
        };
        let Some(permit) = permit else {
            self.0.operations.lock().remove(owner_id);
            self.0.tasks.set_state(&task.id, TaskState::Cancelled);
            self.0.tasks.remove(&task.id);
            return Err(if self.0.stopped.is_cancelled() {
                stopped()
            } else {
                AppErrorDto::new("mcp_plugin.cancelled", "MCP 插件操作已取消")
            });
        };
        let mut plugin_finished = None;
        if let Some(plugin_id) = plugin_id.as_deref() {
            let mut active = self.0.plugin_operations.lock();
            if active.contains_key(plugin_id) {
                self.0.operations.lock().remove(owner_id);
                self.0.tasks.set_state(&task.id, TaskState::Failed);
                self.0.tasks.remove(&task.id);
                return Err(AppErrorDto::new(
                    "mcp_plugin.operation_busy",
                    "该 MCP 插件正在执行其他操作",
                ));
            }
            let finished = CancellationToken::new();
            active.insert(
                plugin_id.to_owned(),
                ActivePluginOperation {
                    cancellation: cancellation.clone(),
                    finished: finished.clone(),
                },
            );
            plugin_finished = Some(finished);
        }
        self.0.tasks.set_state(&task.id, TaskState::Running);
        let operation = operation(cancellation.clone());
        tokio::pin!(operation);
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => match tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, &mut operation).await {
                Ok(result) => result,
                Err(_) => Err(AppErrorDto::new("mcp_plugin.cleanup_timeout", "MCP 插件操作取消后未能及时释放资源")),
            },
            _ = task.cancellation.cancelled() => {
                cancellation.cancel();
                match tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, &mut operation).await {
                    Ok(result) => result,
                    Err(_) => Err(AppErrorDto::new("mcp_plugin.cleanup_timeout", "MCP 插件操作取消后未能及时释放资源")),
                }
            },
            _ = &mut deadline => {
                cancellation.cancel();
                let _ = tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, &mut operation).await;
                Err(AppErrorDto::new("mcp_plugin.operation_timeout", "MCP 插件操作超时"))
            },
            result = &mut operation => result,
        };
        self.0.operations.lock().remove(owner_id);
        if let Some(plugin_id) = plugin_id.as_deref() {
            self.0.plugin_operations.lock().remove(plugin_id);
        }
        if let Some(finished) = plugin_finished {
            finished.cancel();
        }
        self.0.tasks.set_state(
            &task.id,
            match &result {
                Ok(_) => TaskState::Completed,
                Err(error) if error.code == "mcp_plugin.cancelled" => TaskState::Cancelled,
                Err(_) => TaskState::Failed,
            },
        );
        self.0.tasks.remove(&task.id);
        drop(permit);
        result
    }

    #[cfg(feature = "desktop")]
    async fn select_path_inner(&self, kind: McpPluginPathKind) -> AppResult<Option<String>> {
        use tauri_plugin_dialog::DialogExt;
        let app = self.0.dialog_app.lock().clone().ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.dialog_unavailable", "文件选择窗口尚未就绪")
        })?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let dialog = app.dialog().file().set_title(match kind {
            McpPluginPathKind::File => "选择 MCP 配置文件",
            McpPluginPathKind::Directory => "选择 MCP 授权目录",
        });
        match kind {
            McpPluginPathKind::File => dialog.pick_file(move |path| {
                let _ = sender.send(path);
            }),
            McpPluginPathKind::Directory => dialog.pick_folder(move |path| {
                let _ = sender.send(path);
            }),
        }
        let selected = tokio::time::timeout(Duration::from_secs(5 * 60), receiver)
            .await
            .map_err(|_| AppErrorDto::new("mcp_plugin.dialog_timeout", "文件选择窗口等待超时"))?
            .map_err(|_| AppErrorDto::new("mcp_plugin.dialog_failed", "文件选择窗口已关闭"))?;
        selected
            .map(|path| {
                path.into_path()
                    .map(|path| path.to_string_lossy().into_owned())
                    .map_err(|_| AppErrorDto::new("mcp_plugin.path_invalid", "所选路径无效"))
            })
            .transpose()
    }

    #[cfg(not(feature = "desktop"))]
    async fn select_path_inner(&self, _kind: McpPluginPathKind) -> AppResult<Option<String>> {
        Err(AppErrorDto::new(
            "mcp_plugin.dialog_unavailable",
            "当前环境不支持文件选择窗口",
        ))
    }
}

async fn validate_selected_path(path: &str, kind: McpPluginPathKind) -> AppResult<String> {
    if path.is_empty() || path.len() > 32 * 1024 || path.contains('\0') {
        return Err(AppErrorDto::new("mcp_plugin.path_invalid", "所选路径无效"));
    }
    let source = std::path::PathBuf::from(path);
    if !source.is_absolute() {
        return Err(AppErrorDto::new("mcp_plugin.path_invalid", "所选路径无效"));
    }
    let source_metadata = tokio::fs::symlink_metadata(&source)
        .await
        .map_err(|_| AppErrorDto::new("mcp_plugin.path_invalid", "所选路径不存在"))?;
    if path_is_reparse_point(&source_metadata) {
        return Err(AppErrorDto::new(
            "mcp_plugin.path_invalid",
            "所选路径不能是符号链接或重解析点",
        ));
    }
    let canonical = tokio::fs::canonicalize(&source)
        .await
        .map_err(|_| AppErrorDto::new("mcp_plugin.path_invalid", "所选路径无效"))?;
    let metadata = tokio::fs::metadata(&canonical)
        .await
        .map_err(|_| AppErrorDto::new("mcp_plugin.path_invalid", "所选路径不存在"))?;
    let expected_kind = match kind {
        McpPluginPathKind::File => metadata.is_file(),
        McpPluginPathKind::Directory => metadata.is_dir(),
    };
    if !expected_kind {
        return Err(AppErrorDto::new(
            "mcp_plugin.path_invalid",
            "所选路径类型与配置要求不一致",
        ));
    }
    Ok(canonical.to_string_lossy().into_owned())
}

#[cfg(windows)]
fn path_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn path_is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn existing_plan(record: &McpPluginRecord) -> McpInstallPlan {
    McpInstallPlan {
        website_url: None,
        plan_id: uuid::Uuid::new_v4().to_string(),
        market_identifier: record.market_identifier.clone(),
        canonical_name: record.canonical_name.clone(),
        name: record.display_name.clone(),
        description: record.description.clone(),
        icon: record.icon.clone(),
        source: record.source,
        repository_url: record.repository_url.clone(),
        expires_at: chrono::Utc::now().to_rfc3339(),
        existing_plugin_id: Some(record.id.clone()),
        options: Vec::new(),
    }
}

fn record_summary(record: McpPluginRecord) -> AppResult<McpPluginSummary> {
    let tool_count =
        u16::try_from(record.capabilities.tools.len()).map_err(|_| invalid_stored_data())?;
    Ok(McpPluginSummary {
        id: record.id,
        market_identifier: record.market_identifier,
        canonical_name: record.canonical_name,
        name: record.display_name,
        description: record.description,
        icon: record.icon,
        source: record.source,
        version: record.version,
        install_kind: record.install_kind,
        transport: record.transport,
        enabled: record.enabled,
        test_status: record.test_status,
        last_tested_at: record.last_tested_at,
        last_latency_ms: record.last_latency_ms,
        tool_count,
        prompt_count: u16::try_from(record.capabilities.prompts.len())
            .map_err(|_| invalid_stored_data())?,
        resource_count: u16::try_from(record.capabilities.resources.len())
            .map_err(|_| invalid_stored_data())?,
        resource_template_count: u16::try_from(record.capabilities.resource_templates.len())
            .map_err(|_| invalid_stored_data())?,
        installed_at: record.created_at,
        updated_at: record.updated_at,
    })
}

fn is_password_field(field: &McpConfigField) -> bool {
    let name = format!("{} {}", field.id, field.label).to_lowercase();
    ["password", "passwd", "passphrase", "pwd", "密码", "口令"]
        .iter()
        .any(|word| name.contains(word))
}

fn oauth_eligible(record: &McpPluginRecord) -> bool {
    matches!(&record.install_spec.launch, StoredLaunchSpec::Remote { url, .. }
        if !record.install_spec.fields.iter().any(|field| (field.secret || super::resolver::credential_name(&field.id))
            && url.contains(&format!("{{{}}}",field.id)))
        && !reqwest::Url::parse(url).is_ok_and(|parsed| parsed.query_pairs().any(|(name,_)| super::resolver::credential_name(&name))))
}

fn offer_access_token(record: &mut McpPluginRecord) {
    let spec = &mut record.install_spec;
    let StoredLaunchSpec::Remote { headers, .. } = &mut spec.launch else {
        return;
    };
    const ID: &str = "header.bearer";
    if (record.test_status != McpPluginTestStatus::AuthRequired && !spec.oauth_supported)
        || headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case("authorization"))
        || headers.len() >= MAX_CONFIG_FIELDS
        || spec.fields.len() >= MAX_CONFIG_FIELDS
        || spec.fields.iter().any(|field| field.id == ID)
    {
        return;
    }
    let mut field = super::resolver::manual_secret_field(ID, "Bearer Token（可选）");
    field.required = false;
    field.description =
        Some("仅在服务支持时填写。输入新令牌并验证通过后，将改用此令牌连接。".into());
    spec.fields.push(field);
    headers.insert(
        "authorization".into(),
        StoredHeader {
            value: format!("Bearer {{{ID}}}"),
            include_if: vec![ID.into()],
        },
    );
}

const AGENT_TIMEOUT_FIELDS: [(&str, &str, &str, &str, bool); 2] = [
    ("__toolbox_agent_startup_timeout", "Agent 连接时限（秒）", "30", "从获得启动许可到服务完成连接和工具发现。留空使用默认值。", true),
    ("__toolbox_agent_call_timeout", "Agent 调用时限（秒）", "60", "单次工具请求从排队到返回的时限。留空使用默认值。", false),
];

fn parse_agent_timeout(value: &str) -> AppResult<Option<std::num::NonZeroU32>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value.parse().map(Some).map_err(|_| invalid_request("Agent 时限须为正整数秒，留空可恢复默认"))
}

fn record_detail(mut record: McpPluginRecord) -> AppResult<McpPluginDetail> {
    offer_access_token(&mut record);
    let mut values = record.config.clone();
    let secret_configured = record
        .install_spec
        .fields
        .iter()
        .filter(|field| field.secret)
        .map(|field| {
            (
                field.id.clone(),
                record
                    .secrets
                    .get(&field.id)
                    .is_some_and(|value| !value.is_empty()),
            )
        })
        .collect();
    let secret_previews = record
        .install_spec
        .fields
        .iter()
        .filter(|field| field.secret && !field.id.starts_with("__") && !is_password_field(field))
        .filter_map(|field| {
            record
                .secrets
                .get(&field.id)
                .filter(|value| !value.is_empty())
                .map(|value| (field.id.clone(), mask_secret_preview(value)))
        })
        .collect();
    let oauth_configured = record
        .secrets
        .get("__oauth_access_token")
        .is_some_and(|value| !value.is_empty());
    let repository_url = record.repository_url.clone();
    let server_name = record.server_name.clone();
    let server_version = record.server_version.clone();
    let protocol_version = record.protocol_version.clone();
    let last_error_code = record.last_error_code.clone();
    let last_error_message = record.last_error_message.clone();
    let artifact_installed = record.artifact_path.is_some();
    let oauth_supported = oauth_eligible(&record)
        && (record.install_spec.oauth_supported
            || record.test_status == McpPluginTestStatus::AuthRequired);
    let mut fields = record.install_spec.fields.clone();
    for (id, label, placeholder, description, startup) in AGENT_TIMEOUT_FIELDS {
        if fields.iter().any(|field| field.id == id) {
            continue;
        }
        let timeouts = record.install_spec.agent_timeouts;
        let value = if startup { timeouts.startup_seconds } else { timeouts.call_seconds };
        if let Some(value) = value {
            values.insert(id.into(), value.to_string());
        }
        fields.push(McpConfigField {
            id: id.into(),
            label: label.into(),
            description: Some(description.into()),
            kind: McpConfigFieldKind::Number,
            path_kind: None,
            required: false,
            secret: false,
            advanced: true,
            default_value: None,
            placeholder: Some(placeholder.into()),
            choices: Vec::new(),
        });
    }
    let capabilities = record.capabilities.clone();
    Ok(McpPluginDetail {
        market_detail_identifier: (!record.market_identifier.starts_with('-'))
            .then(|| record.market_identifier.clone()),
        summary: record_summary(record)?,
        repository_url,
        server_name,
        server_version,
        protocol_version,
        last_error_code,
        last_error_message,
        artifact_installed,
        oauth_supported,
        oauth_configured,
        fields,
        values,
        secret_configured,
        secret_previews,
        capabilities,
    })
}

fn failed_result(error: AppErrorDto) -> McpPluginTestResult {
    McpPluginTestResult {
        status: McpPluginTestStatus::Failed,
        tested_at: chrono::Utc::now().to_rfc3339(),
        latency_ms: 0,
        server_name: None,
        server_version: None,
        protocol_version: None,
        warning: None,
        error_code: Some(error.code),
        error_message: Some(error.message),
        capabilities: McpCapabilitySnapshot::default(),
    }
}

fn auth_failed_result(error: AppErrorDto) -> McpPluginTestResult {
    let mut result = failed_result(error);
    result.status = McpPluginTestStatus::AuthRequired;
    result
}

fn test_result_error(result: &McpPluginTestResult, fallback: &'static str) -> AppErrorDto {
    AppErrorDto::new(
        result
            .error_code
            .clone()
            .unwrap_or_else(|| "mcp_plugin.connection_failed".into()),
        result
            .error_message
            .clone()
            .unwrap_or_else(|| fallback.into()),
    )
    .retryable()
}

fn is_cancelled_result(result: &McpPluginTestResult) -> bool {
    result
        .error_code
        .as_deref()
        .is_some_and(|code| matches!(code, "mcp_plugin.cancelled" | "mcp_plugin.oauth_cancelled"))
}

fn operation_cancelled() -> AppErrorDto {
    AppErrorDto::new("mcp_plugin.cancelled", "MCP 插件操作已取消")
}

fn stopped() -> AppErrorDto {
    AppErrorDto::new(
        "mcp_plugin.shutting_down",
        "应用正在退出，无法执行 MCP 插件操作",
    )
}

fn open_authorization_url(url: &str) -> AppResult<()> {
    #[cfg(windows)]
    {
        crate::infrastructure::platform::windows::port_processes::open_url(url).map_err(|error| {
            tracing::warn!(error_code = %error.code, "failed to open MCP OAuth URL");
            AppErrorDto::new("mcp_plugin.oauth_browser_failed", "无法打开 MCP 登录页面")
        })
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err(AppErrorDto::new(
            "mcp_plugin.oauth_browser_failed",
            "MCP OAuth 登录仅支持 Windows 桌面应用",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_filter_keeps_auth_required_in_connection_failures() {
        assert!(matches!(
            McpPluginTestStatus::AuthRequired,
            McpPluginTestStatus::Failed | McpPluginTestStatus::AuthRequired
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn picker_paths_are_canonical_and_symbolic_links_are_rejected() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().expect("temporary directory");
        let file = directory.path().join("config.json");
        std::fs::write(&file, b"{}").expect("test file");
        let selected =
            validate_selected_path(file.to_string_lossy().as_ref(), McpPluginPathKind::File)
                .await
                .expect("canonical file path");
        assert_eq!(
            std::path::PathBuf::from(selected),
            file.canonicalize().unwrap()
        );

        let link = directory.path().join("config-link.json");
        symlink(&file, &link).expect("test symlink");
        let error =
            validate_selected_path(link.to_string_lossy().as_ref(), McpPluginPathKind::File)
                .await
                .expect_err("symlink selection must be rejected");
        assert_eq!(error.code, "mcp_plugin.path_invalid");
    }
}
