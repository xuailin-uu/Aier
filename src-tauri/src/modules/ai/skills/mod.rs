mod browser;
mod cli;
mod ownership;
mod registry;

use super::{
    agent::{AgentEvent, runtime_directory},
    agent_questions::QuestionSession,
    project_git,
    projects::blocking,
    sandbox::{Sandbox, Scope, SkillBackgroundResult},
};
use crate::error::{AppResult, ResultExt};
use base64::{Engine, engine::general_purpose::STANDARD};
use cli::{Cli, Output, Targets, target_path, target_state};
use registry::{Record, Registry, Snapshot, failure, hash, safe_relative, safe_under, valid_name};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const MAX_ACTIVE: usize = 4;
const MAX_BODY_BYTES: usize = 12 * 1024;
const MAX_RESOURCE_BYTES: usize = 4096;
const MAX_PAGE: usize = 30;

pub(crate) struct Launch<'a> {
    pub(super) user_message: &'a str,
    pub(super) scratch: PathBuf,
    pub(super) supports_vision: bool,
    pub(super) resume: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum InstallScope {
    Project,
    User,
}

impl InstallScope {
    fn global(self) -> bool {
        matches!(self, Self::User)
    }

    fn flag(self) -> &'static str {
        if self.global() {
            "--global"
        } else {
            "--project"
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    Search {
        query: String,
        #[serde(default)]
        remote: bool,
        #[serde(default)]
        offset: usize,
    },
    List {
        scope: Option<InstallScope>,
        #[serde(default)]
        offset: usize,
    },
    Inspect {
        id: String,
    },
    Install {
        source: String,
        name: String,
        #[serde(default = "desktop_agents")]
        agents: Vec<String>,
        scope: InstallScope,
        #[serde(default)]
        copy: bool,
    },
    Check {
        name: Option<String>,
        scope: InstallScope,
    },
    Update {
        name: String,
        scope: InstallScope,
    },
    Remove {
        name: String,
        agents: Vec<String>,
        scope: InstallScope,
    },
    Browse {
        id: String,
        url: String,
        #[serde(default)]
        screenshot: bool,
    },
    Activate {
        id: String,
    },
    Doctor {
        id: Option<String>,
    },
    Reload,
    Read {
        id: String,
        path: String,
        #[serde(default)]
        offset: usize,
    },
    Run {
        id: String,
        script: String,
        #[serde(default)]
        args: Vec<String>,
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(rename = "timeoutMs")]
        timeout_ms: Option<u64>,
        #[serde(default)]
        background: bool,
    },
    Status {
        #[serde(rename = "taskId")]
        task_id: String,
    },
    Cancel {
        #[serde(rename = "taskId")]
        task_id: String,
    },
}

#[derive(Default)]
pub(super) struct Session {
    registry: Registry,
    project: Option<PathBuf>,
    home: Option<PathBuf>,
    custom: Vec<PathBuf>,
    active: BTreeMap<String, Snapshot>,
    tools: BTreeSet<String>,
    jobs: BTreeMap<String, Job>,
}

enum Job {
    Running {
        cancel: tokio_util::sync::CancellationToken,
        handle: tokio::task::JoinHandle<AppResult<SkillBackgroundResult>>,
    },
    Collected(Value),
}

fn desktop_agents() -> Vec<String> {
    vec!["codex".into()]
}

fn invalid() -> crate::error::AppErrorDto {
    failure("ai.skill_arguments_invalid", "Skill 操作的参数无效")
}

fn permitted_name(name: &str) -> AppResult<()> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn page_json<T: serde::Serialize>(entries: Vec<T>, offset: usize) -> Value {
    let total = entries.len();
    json!({
        "items": entries.into_iter().skip(offset).take(MAX_PAGE).collect::<Vec<_>>(),
        "nextOffset": (offset.saturating_add(MAX_PAGE) < total).then(|| offset + MAX_PAGE),
    })
}

