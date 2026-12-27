mod browser;
mod cli;
mod device;
mod ownership;
mod registry;
mod source;

use super::{
    agent::{AgentEvent, runtime_directory},
    agent_questions::{QuestionSession, approve_operation},
    chat::AgentCommandPermission,
    projects::blocking,
    sandbox::{Sandbox, Scope, SkillBackgroundResult},
};
use crate::error::{AppResult, ResultExt};
use base64::{Engine, engine::general_purpose::STANDARD};
use cli::{Cli, Output, Targets, target_path, target_state};
use registry::{Record, Registry, Snapshot, failure, hash, safe_relative, safe_under, valid_name};
use serde::Deserialize;
use serde_json::{Value, json};
use source::InstallSource;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_BODY_BYTES: usize = 12 * 1024;
const MAX_RESOURCE_BYTES: usize = 4096;
const MAX_PAGE: usize = 30;

pub(crate) struct Launch<'a> {
    pub(super) allowed_ids: Option<Arc<BTreeSet<String>>>,
    pub(super) user_message: &'a str,
    pub(super) scratch: PathBuf,
    pub(super) command_permission: AgentCommandPermission,
    pub(super) supports_vision: bool,
    pub(super) resume: bool,
    pub(super) cli_timeout: std::time::Duration,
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
        #[serde(default)]
        agents: Option<Vec<String>>,
        scope: InstallScope,
    },
    DeviceLogin {
        provider: device::Provider,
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
    allowed_ids: Option<Arc<BTreeSet<String>>>,
    branch: Option<String>,
    max_active: usize,
    registry: Registry,
    project: Option<PathBuf>,
    home: Option<PathBuf>,
    custom: Vec<PathBuf>,
    active: BTreeMap<String, ActiveSkill>,
    tools: BTreeSet<String>,
    jobs: BTreeMap<String, Job>,
}

#[derive(Clone)]
struct ActiveSkill {
    call: String,
    record: Record,
    reason: String,
    body: String,
    resources: Vec<String>,
}

impl ActiveSkill {
    fn from_snapshot(call: String, snapshot: Snapshot) -> Self {
        let resources = snapshot.files.into_keys().take(40).collect();
        Self { call, record: snapshot.record, reason: snapshot.reason, body: snapshot.body, resources }
    }
}

enum Job {
    Running {
        cancel: tokio_util::sync::CancellationToken,
        handle: tokio::task::JoinHandle<AppResult<SkillBackgroundResult>>,
    },
    Collected(Value),
}