fn valid_source(source: &str) -> bool {
    let (repo, reference) = source
        .split_once('@')
        .map_or((source, None), |(repo, r)| (repo, Some(r)));
    let repo = repo.strip_prefix("https://github.com/").unwrap_or(repo);
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    let safe = |text: &str| {
        !text.is_empty()
            && text.len() <= 100
            && !text.starts_with(['.', '-'])
            && text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    safe(owner) && safe(name) && reference.is_none_or(|r| r.split('/').all(safe) && r.len() <= 128)
}

fn candidate(record: &Record) -> Value {
    json!({"id":record.id, "name":record.name, "source":record.source, "description":record.description.chars().take(400).collect::<String>(),
        "status":record.status, "compatibility":record.compatibility, "revision":record.revision})
}

fn snapshots(active: &BTreeMap<String, Snapshot>) -> Value {
    json!(active.values().map(|snapshot| json!({
        "skillId":snapshot.record.id, "revision":snapshot.record.revision, "contentHash":snapshot.record.content_hash,
        "rootDir": format!("/skills/{}", &snapshot.record.content_hash[..16]),
        "body":snapshot.body, "resources":snapshot.files.keys().take(40).collect::<Vec<_>>(),
        "tools":snapshot.record.requirements.tools, "reason":snapshot.reason, "state":"active",
    })).collect::<Vec<_>>())
}

fn split_directive(message: &str) -> Option<(&str, &str)> {
    let source = message.strip_prefix("/skill:")?;
    let end = source.find(char::is_whitespace).unwrap_or(source.len());
    Some((&source[..end], source[end..].trim_start()))
}

impl Session {
    pub async fn start(
        scope: &Scope<'_>,
        user_message: &str,
        resume: bool,
        tools: BTreeSet<String>,
    ) -> AppResult<(Self, Value)> {
        let project = scope.project.map(|run| run.directory().to_path_buf());
        let home = std::env::home_dir().filter(|path| path.is_absolute());
        let custom = std::env::var_os("TOOLBOX_SKILL_DIRS")
            .map(|value| std::env::split_paths(&value).take(16).collect())
            .unwrap_or_default();
        let mut session = Self {
            project,
            home,
            custom,
            tools,
            ..Self::default()
        };
        session.reload(scope).await?;
        if resume {
            for value in scope.store.skill_activations().await? {
                let snapshot: Snapshot = serde_json::from_str(&value).map_err(|_| invalid())?;
                if snapshot.record.content_hash.len() != 64
                    || snapshot.record.content_hash != registry::content_hash(&snapshot.files)
                {
                    return Err(invalid());
                }
                session.active.insert(snapshot.record.id.clone(), snapshot);
            }
        }
        let mut explicit = None;
        if let Some((id, parameters)) = split_directive(user_message) {
            let result = if resume {
                session
                    .registry
                    .resolve(id)
                    .ok()
                    .and_then(|record| session.active.get(&record.id))
                    .or_else(|| session.active.get(id))
                    .or_else(|| {
                        session
                            .active
                            .values()
                            .find(|entry| entry.reason == "explicit" && entry.record.name == id)
                    })
                    .map(|entry| entry.record.id.clone())
                    .ok_or_else(|| failure("ai.skill_not_found", "无法恢复此前显式激活的 Skill"))
            } else {
                session
                    .activate(scope, "explicit-skill", id, "explicit")
                    .await
            };
            explicit = Some(match result {
                Ok(id) => json!({"id":id,"parameters":parameters}),
                Err(error) => json!({"error":error.message, "code":error.code}),
            });
        }
        let mut candidates: Vec<_> = session
            .registry
            .records
            .values()
            .filter(|record| record.status != "blocked")
            .collect();
        let request = user_message.to_lowercase();
        candidates.sort_by_key(|record| {
            let exact = request.contains(record.name.as_str());
            let words = request
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.chars().count() >= 3)
                .take(64)
                .filter(|word| {
                    record.name.contains(word) || record.description.to_lowercase().contains(word)
                })
                .count();
            (
                !exact,
                std::cmp::Reverse(words),
                record.source != "project",
                record.id.clone(),
            )
        });
        let catalog = candidates
            .into_iter()
            .take(12)
            .map(candidate)
            .collect::<Vec<_>>();
        let projection = snapshots(&session.active);
        Ok((
            session,
            json!({"catalog":catalog, "explicit":explicit, "activations":projection}),
        ))
    }

    async fn reload(&mut self, scope: &Scope<'_>) -> AppResult<()> {
        let (project, home, custom) =
            (self.project.clone(), self.home.clone(), self.custom.clone());
        self.registry = blocking(scope.slots.clone(), move || {
            Ok(Registry::scan(project.as_deref(), home.as_deref(), &custom))
        })
        .await?;
        Ok(())
    }

    async fn snapshot(&self, scope: &Scope<'_>, id: &str, reason: &str) -> AppResult<Snapshot> {
        let record = self.registry.resolve(id)?.clone();
        let base = if record.source == "project" {
            self.project.as_deref()
        } else if record.source == "user" {
            self.home.as_deref()
        } else {
            record.root_dir.parent().and_then(Path::parent)
        }
        .ok_or_else(invalid)?
        .to_path_buf();
        let reason = reason.to_owned();
        let custom = self.custom.clone();
        blocking(scope.slots.clone(), move || {
            let mut record = record;
            let resolved = registry::package_dir(&base, &record.root_dir, &record.source, &custom)
                .ok_or_else(|| failure("ai.skill_blocked", "Skill 目录失效或链接目标未经注册"))?;
            let installed_path = std::mem::replace(&mut record.root_dir, resolved);
            let mut snapshot = registry::snapshot(&record, &reason)?;
            snapshot.record.root_dir = installed_path;
            Ok(snapshot)
        })
        .await
    }

    async fn activate(
        &mut self,
        scope: &Scope<'_>,
        call: &str,
        id: &str,
        reason: &str,
    ) -> AppResult<String> {
        let mut snapshot = self.snapshot(scope, id, reason).await?;
        let key = snapshot.record.id.clone();
        if snapshot.body.len() > MAX_BODY_BYTES {
            // Keep the full manifest in the pinned files and only project its first page.
            let end = snapshot.body.floor_char_boundary(MAX_RESOURCE_BYTES);
            snapshot.body.truncate(end);
            snapshot.body.push_str(&format!("\n[Continue reading this revision with skills read, path SKILL.md, byte offset {end}.]"));
        }
        if self.active.get(&key).is_some_and(|old| {
            old.record.content_hash == snapshot.record.content_hash
                && old.record.revision == snapshot.record.revision
        }) {
            return Ok(key);
        }
        if self.active.len() >= MAX_ACTIVE && !self.active.contains_key(&key) {
            return Err(failure(
                "ai.skill_activation_limit",
                "当前任务已达到 4 个激活 Skill 的上限",
            ));
        }
        let id = format!("skill-activate-{}", hash(call.as_bytes()));
        let args = json!({"skillId":key,"revision":snapshot.record.revision,"contentHash":snapshot.record.content_hash,"reason":reason});
        let snapshot = if let Some((data, false)) = scope
            .store
            .begin_operation(&id, "skills.activation", &args)
            .await?
        {
            serde_json::from_str(&data).map_err(|_| invalid())?
        } else {
            scope
                .store
                .finish_operation(
                    &id,
                    &serde_json::to_string(&snapshot).map_err(|_| invalid())?,
                    false,
                )
                .await?;
            snapshot
        };
        self.active.insert(key.clone(), snapshot);
        Ok(key)
    }

    fn pinned(&self, id: &str) -> AppResult<&Snapshot> {
        self.active
            .get(id)
            .ok_or_else(|| failure("ai.skill_not_active", "请先通过完整 ID 激活该 Skill"))
    }

    fn cli(
        &self,
        scope: &Scope<'_>,
        launch: &Launch<'_>,
        selection: Option<InstallScope>,
    ) -> AppResult<Cli> {
        let home = self
            .home
            .clone()
            .ok_or_else(|| failure("ai.skill_home_missing", "无法定位当前用户目录"))?;
        let cwd = if selection.is_some_and(InstallScope::global) {
            home.clone()
        } else if let Some(project) = &self.project {
            project.clone()
        } else if selection.is_none() {
            home.clone()
        } else {
            return Err(failure("ai.skill_project_missing", "需先选择项目目录"));
        };
        Ok(Cli {
            cwd,
            home,
            runtime: runtime_directory()?,
            temp: launch.scratch.clone(),
            slots: scope.slots.clone(),
            cancellation: scope.cancellation.clone(),
        })
    }

    pub async fn dispatch(
        &mut self,
        scope: &Scope<'_>,
        launch: &Launch<'_>,
        sandbox: &mut Sandbox,
        call: &str,
        arguments: Value,
        on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
    ) -> AppResult<Value> {
        let request: Request = serde_json::from_value(arguments).map_err(|_| invalid())?;
        let reader = call.starts_with("context-reader:");
        if reader && !matches!(request, Request::Read { .. }) {
            return Err(invalid());
        }
        match request {
            Request::Search {
                query,
                remote,
                offset,
            } => {
                let query = query.trim();
                if query.is_empty()
                    || query.starts_with('-')
                    || query.len() > 200
                    || query.chars().any(char::is_control)
                {
                    return Err(invalid());
                }
                let lower = query.to_lowercase();
                let entries = self
                    .registry
                    .records
                    .values()
                    .filter(|item| {
                        let source = format!("{} {} {}", item.name, item.description, item.id)
                            .to_lowercase();
                        lower.split_whitespace().all(|term| source.contains(term))
                    })
                    .map(candidate)
                    .collect();
                let remote = if remote {
                    let result = self
                        .cli(scope, launch, None)?
                        .run(vec!["find".into(), query.into()])
                        .await?;
                    Some(result.search_page(offset))
                } else {
                    None
                };
                Ok(json!({"local":page_json(entries, offset),"remote":remote}))
            }
            Request::List {
                scope: choice,
                offset,
            } => {
                let mut installed = Vec::new();
                for location in [InstallScope::Project, InstallScope::User] {
                    if choice.is_some_and(|choice| choice.global() != location.global())
                        || location.global() && self.home.is_none()
                        || !location.global() && self.project.is_none()
                    {
                        continue;
                    }
                    let cli = self.cli(scope, launch, Some(location))?;
                    let result = cli
                        .run(with_global(vec!["list".into(), "--json".into()], location))
                        .await?;
                    let mut rows = cli_rows(&result)?;
                    let directory = cli.root(location.global()).to_owned();
                    let scratch = launch.scratch.clone();
                    rows = blocking(scope.slots.clone(), move || {
                        for row in &mut rows {
                            if let Some(name) = row["name"].as_str().filter(|name| valid_name(name))
                                && let Some(known) = ownership::load(&scratch, &directory, name)?
                            {
                                row["placements"] = json!(known.targets);
                            }
                        }
                        Ok(rows)
                    })
                    .await?;
                    installed.extend(rows);
                }
                let local = self
                    .registry
                    .records
                    .values()
                    .filter(|entry| {
                        choice.is_none_or(|choice| {
                            entry.source == if choice.global() { "user" } else { "project" }
                        })
                    })
                    .map(candidate)
                    .collect();
                Ok(
                    json!({"local":page_json(local, offset),"cli":page_json(installed,offset),"diagnostics":self.registry.diagnostics}),
                )
            }
            Request::Inspect { id } => {
                let record = self.registry.resolve(&id)?;
                if record.status == "blocked" {
                    return Ok(json!({"skill":record,"resources":[]}));
                }
                let snapshot = self.snapshot(scope, &id, "inspection").await?;
                Ok(
                    json!({"skill":snapshot.record,"resources":snapshot.files.keys().collect::<Vec<_>>(),
                    "active":self.active.get(&snapshot.record.id).map(|active| &active.record.revision)}),
                )
            }
            Request::Browse {
                id,
                url,
                screenshot,
            } => {
                if screenshot && !launch.supports_vision {
                    return Err(failure(
                        "ai.model_no_vision",
                        "当前模型不支持读图，请使用网页文本",
                    ));
                }
                let pin = self.pinned(&id)?;
                if pin.record.name != "ego-browser" {
                    return Err(invalid());
                }
                let url = super::message_links::validate_link(&url)?;
                let cli = self.cli(scope, launch, Some(InstallScope::User))?;
                browser::visit(&cli, &url, &pin.record, scope, call, screenshot, on_event).await
            }
            Request::Activate { id } => {
                let id = self.activate(scope, call, &id, "automatic").await?;
                Ok(json!({"result":{"activated":id},"activations":snapshots(&self.active)}))
            }
            Request::Reload => {
                self.reload(scope).await?;
                let active: Vec<_> = self.active.values().map(|snapshot| json!({
                    "skillId":snapshot.record.id,"revision":snapshot.record.revision,"state":"active",
                    "registeredRevision":self.registry.records.get(&snapshot.record.id).map(|entry| &entry.revision)
                })).collect();
                Ok(
                    json!({"registered":self.registry.records.len(),"diagnostics":self.registry.diagnostics,"pinned":active}),
                )
            }
            Request::Read { id, path, offset } => {
                let pin = self.pinned(&id)?;
                if !safe_relative(Path::new(&path)) || path.contains('\\') {
                    return Err(invalid());
                }
                let content = pin.files.get(&path).ok_or_else(|| {
                    failure("ai.skill_resource_missing", "该资源不存在于已激活修订")
                })?;
                let text = std::str::from_utf8(content).map_err(|_| {
                    failure("ai.skill_resource_binary", "二进制资源只能由技能脚本使用")
                })?;
                if offset > text.len() || !text.is_char_boundary(offset) {
                    return Err(invalid());
                }
                let mut end = text.len().min(offset + MAX_RESOURCE_BYTES);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                Ok(
                    json!({"skillId":id,"revision":pin.record.revision,"path":path,"text":&text[offset..end],
                    "nextOffset":(end < text.len()).then_some(end)}),
                )
            }
            Request::Run {
                id,
                script,
                args,
                cwd,
                env,
                timeout_ms,
                background,
            } => {
                let pin = self.pinned(&id)?;
                let dir = format!("/skills/{}", &pin.record.content_hash[..16]);
                let runtime = match Path::new(&script).extension().and_then(|ext| ext.to_str()) {
                    Some("py") => "python",
                    Some("js" | "mjs" | "cjs") => "node",
                    Some("sh") => "bash",
                    _ => {
                        return Err(failure(
                            "ai.skill_interpreter_unsupported",
                            "支持 .py、.js、.mjs、.cjs 和 .sh 脚本",
                        ));
                    }
                };
                if !script.starts_with("scripts/")
                    || !safe_relative(Path::new(&script))
                    || !pin.files.contains_key(&script)
                {
                    return Err(failure(
                        "ai.skill_resource_missing",
                        "脚本必须位于已激活修订的 scripts/ 目录",
                    ));
                }
                if scope.project.is_some_and(|project| !project.writable()) {
                    return Err(failure(
                        "ai.agent_tool_not_allowed",
                        "该项目未授权执行可写脚本",
                    ));
                }
                let files = pin
                    .files
                    .iter()
                    .map(|(path, bytes)| (path.clone(), STANDARD.encode(bytes)))
                    .collect();
                let command = Sandbox::prepare_skill(
                    scope,
                    call,
                    &pin.record.id,
                    &pin.record.revision,
                    &pin.record.content_hash,
                    dir,
                    files,
                    runtime,
                    script,
                    args,
                    cwd,
                    env,
                    timeout_ms,
                )?;
                if !background {
                    return sandbox.run_skill(scope, call, command).await;
                }
                let task_id = format!("skill-job-{}", &hash(call.as_bytes())[..32]);
                if let Some(job) = self.jobs.get(&task_id) {
                    return Ok(match job {
                        Job::Running { .. } => json!({"status":"running","taskId":task_id}),
                        Job::Collected(value) => value.clone(),
                    });
                }
                if self.jobs.len() >= 16
                    || self
                        .jobs
                        .values()
                        .any(|job| matches!(job, Job::Running { .. }))
                {
                    return Err(failure(
                        "ai.skill_background_limit",
                        "请先查询或取消当前后台 Skill 任务",
                    ));
                }
                // The background worker owns an immutable view of the task's current workspace.
                let view = sandbox.read_view(scope, None).await?;
                let marker = json!({"taskId":task_id,"status":"interrupted"});
                if let Some((_, _)) = scope
                    .store
                    .begin_operation(&task_id, "skills.background", &json!({"taskId":task_id}))
                    .await?
                {
                    return Ok(marker);
                }
                scope
                    .store
                    .finish_operation(&task_id, &marker.to_string(), false)
                    .await?;
                let cancel = scope.cancellation.child_token();
                let token = cancel.clone();
                let project = scope.project.cloned();
                let store = scope.store.clone();
                let slots = scope.slots.clone();
                let job = task_id.clone();
                let handle = tokio::spawn(async move {
                    let scope = Scope {
                        project: project.as_ref(),
                        store: &store,
                        slots,
                        cancellation: &token,
                    };
                    view.run_skill_background(&scope, &job, command).await
                });
                self.jobs
                    .insert(task_id.clone(), Job::Running { cancel, handle });
                Ok(json!({"taskId":task_id,"status":"running"}))
            }
            Request::Status { task_id } => self.job(scope, sandbox, &task_id, false).await,
            Request::Cancel { task_id } => self.job(scope, sandbox, &task_id, true).await,
            Request::Doctor { id } => self.doctor(scope, launch, sandbox, id.as_deref()).await,
            Request::Check {
                name,
                scope: location,
            } => {
                if let Some(name) = &name {
                    permitted_name(name)?;
                }
                let cli = self.cli(scope, launch, Some(location))?;
                let mut args = vec!["check".into(), location.flag().into()];
                args.extend(name);
                Ok(json!({"cli":cli.run(args).await?}))
            }
            Request::Install {
                source,
                name,
                agents,
                scope: location,
                copy,
            } => {
                if !valid_source(&source) && !Path::new(&source).is_absolute() {
                    return Err(failure(
                        "ai.skill_source_invalid",
                        "请使用 GitHub owner/repo 或本范围已登记的 Skill 安装目录",
                    ));
                }
                self.mutate(
                    scope,
                    launch,
                    sandbox,
                    call,
                    location,
                    &name,
                    Mutation::Install {
                        source,
                        agents,
                        copy,
                    },
                    on_event,
                )
                .await
            }
            Request::Update {
                name,
                scope: location,
            } => {
                self.mutate(
                    scope,
                    launch,
                    sandbox,
                    call,
                    location,
                    &name,
                    Mutation::Update,
                    on_event,
                )
                .await
            }
            Request::Remove {
                name,
                agents,
                scope: location,
            } => {
                self.mutate(
                    scope,
                    launch,
                    sandbox,
                    call,
                    location,
                    &name,
                    Mutation::Remove { agents },
                    on_event,
                )
                .await
            }
        }
    }

    async fn job(
        &mut self,
        scope: &Scope<'_>,
        sandbox: &mut Sandbox,
        id: &str,
        stop: bool,
    ) -> AppResult<Value> {
        let Some(job) = self.jobs.remove(id) else {
            return Err(failure(
                "ai.skill_background_unavailable",
                "当前任务没有该后台执行记录，可能在恢复前已中断",
            ));
        };
        let result = match job {
            Job::Collected(result) => result,
            Job::Running { cancel, handle } => {
                if stop {
                    cancel.cancel();
                } else if !handle.is_finished() {
                    self.jobs
                        .insert(id.to_owned(), Job::Running { cancel, handle });
                    return Ok(json!({"taskId":id,"status":"running"}));
                }
                let completed = handle
                    .await
                    .app_error("ai.skill_background_failed", "后台 Skill 执行中断")
                    .and_then(|result| result);
                match completed {
                    Ok(result) => match sandbox.collect_skill_background(scope, id, result).await {
                        Ok(receipt) => receipt,
                        Err(error) => {
                            json!({"taskId":id,"status":"failed","error":error.code,"message":error.message})
                        }
                    },
                    Err(error) => {
                        json!({"taskId":id,"status":"failed","error":error.code,"message":error.message})
                    }
                }
            }
        };
        self.jobs
            .insert(id.to_owned(), Job::Collected(result.clone()));
        Ok(result)
    }

    pub async fn close(&mut self) -> AppResult<()> {
        for job in std::mem::take(&mut self.jobs).into_values() {
            if let Job::Running { cancel, handle } = job {
                cancel.cancel();
                handle
                    .await
                    .app_error("ai.skill_background_failed", "无法确认后台 Skill 已退出")??;
            }
        }
        Ok(())
    }

    async fn doctor(
        &mut self,
        scope: &Scope<'_>,
        launch: &Launch<'_>,
        sandbox: &mut Sandbox,
        id: Option<&str>,
    ) -> AppResult<Value> {
        let owned = id
            .map(|id| self.registry.resolve(id).cloned())
            .transpose()?;
        let record = owned.as_ref();
        let mut missing_tools = Vec::new();
        let mut credentials = Vec::new();
        let mut requirements = Vec::new();
        if let Some(record) = record {
            for tool in &record.requirements.tools {
                if !self.tools.contains(tool) {
                    missing_tools.push(tool);
                }
            }
            for key in &record.requirements.credentials {
                // The worker clears its environment. MCP credentials are held by the connected service.
                credentials.push(json!({"name":key,"availableInSandbox":false}));
            }
            requirements.extend(
                record
                    .requirements
                    .commands
                    .iter()
                    .map(|name| ("command", name.as_str())),
            );
            for package in &record.requirements.packages {
                requirements.push(package.split_once(':').unwrap_or(("python", package)));
            }
            let inspected = if record.status != "blocked" {
                self.snapshot(scope, &record.id, "diagnosis").await.ok()
            } else {
                None
            };
            if let Some(active) = &inspected {
                for (extension, program) in [
                    (".py", "python3"),
                    (".js", "node"),
                    (".mjs", "node"),
                    (".cjs", "node"),
                    (".sh", "bash"),
                ] {
                    if active
                        .files
                        .keys()
                        .any(|name| name.starts_with("scripts/") && name.ends_with(extension))
                    {
                        requirements.push(("command", program));
                    }
                }
            }
        } else {
            requirements.extend([
                ("command", "python3"),
                ("command", "node"),
                ("command", "bash"),
            ]);
        }
        requirements.sort_unstable();
        requirements.dedup();
        let probe = sandbox.skill_doctor(scope, &requirements).await;
        let cli = self.cli(scope, launch, None)?;
        let version = cli
            .run(vec!["--version".into()])
            .await
            .map(|output| output.stdout)
            .ok();
        let checks = probe.as_ref().ok();
        let ready = checks.is_some_and(|value| value["exitCode"] == 0)
            && missing_tools.is_empty()
            && credentials.is_empty()
            && record.is_none_or(|record| record.status != "blocked");
        let status = if ready {
            "ready"
        } else if record.is_some_and(|record| record.status == "blocked") {
            "blocked"
        } else {
            "installed"
        };
        if let Some(entry) = record.and_then(|record| self.registry.records.get_mut(&record.id)) {
            entry.status = status.into();
        }
        Ok(
            json!({"skillId":record.map(|record| &record.id),"status":status,"cliVersion":version,
            "compatibility":record.and_then(|record| record.compatibility.as_deref()), "missingTools":missing_tools,
            "credentials":credentials,"probe":checks,"probeError":probe.err().map(|error| error.message),
            "diagnostics":record.map(|record| &record.diagnostics),
            "suggestions":["按 probe 中的缺失项使用已授权执行工具准备依赖", "按 missingTools 选择并连接所需 MCP", "通过受支持的 MCP 配置凭据；不要将凭据值贴入聊天"]}),
        )
    }
}

fn with_global(mut args: Vec<String>, scope: InstallScope) -> Vec<String> {
    if scope.global() {
        args.push("--global".into());
    }
    args
}

fn cli_rows(result: &Output) -> AppResult<Vec<Value>> {
    if result.exit_code != Some(0) || result.truncated {
        return Err(failure(
            "ai.skill_cli_failed",
            "无法读取完整的 Vercel CLI 安装清单",
        ));
    }
    serde_json::from_str(&result.stdout)
        .map_err(|_| failure("ai.skill_cli_failed", "Vercel CLI 返回无效的安装清单"))
}

enum Mutation {
    Install {
        source: String,
        agents: Vec<String>,
        copy: bool,
    },
    Update,
    Remove {
        agents: Vec<String>,
    },
}

impl Mutation {
    fn verb(&self) -> &'static str {
        match self {
            Self::Install { .. } => "安装",
            Self::Update => "更新",
            Self::Remove { .. } => "卸载",
        }
    }
    fn requested(&self) -> Option<&[String]> {
        match self {
            Self::Install { agents, .. } | Self::Remove { agents } => Some(agents),
            Self::Update => None,
        }
    }
}

struct Placements {
    base: PathBuf,
    canonical: PathBuf,
    lockfile: PathBuf,
    paths: BTreeMap<String, PathBuf>,
}