fn desktop_agents() -> Vec<String> {
    vec!["universal".into()]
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

fn parse_snapshot(value: &str) -> AppResult<Snapshot> {
    let snapshot: Snapshot = serde_json::from_str(value).map_err(|_| invalid())?;
    if snapshot.record.content_hash.len() != 64
        || snapshot.record.content_hash != registry::content_hash(&snapshot.files)
    {
        return Err(invalid());
    }
    Ok(snapshot)
}

fn snapshots(active: &BTreeMap<String, ActiveSkill>) -> Value {
    json!(active.values().map(|snapshot| json!({
        "skillId":snapshot.record.id, "revision":snapshot.record.revision, "contentHash":snapshot.record.content_hash,
        "rootDir": format!("/skills/{}", &snapshot.record.content_hash[..16]),
        "body":snapshot.body, "resources":snapshot.resources,
        "tools":snapshot.record.requirements.tools, "reason":snapshot.reason, "state":"active",
    })).collect::<Vec<_>>())
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSkill {
    id: String,
    name: String,
    description: String,
}

fn local_roots() -> (Option<PathBuf>, Vec<PathBuf>) {
    let home = std::env::home_dir().filter(|path| path.is_absolute());
    let custom = std::env::var_os("TOOLBOX_SKILL_DIRS")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    (home, custom)
}

pub(super) fn installed(project: Option<&Path>) -> Vec<InstalledSkill> {
    let (home, custom) = local_roots();
    Registry::scan(project, home.as_deref(), &custom)
        .records
        .into_values()
        .filter(|record| record.status == "installed")
        .map(|record| InstalledSkill {
            id: record.id,
            name: record.name,
            description: record.description.chars().take(160).collect(),
        })
        .collect()
}

pub(super) fn valid_skill_id(id: &str) -> bool {
    let Some((scope, name)) = id.split_once('/') else {
        return false;
    };
    let configured = scope
        .strip_prefix("configured-")
        .is_some_and(|hash| hash.len() == 12 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
    (matches!(scope, "project" | "user") || configured) && registry::valid_name(name)
}

#[tokio::test]
async fn team_skill_selection_scopes_activation_and_reload_by_full_id() {
    use crate::infrastructure::ai_agent_repository::AgentJournal;
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let home = dir.path().join("home");
    let install = |root: &Path, name: &str| {
        let folder = root.join(".agents/skills").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Scope check\n---\nTest body"),
        )
        .unwrap();
    };
    install(&home, "sample");
    install(&project, "sample");
    let pool = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
    let scope = Scope {
        project: None,
        store: &AgentJournal::new(&pool, "thread", "task"),
        slots: Arc::new(tokio::sync::Semaphore::new(1)),
        cancellation: &tokio_util::sync::CancellationToken::new(),
    };
    let mut session = Session {
        allowed_ids: Some(Arc::new(BTreeSet::from(["user/sample".into()]))),
        project: Some(project),
        home: Some(home.clone()),
        ..Session::default()
    };
    session.reload(&scope).await.unwrap();
    assert_eq!(
        session
            .snapshot(&scope, "sample", "automatic")
            .await
            .unwrap()
            .record
            .id,
        "user/sample"
    );
    install(&home, "extra");
    session.reload(&scope).await.unwrap();
    for id in ["project/sample", "user/extra", "extra"] {
        let err = session
            .activate(&scope, "call", id, "automatic")
            .await
            .unwrap_err();
        assert_eq!(err.code, "ai.skill_not_found");
    }
    pool.close().await;
}

fn split_directive(message: &str) -> Option<(&str, &str)> {
    let explicit = message.strip_prefix("/skill:");
    let source = explicit.or_else(|| message.strip_prefix('$'))?;
    let end = source.find(char::is_whitespace).unwrap_or(source.len());
    let id = &source[..end];
    if explicit.is_none() && !valid_skill_id(id) {
        return None;
    }
    Some((id, source[end..].trim_start()))
}

impl Session {
    pub(super) async fn fork(&self, scope: &Scope<'_>, claim: &Value) -> AppResult<(Self, Value)> {
        let branch = claim["id"].as_str().ok_or_else(invalid)?;
        let read_revisions = |key: &str| -> Option<Value> {
            let mut source: Value = serde_json::from_str(claim[key].as_str()?).ok()?;
            source.as_object_mut()?.remove("skills")
        };
        let revisions = read_revisions("checkpoint")
            .or_else(|| read_revisions("seed"))
            .ok_or_else(invalid)?;
        let revisions = revisions.as_array().ok_or_else(invalid)?;
        // Inherit exactly the revisions captured at the boundary. A follow-up may
        // depend on a skill activated only inside a previous branch execution.
        let mut fork = Self {
            branch: Some(hash(branch.as_bytes())),
            allowed_ids: self.allowed_ids.clone(),
            max_active: self.max_active,
            registry: self.registry.clone(),
            project: self.project.clone(),
            home: self.home.clone(),
            custom: self.custom.clone(),
            active: BTreeMap::new(),
            tools: self.tools.clone(),
            jobs: BTreeMap::new(),
        };
        let mut reloaded = false;
        for revision in revisions {
            let (id, version, digest): (String, String, String) =
                serde_json::from_str(revision.as_str().ok_or_else(invalid)?)
                    .map_err(|_| invalid())?;
            let same = |skill: &ActiveSkill| {
                skill.record.revision == version && skill.record.content_hash == digest
            };
            if let Some(active) = self.active.get(&id).filter(|skill| same(skill)) {
                fork.active.insert(id, active.clone());
            } else {
                if !reloaded {
                    fork.reload(scope).await?;
                    reloaded = true;
                }
                let call = format!("fork:{id}:{version}:{digest}");
                fork.activate(scope, &call, &id, "fork").await?;
                if !fork.active.get(&id).is_some_and(same) {
                    return Err(invalid());
                }
            }
        }
        if fork.active.len() != revisions.len()
            || (fork.max_active != 0 && fork.active.len() > fork.max_active)
        {
            return Err(invalid());
        }
        let activations = snapshots(&fork.active);
        Ok((fork, activations))
    }

    pub async fn start(
        scope: &Scope<'_>,
        user_message: &str,
        resume: bool,
        max_active: usize,
        allowed_ids: Option<Arc<BTreeSet<String>>>,
        tools: BTreeSet<String>,
    ) -> AppResult<(Self, Value)> {
        let project = scope.project.map(|run| run.directory().to_path_buf());
        let (home, custom) = local_roots();
        let mut session = Self {
            allowed_ids,
            max_active,
            project,
            home,
            custom,
            tools,
            ..Self::default()
        };
        session.reload(scope).await?;
        if resume {
            use futures::TryStreamExt;
            scope.store.verify_owner(false).await?;
            let rows = scope.store.skill_activations();
            futures::pin_mut!(rows);
            while let Some((call, data)) = rows.try_next().await
                .map_err(|_| failure("ai.chat_read_failed", "无法读取 Skill 激活记录"))? {
                let (value, failed): (String, bool) = serde_json::from_str(&data).map_err(|_| invalid())?;
                if !failed && !call.starts_with("skill-branch-") {
                    let snapshot = parse_snapshot(&value)?;
                    if session
                        .allowed_ids
                        .as_ref()
                        .is_some_and(|ids| !ids.contains(&snapshot.record.id))
                    {
                        continue;
                    }
                    session.active.insert(snapshot.record.id.clone(), ActiveSkill::from_snapshot(call, snapshot));
                }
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
        if let Some(allowed) = &self.allowed_ids {
            self.registry.records.retain(|id, _| allowed.contains(id));
        }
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
        if self.max_active != 0 && self.active.len() >= self.max_active && !self.active.contains_key(&key) {
            return Err(failure(
                "ai.skill_activation_limit",
                "当前任务已达到配置的激活 Skill 数量上限",
            ));
        }
        let id = match &self.branch {
            Some(branch) => format!(
                "skill-branch-{}",
                hash(format!("{branch}/{call}").as_bytes())
            ),
            None => format!("skill-activate-{}", hash(call.as_bytes())),
        };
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
        self.active.insert(key.clone(), ActiveSkill::from_snapshot(id, snapshot));
        Ok(key)
    }

    async fn pinned(&self, scope: &Scope<'_>, id: &str) -> AppResult<Snapshot> {
        let active = self.active.get(id)
            .ok_or_else(|| failure("ai.skill_not_active", "请先通过完整 ID 激活该 Skill"))?;
        let raw = scope.store.skill_activation(&active.call).await?;
        let (value, failed): (String, bool) = serde_json::from_str(&raw).map_err(|_| invalid())?;
        if failed {
            return Err(invalid());
        }
        let snapshot = blocking(scope.slots.clone(), move || parse_snapshot(&value)).await?;
        if snapshot.record.id != id || snapshot.record.content_hash != active.record.content_hash {
            return Err(invalid());
        }
        Ok(snapshot)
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
            timeout: launch.cli_timeout,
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
        let reader = self.branch.is_none() && call.starts_with("context-reader:");
        if reader && !matches!(request, Request::Read { .. }) {
            return Err(invalid());
        }
        if let Some(allowed) = &self.allowed_ids {
            let permitted = match &request {
                Request::Install { name, scope, .. }
                | Request::Update { name, scope }
                | Request::Remove { name, scope, .. }
                | Request::Check {
                    name: Some(name),
                    scope,
                } => {
                    let source = if scope.global() { "user" } else { "project" };
                    allowed.contains(&format!("{source}/{name}"))
                }
                Request::Check { name: None, .. } => false,
                _ => true,
            };
            if !permitted {
                return Err(failure(
                    "ai.agent_tool_not_allowed",
                    "只能管理此成员已选择的 Skill",
                ));
            }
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
                    if self.allowed_ids.is_some()
                        || choice.is_some_and(|choice| choice.global() != location.global())
                        || location.global() && self.home.is_none()
                        || !location.global() && self.project.is_none()
                    {
                        continue;
                    }
                    let cli = self.cli(scope, launch, Some(location))?;
                    let result = Box::pin(cli.run(with_global(
                        vec!["list".into(), "--json".into()],
                        location,
                    )))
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
            Request::DeviceLogin { provider } => {
                if sandbox.is_staging() {
                    return Err(failure(
                        "ai.agent_tool_not_allowed",
                        "项目变更待验证时无法发起登录",
                    ));
                }
                scope.store.verify_owner(true).await?;
                let cli = self.cli(scope, launch, Some(InstallScope::User))?;
                Box::pin(device::login(
                    &cli,
                    provider,
                    scope,
                    launch.command_permission,
                    on_event,
                ))
                .await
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
                let pin = self.pinned(scope, &id).await?;
                if pin.record.name != "ego-browser" {
                    return Err(invalid());
                }
                let url = super::message_links::validate_link(&url)?;
                let cli = self.cli(scope, launch, Some(InstallScope::User))?;
                Box::pin(browser::visit(
                    &cli,
                    &url,
                    &pin.record,
                    scope,
                    call,
                    (screenshot, launch.command_permission),
                    on_event,
                ))
                .await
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
                let pin = self.pinned(scope, &id).await?;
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
                let pin = self.pinned(scope, &id).await?;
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
                let script_path = format!("{dir}/{script}");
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
                    return Box::pin(sandbox.run_skill(scope, call, command)).await;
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
                Ok(json!({"taskId":task_id,"status":"running","scriptPath":script_path}))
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
    if result.exit_code != Some(0) || result.stdout_truncated {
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
        agents: Option<Vec<String>>,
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
            Self::Install { agents, .. } => Some(agents),
            Self::Remove { agents } => agents.as_deref(),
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
        let canonical = base.join(".agents").join("skills").join(name);
        let lockfile = if global {
            base.join(".agents").join(".skill-lock.json")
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
        let source = match &mutation {
            Mutation::Install { source, .. } => Some(InstallSource::parse(source, &cli.cwd)?),
            _ => None,
        };
        if let (Some(source), Mutation::Install { copy, .. }) = (&source, &mutation) {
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
                let source = source.argument().to_owned();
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
        }
        let state_root = paths.base.clone();
        let scratch = launch.scratch.clone();
        let label = name.to_owned();
        let known = blocking(scope.slots.clone(), move || {
            ownership::load(&scratch, &state_root, &label)
        })
        .await?;
        let requested = match &mutation {
            Mutation::Update | Mutation::Remove { agents: None } => known
                .as_ref()
                .filter(|state| !state.targets.is_empty())
                .map(|state| state.targets.keys().cloned().collect())
                .unwrap_or_else(|| {
                    if matches!(mutation, Mutation::Remove { .. }) {
                        desktop_agents()
                    } else {
                        requested
                    }
                }),
            _ => requested,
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
        let args = match &mutation {
            Mutation::Install { .. } => Vec::new(),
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
        let intent = if let Some(source) = &source {
            json!({"source": source.display(), "sourceHash": hash(source.argument().as_bytes()),
                "name":name, "targets":requested, "cwd":cli.cwd, "cliVersion":version})
        } else {
            json!({"args":args,"cwd":cli.cwd,"cliVersion":version})
        };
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
            let install_baseline = if source.is_some() {
                let paths = paths.clone();
                Some(blocking(scope.slots.clone(), move || Ok(backup_hash(&backup(&paths)?))).await?)
            } else { None };
            let local = source.as_ref().is_some_and(InstallSource::is_local);
            let target_details = if requested.len() > 12 { "所有当前归属的目标".into() } else {
                requested.iter().map(|target| if target == "universal" { "共享 Skill 目录" } else { target })
                    .collect::<Vec<_>>().join(", ")
            };
            let title = format!("允许{} Skill「{}」吗？", mutation.verb(), name);
            let mut details = format!("范围：{}\n目录：{}\n目标：{}\n共享目录：{}\n来源：{}",
                if location.global() {"当前用户"} else {"当前项目"}, paths.base.display(), target_details,
                paths.canonical.display(), source.as_ref().map_or("CLI 锁文件", InstallSource::display));
            if local {
                details.push_str("\n将读取该来源，校验 Skill 后安装。");
                confirm_skill(&title, &details, scope, launch.command_permission, on_event).await?;
            }
            let preview = if let Some(source) = &source {
                let preview = preview_install(&cli, location, source, name).await?;
                if existing.is_some_and(|existing| !same_install_source(existing, &preview.lock.entry)) {
                    return Err(failure("ai.skill_install_conflict", "同一范围已有同名 Skill，请使用原来源或其他安装范围"));
                }
                Some(preview)
            } else { None };
            if !local {
                if let Some(preview) = &preview {
                    details.push_str("\n兼容要求：");
                    details.push_str(preview.record.compatibility.as_deref().unwrap_or("未声明"));
                }
                confirm_skill(&title, &details, scope, launch.command_permission, on_event).await?;
            }
            cli.check_cancelled()?;
            let backup_paths = paths.clone();
            let previous = blocking(scope.slots.clone(), move || backup(&backup_paths)).await?;
            if install_baseline.as_ref().is_some_and(|before| before != &backup_hash(&previous)) {
                return Err(failure("ai.skill_modified", "安装预检期间目标目录或 CLI 锁文件发生变化，请重新核对后安装。"));
            }
            let before_hashes = file_hashes(&previous);
            if known.as_ref().is_some_and(|state| !same_installation_files(&state.files, &before_hashes)) {
                return Err(failure("ai.skill_modified", "检测到共享目录或目标副本有本地修改，已保留现有文件。"));
            }
            if let Some((_, failed)) = scope.store.begin_operation(&format!("{key}-backup"), "skills.backup", &json!({"name": name})).await? {
                if failed { return Err(invalid()); }
            } else {
                scope.store.finish_operation(&format!("{key}-backup"), &previous.to_string(), false).await?;
            }
            let output = match (&mutation, &preview) {
                (Mutation::Install { copy, .. }, Some(preview)) => {
                    cli.install(json!({"source":preview.record.root_dir, "name":name,
                        "manifestName":preview.record.name, "agents":requested,
                        "global":location.global(), "copy":copy,"staged":true})).await?
                }
                _ => cli.run(args).await?,
            };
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
                    Ok(snapshot) => Some(expected.record.content_hash == snapshot.record.content_hash),
                    Err(_) => Some(false),
                }
            } else { None };
            if let (Mutation::Install { copy, .. }, Some(preview), Some(true)) =
                (&mutation, &preview, preview_matches)
                && preview.lock.entry.is_object()
                && report.values().any(|target| target["installed"] == true)
            {
                let paths = paths.clone();
                let name = name.to_owned();
                let lock = preview.lock.clone();
                let expected = previous["lock"].clone();
                let copy = *copy;
                let global = location.global();
                let cancellation = scope.cancellation.clone();
                blocking(scope.slots.clone(), move || {
                    publish_install_lock(&paths, &name, lock, expected, global, copy, &cancellation)
                }).await?;
                self.reload(scope).await?;
            }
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
            if !location.global() {
                let mut sync_paths = BTreeSet::new();
                sync_paths.insert("skills-lock.json".to_owned());
                for path in before_hashes.keys().chain(after_hashes.keys()) {
                    if let Ok(rel) = Path::new(path).strip_prefix(&paths.base) {
                        let normalized = rel
                            .components()
                            .filter_map(|c| match c {
                                std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("/");
                        if !normalized.is_empty() {
                            sync_paths.insert(normalized);
                        }
                    }
                }
                let sync_list = sync_paths.into_iter().collect::<Vec<_>>();
                sandbox.sync_project_files(scope, &key, &sync_list).await?;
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

struct InstallPreview {
    _staging: tempfile::TempDir,
    record: Record,
    lock: InstallLock,
}

#[derive(Clone)]
struct InstallLock {
    entry: Value,
    version: Value,
}

async fn confirm_skill(
    title: &str,
    details: &str,
    scope: &Scope<'_>,
    permission: AgentCommandPermission,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<()> {
    if !approve_operation(permission, scope.cancellation, on_event, || {
        QuestionSession::skill(title.to_owned(), details.to_owned())
    })
    .await?
    {
        return Err(failure("ai.skill_declined", "本次 Skill 操作未获授权"));
    }
    Ok(())
}

async fn preview_install(
    cli: &Cli,
    location: InstallScope,
    source: &InstallSource,
    name: &str,
) -> AppResult<InstallPreview> {
    let staging = cli.scratch_dir().await?;
    let mut cli = cli.clone();
    cli.cwd = staging.path().to_path_buf();
    cli.home = cli.cwd.clone();
    cli.temp = cli.cwd.clone();
    let local = source.is_local();
    let original = source.argument().to_owned();
    let (input, local_file) = if local {
        let path = cli.cwd.clone();
        let source = source.clone();
        blocking(cli.slots.clone(), move || {
            let (input, file) = source.stage_local(&path)?;
            Ok((input.to_string_lossy().into_owned(), file))
        })
        .await?
    } else {
        (original.clone(), false)
    };
    let result = cli
        .install(
            json!({"source": input, "name":name, "agents":desktop_agents(),
        "global": location.global(), "localFile":local_file}),
        )
        .await?;
    if result.exit_code != Some(0) || result.stdout_truncated {
        let diagnostic: String = result.stderr.trim().chars().take(320).collect();
        return Err(failure(
            "ai.skill_preview_failed",
            format!(
                "Skill 来源或目标技能无法预检（退出码 {:?}） {}",
                result.exit_code, diagnostic
            ),
        ));
    }
    let name = name.to_owned();
    let root = cli.cwd;
    blocking(cli.slots, move || {
        let global = location.global();
        let registry = if global {
            Registry::scan(None, Some(&root), &[])
        } else {
            Registry::scan(Some(&root), None, &[])
        };
        let id = format!("{}/{name}", if global { "user" } else { "project" });
        let candidate = registry::snapshot(registry.resolve(&id)?, "install-preview")?;
        let lock_path = root.join(if global {
            ".agents/.skill-lock.json"
        } else {
            "skills-lock.json"
        });
        let lockfile = registry::lock(&lock_path).unwrap_or(Value::Null);
        let mut lock = lockfile["skills"]
            .get(&name)
            .cloned()
            .unwrap_or(Value::Null);
        if local {
            let entry = lock.as_object_mut().ok_or_else(|| {
                failure("ai.skill_preview_failed", "CLI 未登记本地 Skill 的预检来源")
            })?;
            entry.insert("source".into(), json!(original));
            entry.insert("sourceUrl".into(), json!(original));
            entry.insert("sourceType".into(), json!("local"));
            entry.remove("skillPath");
        }
        Ok(InstallPreview {
            _staging: staging,
            record: candidate.record,
            lock: InstallLock {
                entry: lock,
                version: lockfile["version"].clone(),
            },
        })
    })
    .await
}

fn same_install_source(existing: &Value, candidate: &Value) -> bool {
    if existing["sourceType"] != candidate["sourceType"] {
        return false;
    }
    let github = existing["sourceType"] == "github";
    let windows_path = cfg!(windows) && existing["sourceType"] == "local";
    let identity = |entry: &Value| match entry.get("sourceUrl") {
        Some(url) if url.is_string() && !github => url.clone(),
        _ => entry["source"].clone(),
    };
    let old = identity(existing);
    let new = identity(candidate);
    match (old.as_str(), new.as_str()) {
        (Some(old), Some(new)) if github || windows_path => old.eq_ignore_ascii_case(new),
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}

fn publish_install_lock(
    paths: &Placements,
    name: &str,
    approved: InstallLock,
    expected: Value,
    global: bool,
    copy: bool,
    cancellation: &tokio_util::sync::CancellationToken,
) -> AppResult<()> {
    use std::io::ErrorKind;

    let InstallLock { mut entry, version } = approved;

    if !safe_under(&paths.base, &paths.lockfile) {
        return Err(failure("ai.skill_target_invalid", "CLI 锁文件包含重解析点"));
    }
    let current = match registry::read(&paths.lockfile, 256 * 1024) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error).app_error("ai.skill_io_failed", "无法读取 CLI 锁文件"),
    };
    if json!(current.as_ref().map(|bytes| STANDARD.encode(bytes))) != expected {
        return Err(failure(
            "ai.skill_modified",
            "安装期间 CLI 锁文件发生变化，已保留该文件",
        ));
    }
    let mut lock = match &current {
        Some(bytes) => serde_json::from_slice(bytes)
            .app_error("ai.skill_state_invalid", "CLI 锁文件格式无效")?,
        None => json!({"version":version, "skills":{}}),
    };
    if version.as_u64() > lock["version"].as_u64() {
        lock["version"] = version;
    }
    let entries = lock["skills"]
        .as_object_mut()
        .ok_or_else(|| failure("ai.skill_state_invalid", "CLI 锁文件缺少 Skill 清单"))?;
    if copy {
        entry["installMode"] = json!("copy");
    }
    if global {
        let now = chrono::Utc::now().to_rfc3339();
        entry["installedAt"] = entries
            .get(name)
            .and_then(|old| old.get("installedAt"))
            .cloned()
            .unwrap_or_else(|| json!(now));
        entry["updatedAt"] = json!(now);
    }
    entries.insert(name.to_owned(), entry);
    let bytes = serde_json::to_vec_pretty(&lock)
        .app_error("ai.skill_state_invalid", "无法编码 CLI 锁文件")?;
    #[cfg(windows)]
    {
        use super::task_writeback::{Change, Entry, WritebackBudget};
        use crate::infrastructure::platform::windows::ai_project_files::commit_scoped_candidates;

        // The project broker retains the destination directory's ancestry pins.
        // Its transaction verifies and updates the file without renaming over those pins.
        let relative = paths
            .lockfile
            .strip_prefix(&paths.base)
            .map_err(|_| invalid())?;
        let change = Change {
            path: format!("/project/{}", relative.to_string_lossy().replace('\\', "/")),
            before: current.as_deref().map(|bytes| Entry::File(hash(bytes))),
            after: Some(Entry::File(hash(&bytes))),
            moved_from: None,
            copied_from: None,
            bytes,
        };
        commit_scoped_candidates(
            &[change],
            |_| Ok(&paths.base),
            &WritebackBudget::new(cancellation.clone()),
        )
    }
    #[cfg(not(windows))]
    {
        use std::io::Write;
        let mut staged =
            tempfile::NamedTempFile::new_in(paths.lockfile.parent().ok_or_else(invalid)?)
                .app_error("ai.skill_io_failed", "无法暂存 CLI 锁文件")?;
        staged
            .write_all(&bytes)
            .and_then(|()| staged.as_file().sync_all())
            .app_error("ai.skill_io_failed", "无法写入 CLI 锁文件")?;
        if cancellation.is_cancelled() {
            return Err(failure("ai.cancelled", "本次 Skill 安装已取消"));
        }
        staged
            .persist(&paths.lockfile)
            .app_error("ai.skill_io_failed", "无法发布 CLI 锁文件")?;
        Ok(())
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

fn same_installation_files(
    expected: &BTreeMap<String, String>,
    observed: &BTreeMap<String, String>,
) -> bool {
    #[cfg(windows)]
    {
        // Older receipts could contain the same path with both separator spellings.
        fn by_path(files: &BTreeMap<String, String>) -> BTreeMap<&Path, &str> {
            files
                .iter()
                .map(|(path, hash)| (Path::new(path), hash.as_str()))
                .collect()
        }
        by_path(expected) == by_path(observed)
    }
    #[cfg(not(windows))]
    {
        expected == observed
    }
}

#[cfg(all(test, windows))]
#[test]
fn skill_installation_files_compare_legacy_windows_separators() {
    let native = r"D:\home\.agents\skills\example\SKILL.md";
    let mixed = r"D:\home\.agents/skills\example/SKILL.md";
    let old = BTreeMap::from([(native.into(), "old".into()), (mixed.into(), "old".into())]);
    assert!(same_installation_files(
        &old,
        &BTreeMap::from([(native.into(), "old".into())])
    ));
    assert!(!same_installation_files(
        &old,
        &BTreeMap::from([(native.into(), "changed".into())])
    ));
}

fn backup_hash(backup: &Value) -> String {
    hash(backup.to_string().as_bytes())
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