impl Placements {
    fn new(cli: &Cli, location: InstallScope, targets: Targets, name: &str) -> Self {
        let global = location.global();
        let base = cli.root(global).to_path_buf();
        let canonical = base.join(".agents/skills").join(name);
        let lockfile = if global {
            base.join(".agents/.skill-lock.json")
        } else {
            base.join("skills-lock.json")
        };
        let paths = targets
            .agents
            .iter()
            .filter_map(|agent| {
                target_path(agent, &base, global).map(|path| (agent.id.clone(), path.join(name)))
            })
            .collect();
        Self {
            base,
            canonical,
            lockfile,
            paths,
        }
    }

    fn scan(&self, names: &[String]) -> AppResult<BTreeMap<String, Value>> {
        let mut records = BTreeMap::new();
        for name in names {
            let path = self.paths.get(name).ok_or_else(|| {
                failure(
                    "ai.skill_target_invalid",
                    "CLI 目标不存在或该 agent 不支持所选范围",
                )
            })?;
            let state = target_state(&self.base, path, &self.canonical)?;
            records.insert(
                name.clone(),
                state.unwrap_or_else(|| json!({"path":path,"installed":false})),
            );
        }
        Ok(records)
    }
}

impl Session {
    #[allow(clippy::too_many_arguments)]
    async fn mutate(
        &mut self,
        scope: &Scope<'_>,
        launch: &Launch<'_>,
        sandbox: &mut Sandbox,
        call: &str,
        location: InstallScope,
        name: &str,
        mutation: Mutation,
        on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
    ) -> AppResult<Value> {
        permitted_name(name)?;
        if sandbox.is_staging()
            || !location.global()
                && scope
                    .project
                    .is_some_and(|project| !project.writable_mount("project"))
            || scope.project.is_some_and(|project| !project.writable())
        {
            return Err(failure(
                "ai.agent_tool_not_allowed",
                "当前项目权限或暂存状态不允许修改 Skill 安装",
            ));
        }
        scope.store.verify_owner(true).await?;
        let _permit = cli::MUTATION
            .try_acquire()
            .map_err(|_| failure("ai.skill_cli_busy", "另一项 Skill 管理操作正在运行"))?;
        let cli = self.cli(scope, launch, Some(location))?;
        let targets = cli.targets().await?;
        let version = targets.version.clone();
        let placements = Placements::new(&cli, location, targets, name);
        let requested = if let Some(requested) = mutation.requested() {
            if requested.is_empty()
                || requested.len() > 12
                || requested.iter().collect::<BTreeSet<_>>().len() != requested.len()
                || requested
                    .iter()
                    .any(|id| id == "eve" || !placements.paths.contains_key(id))
            {
                return Err(failure(
                    "ai.skill_target_invalid",
                    "必须明确选择 1–12 个受此范围支持的 agent",
                ));
            }
            requested.to_vec()
        } else {
            placements.paths.keys().cloned().collect()
        };
        let paths = std::sync::Arc::new(placements);
        if let Mutation::Install { source, copy, .. } = &mutation {
            let local = Path::new(source).is_absolute();
            let id = format!(
                "{}/{name}",
                if location.global() { "user" } else { "project" }
            );
            let shared = requested
                .iter()
                .all(|agent| paths.paths.get(agent) == Some(&paths.canonical));
            if shared
                && !copy
                && let Some(record) = self.registry.records.get(&id)
            {
                let registered = record.root_dir.clone();
                let source = source.clone();
                let existing = blocking(scope.slots.clone(), move || {
                    let Ok(resolved) = registered.canonicalize() else {
                        return Ok(None);
                    };
                    let same_path = Path::new(&source) == registered
                        || dunce::simplified(&resolved) == dunce::simplified(Path::new(&source));
                    #[cfg(windows)]
                    let from_vendor = source
                        .trim_start_matches("https://github.com/")
                        .eq_ignore_ascii_case("citrolabs/ego-lite")
                        && browser::vendor_directory(&resolved).is_some();
                    #[cfg(not(windows))]
                    let from_vendor = false;
                    let linked = std::fs::symlink_metadata(&registered)
                        .is_ok_and(|meta| registry::reparse(&meta));
                    Ok(
                        (same_path || from_vendor).then_some(if linked {
                            "link"
                        } else {
                            "shared"
                        }),
                    )
                })
                .await?;
                if let Some(kind) = existing {
                    let snapshot = self.snapshot(scope, &id, "install-verification").await?;
                    let targets = requested
                        .iter()
                        .map(|agent| {
                            json!({
                                "agent":agent, "success":true,
                                "placement":{"kind":kind,"path":paths.canonical,"installed":true}
                            })
                        })
                        .collect::<Vec<_>>();
                    return Ok(json!({"alreadyInstalled":true,"cliVersion":version,
                        "registered":snapshot.record,"targets":targets}));
                }
            }
            // Never pass a model-provided local directory to the remote installer.
            if local {
                return Err(failure(
                    "ai.skill_source_invalid",
                    "该路径与所选目标的已登记安装不匹配。请用 skills 搜索并选择 GitHub 来源。",
                ));
            }
        }
        let state_root = paths.base.clone();
        let scratch = launch.scratch.clone();
        let label = name.to_owned();
        let known = blocking(scope.slots.clone(), move || {
            ownership::load(&scratch, &state_root, &label)
        })
        .await?;
        let requested = if matches!(mutation, Mutation::Update) {
            known
                .as_ref()
                .filter(|state| !state.targets.is_empty())
                .map_or(requested, |state| state.targets.keys().cloned().collect())
        } else {
            requested
        };
        let keep_shared = matches!(mutation, Mutation::Remove { .. })
            && known.as_ref().is_some_and(|state| {
                state.targets.keys().any(|agent| {
                    !requested.contains(agent) && paths.paths.get(agent) == Some(&paths.canonical)
                })
            });
        if keep_shared
            && requested
                .iter()
                .any(|agent| paths.paths.get(agent) == Some(&paths.canonical))
        {
            return Err(failure(
                "ai.skill_shared_target",
                "所选 agent 共用同一个安装目录。请同时选择共用该安装的目标，或只卸载独立链接或副本。",
            ));
        }
        let requested_for_scan = requested.clone();
        let scan_paths = paths.clone();
        let before = blocking(scope.slots.clone(), move || {
            if !safe_under(&scan_paths.base, &scan_paths.lockfile) {
                return Err(failure("ai.skill_target_invalid", "CLI 锁文件包含重解析点"));
            }
            target_state(
                &scan_paths.base,
                &scan_paths.canonical,
                &scan_paths.canonical,
            )?;
            let report = scan_paths.scan(&requested_for_scan)?;
            // Update/remove may touch canonical content and existing links of non-selected agents.
            let existing = scan_paths
                .paths
                .iter()
                .filter(|(_, path)| path.parent().is_some_and(Path::exists))
                .map(|(agent, _)| agent.clone())
                .collect::<Vec<_>>();
            scan_paths.scan(&existing)?;
            Ok(report)
        })
        .await?;
        let source = match &mutation {
            Mutation::Install { source, .. } => Some(source.as_str()),
            _ => None,
        };
        let args = match &mutation {
            Mutation::Install { source, copy, .. } => {
                let mut args = vec![
                    "add".into(),
                    source.clone(),
                    "--skill".into(),
                    name.into(),
                    "--yes".into(),
                    "--json".into(),
                    "--agent".into(),
                ];
                args.extend(requested.clone());
                if *copy {
                    args.push("--copy".into());
                }
                with_global(args, location)
            }
            Mutation::Update => vec![
                "update".into(),
                location.flag().into(),
                "--yes".into(),
                name.into(),
            ],
            Mutation::Remove { .. } => {
                let mut args = vec![
                    "remove".into(),
                    "--yes".into(),
                    "--skill".into(),
                    name.into(),
                    "--agent".into(),
                ];
                args.extend(requested.clone());
                with_global(args, location)
            }
        };
        let key = format!("skill-cli-{}", hash(call.as_bytes()));
        let intent = json!({"args":args,"cwd":cli.cwd,"cliVersion":version});
        if let Some((saved, failed)) = scope
            .store
            .begin_operation(&key, "skills.cli", &intent)
            .await?
        {
            let saved: Value = serde_json::from_str(&saved).map_err(|_| invalid())?;
            if failed {
                return Err(crate::error::AppErrorDto::new(
                    saved["error"].as_str().unwrap_or("ai.skill_cli_failed"),
                    saved["message"]
                        .as_str()
                        .unwrap_or("此前 Skill CLI 调用失败"),
                ));
            }
            self.reload(scope).await?;
            return Ok(saved);
        }
        let outcome = async {
            let listing = cli.run(with_global(vec!["list".into(),"--json".into()], location)).await?;
            let rows = cli_rows(&listing)?;
            let existing = rows.iter().find(|row| row["name"] == name && row["status"] != "missing");
            if existing.is_some_and(|row| row["status"] == "modified") {
                return Err(failure("ai.skill_modified", "CLI 检测到本地修改，已保留文件。请先合并或保存补丁"));
            }
            if matches!(mutation, Mutation::Update) && existing.is_none_or(|row| row["status"] == "untracked") {
                return Err(failure("ai.skill_not_tracked", "仅能更新已登记的 Skill，请先检查 CLI 锁文件"));
            }
            if let (Some(existing), Some(source)) = (existing, source) {
                let existing_source = existing["source"].as_str();
                let source_repo = source.strip_prefix("https://github.com/").unwrap_or(source).split('@').next().unwrap_or_default();
                if existing_source.is_none_or(|value| !value.eq_ignore_ascii_case(source_repo)) {
                    return Err(failure("ai.skill_install_conflict", "同一范围已有同名 Skill，请使用原来源或其他安装范围"));
                }
            }
            let preview = if let Some(source) = source {
                let mut cli = cli.clone();
                let parent = cli.temp.clone();
                let temp = blocking(scope.slots.clone(), move || {
                    std::fs::create_dir_all(&parent).app_error("ai.skill_io_failed", "无法准备 Skill 临时目录")?;
                    tempfile::Builder::new().prefix("skill-preview-").tempdir_in(parent)
                        .app_error("ai.skill_io_failed", "无法创建 Skill 临时目录")
                }).await?;
                cli.cwd = temp.path().to_path_buf();
                cli.home = cli.cwd.clone();
                cli.temp = cli.cwd.clone();
                let preview = cli.run(vec!["add".into(), source.into(), "--skill".into(), name.into(),
                    "--yes".into(), "--json".into(), "--agent".into(), "universal".into()]).await?;
                if preview.exit_code != Some(0) {
                    return Err(failure("ai.skill_preview_failed", format!("Skill 来源或目标技能无法预检（退出码 {:?}）", preview.exit_code)));
                }
                let name = name.to_owned();
                let cwd = cli.cwd.clone();
                let preview = blocking(scope.slots.clone(), move || {
                    let _temp = temp;
                    let registry = Registry::scan(Some(&cwd), None, &[]);
                    let record = registry.resolve(&format!("project/{name}"))?;
                    let candidate = registry::snapshot(record, "install-preview")?;
                    Ok(candidate.record)
                }).await?;
                Some(preview)
            } else { None };
            let target_details = if requested.len() > 12 { "所有当前归属的目标".into() } else { requested.join(", ") };
            let title = format!("允许{} Skill「{}」吗？", mutation.verb(), name);
            let details = format!("范围：{}\n目录：{}\n目标：{}\n共享目录：{}\n来源：{}\n兼容要求：{}",
                if location.global() {"当前用户"} else {"当前项目"}, paths.base.display(), target_details,
                paths.canonical.display(), source.unwrap_or("CLI 锁文件"),
                preview.as_ref().and_then(|p| p.compatibility.as_deref()).unwrap_or("未声明"));
            if !project_git::confirm_operation(QuestionSession::skill(title, details)?, scope.cancellation, on_event).await? {
                return Err(failure("ai.skill_declined", "本次 Skill 操作未获授权"));
            }
            cli.check_cancelled()?;
            let backup_paths = paths.clone();
            let previous = blocking(scope.slots.clone(), move || backup(&backup_paths)).await?;
            let before_hashes = file_hashes(&previous);
            if known.as_ref().is_some_and(|state| state.files != before_hashes) {
                return Err(failure("ai.skill_modified", "检测到共享目录或目标副本有本地修改，已保留现有文件。"));
            }
            if let Some((_, failed)) = scope.store.begin_operation(&format!("{key}-backup"), "skills.backup", &json!({"name": name})).await? {
                if failed { return Err(invalid()); }
            } else {
                scope.store.finish_operation(&format!("{key}-backup"), &previous.to_string(), false).await?;
            }
            let output = cli.run(args).await?;
            let paths_after = paths.clone();
            let after_ids = requested.clone();
            let removal = matches!(mutation, Mutation::Remove { .. });
            let backup_for_restore = previous.clone();
            let restore_name = name.to_owned();
            let (report, after_backup) = blocking(scope.slots.clone(), move || {
                if keep_shared && !paths_after.canonical.exists() {
                    restore_shared(&paths_after, &restore_name, &backup_for_restore)?;
                }
                let report = paths_after.scan(&after_ids)?;
                Ok((report, backup(&paths_after)?))
            }).await?;
            self.reload(scope).await?;
            let id = format!("{}/{name}", if location.global() {"user"} else {"project"});
            let registered = self.registry.records.contains_key(&id);
            let preview_matches = if let Some(expected) = &preview {
                match self.snapshot(scope, &id, "install-verification").await {
                    Ok(snapshot) => Some(expected.content_hash == snapshot.record.content_hash),
                    Err(_) => Some(false),
                }
            } else { None };
            let canonical_files = &after_backup["directories"][paths.canonical.to_string_lossy().as_ref()]["files"];
            let targets = report.iter().filter(|(agent, state)| !matches!(mutation, Mutation::Update)
                    || state["installed"] == true || before.get(*agent).is_some_and(|old| old["installed"] == true))
                .map(|(agent, state)| {
                    let files_match = state["kind"] != "copy" || state["path"].as_str().is_some_and(|path|
                        &after_backup["directories"][path]["files"] == canonical_files);
                    json!({"agent":agent,"placement":state,"success":
                        if removal { state["installed"] == false } else {
                            state["installed"] == true && preview_matches != Some(false) && files_match
                        }})
                }).collect::<Vec<_>>();
            if preview_matches == Some(false)
                && let Some(record) = self.registry.records.get_mut(&id)
            {
                record.status = "blocked".into();
                record.diagnostics.push("实际安装内容与确认前预检内容不同，请先核对来源。".into());
            }
            let diagnosis = if registered && !removal && preview_matches != Some(false) {
                match self.doctor(scope, launch, sandbox, Some(&id)).await {
                    Ok(diagnosis) => Some(diagnosis),
                    Err(error) => Some(json!({"status":"installed","error":error.code,"message":error.message})),
                }
            } else { None };
            let registered = self.registry.records.get(&id);
            let mut diffs = Vec::new();
            let after_hashes = file_hashes(&after_backup);
            let mut ownership = known.unwrap_or_default();
            ownership.targets.retain(|agent, observed| {
                observed["kind"] != "shared" || paths.paths.get(agent)
                    .is_some_and(|path| after_backup["directories"].get(path.to_string_lossy().as_ref()).is_some())
            });
            for (agent, observed) in &report {
                if observed["installed"] == true {
                    ownership.targets.insert(agent.clone(), observed.clone());
                } else {
                    ownership.targets.remove(agent);
                }
            }
            let saved_state = if preview_matches != Some(false) {
                ownership.files = after_hashes.clone();
                let scratch = launch.scratch.clone();
                let root = paths.base.clone();
                let name = name.to_owned();
                blocking(scope.slots.clone(), move || ownership::save(&scratch, &root, &name, ownership)).await
            } else { Ok(()) };
            for path in before_hashes.keys().chain(after_hashes.keys()).collect::<BTreeSet<_>>() {
                if before_hashes.get(path) != after_hashes.get(path) {
                    diffs.push(json!({"path":path,"before":before_hashes.get(path),"after":after_hashes.get(path)}));
                    if diffs.len() >= 96 { break; }
                }
            }
            Ok::<_, crate::error::AppErrorDto>(json!({
                "cliVersion":version,"cli":output,"before":before,"targets":targets,
                "registered":registered,"previewMatches":preview_matches,"diagnosis":diagnosis,"changeHashes":diffs,
                "ownershipError":saved_state.err().map(|error| error.message),
                "backupReceipt":format!("{key}-backup"),
            }))
        }.await;
        let (stored, failed) = match &outcome {
            Ok(result) => (result.clone(), false),
            Err(error) => (json!({"error":error.code,"message":error.message}), true),
        };
        scope
            .store
            .finish_operation(&key, &stored.to_string(), failed)
            .await?;
        outcome
    }
}

fn backup(paths: &Placements) -> AppResult<Value> {
    use std::collections::btree_map::Entry;
    let mut directories = BTreeMap::new();
    for path in std::iter::once(&paths.canonical).chain(paths.paths.values()) {
        let Entry::Vacant(slot) = directories.entry(path.to_string_lossy().into_owned()) else {
            continue;
        };
        let Some(state) = target_state(&paths.base, path, &paths.canonical)? else {
            continue;
        };
        let files = if state["kind"] == "link" {
            BTreeMap::new()
        } else {
            registry::collect(path)?
                .into_iter()
                .map(|(path, bytes)| (path, STANDARD.encode(bytes)))
                .collect()
        };
        slot.insert(json!({"kind":state["kind"],"files":files}));
        if directories.len() > 16 {
            return Err(failure(
                "ai.skill_backup_limit",
                "现有安装副本太多，无法安全创建本轮备份",
            ));
        }
    }
    let lock = if paths.lockfile.exists() {
        Some(
            STANDARD.encode(
                registry::read(&paths.lockfile, 256 * 1024)
                    .app_error("ai.skill_io_failed", "无法保留现有 CLI 锁文件")?,
            ),
        )
    } else {
        None
    };
    Ok(json!({"directories":directories,"lockfile":paths.lockfile,"lock":lock}))
}

fn file_hashes(backup: &Value) -> BTreeMap<String, String> {
    let mut hashes = BTreeMap::new();
    if let Some(dirs) = backup["directories"].as_object() {
        for (dir, entry) in dirs {
            if let Some(files) = entry["files"].as_object() {
                for (name, encoded) in files {
                    if let Some(data) = encoded.as_str().and_then(|data| STANDARD.decode(data).ok())
                    {
                        hashes.insert(format!("{dir}/{name}"), hash(&data));
                    }
                }
            }
        }
    }
    hashes
}

fn restore_shared(paths: &Placements, name: &str, backup: &Value) -> AppResult<()> {
    use std::io::Write;
    let dir = paths.canonical.parent().ok_or_else(invalid)?;
    if !safe_under(&paths.base, dir)
        || !safe_under(&paths.base, &paths.lockfile)
        || std::fs::symlink_metadata(&paths.canonical).is_ok()
    {
        return Err(failure(
            "ai.skill_target_invalid",
            "无法恢复仍被其他 agent 使用的共享目录",
        ));
    }
    let entry = backup["directories"]
        .get(paths.canonical.to_string_lossy().as_ref())
        .and_then(|value| value["files"].as_object())
        .ok_or_else(invalid)?;
    let staged = tempfile::Builder::new()
        .prefix("skill-restore-")
        .tempdir_in(dir)
        .app_error("ai.skill_io_failed", "无法准备共享 Skill 恢复目录")?;
    for (name, data) in entry {
        if !safe_relative(Path::new(name)) {
            return Err(invalid());
        }
        let data = STANDARD
            .decode(data.as_str().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
        let path = staged.path().join(name);
        let parent = path.parent().ok_or_else(invalid)?;
        std::fs::create_dir_all(parent)
            .and_then(|()| std::fs::write(&path, data))
            .app_error("ai.skill_io_failed", "无法恢复共享 Skill 文件")?;
    }
    let lock_entry = backup["lock"]
        .as_str()
        .and_then(|data| STANDARD.decode(data).ok())
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok());
    let lock = if let Some(old) = &lock_entry
        && let Some(entry) = old["skills"].get(name)
    {
        let mut current = if paths.lockfile.exists() {
            registry::lock(&paths.lockfile).ok_or_else(invalid)?
        } else {
            json!({"version":old["version"], "skills":{}})
        };
        let entries = current["skills"].as_object_mut().ok_or_else(invalid)?;
        if entries.contains_key(name) && entries.get(name) != Some(entry) {
            return Err(failure(
                "ai.skill_modified",
                "CLI 锁文件在恢复前已被其他操作修改",
            ));
        }
        entries.insert(name.to_owned(), entry.clone());
        let mut staged =
            tempfile::NamedTempFile::new_in(paths.lockfile.parent().ok_or_else(invalid)?)
                .app_error("ai.skill_io_failed", "无法准备恢复 CLI 锁文件")?;
        staged
            .write_all(current.to_string().as_bytes())
            .and_then(|()| staged.as_file().sync_all())
            .app_error("ai.skill_io_failed", "无法写入恢复 CLI 锁文件")?;
        Some(staged)
    } else {
        None
    };
    std::fs::rename(staged.path(), &paths.canonical)
        .app_error("ai.skill_io_failed", "无法发布恢复后的共享 Skill 目录")?;
    if let Some(lock) = lock {
        lock.persist(&paths.lockfile).app_error(
            "ai.skill_io_failed",
            "共享 Skill 已恢复，CLI 锁文件恢复失败",
        )?;
    }
    Ok(())
}
