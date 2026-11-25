//! Private backend primitives for Deep Agents. Only the Rust host owns project paths,
//! filesystem transactions and the WSL process. Backend receipts are task-local.
use super::{
    projects::{self, ProjectRun},
    task_shell::{self, TaskShell},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ai_agent_repository::AgentJournal,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

type Files = BTreeMap<String, String>;
type Layout = BTreeMap<String, u32>;
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub files: Files,
    #[serde(default)]
    pub layout: Layout,
    pub partial: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Record {
    result: Value,
    #[serde(default)]
    layout: Option<Layout>,
    delta: BTreeMap<String, Option<String>>,
    published: Files,
}

#[derive(Default)]
pub(super) struct Sandbox {
    loaded: bool,
    files: Files,
    baseline: Files,
    layout: Layout,
    partial: bool,
    shell: TaskShell,
}
pub(super) struct Scope<'a> {
    pub project: Option<&'a Arc<ProjectRun>>,
    pub store: &'a AgentJournal,
    pub slots: Arc<Semaphore>,
    pub cancellation: &'a CancellationToken,
}
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Primitive {
    Run { command: String },
    Download { path: String },
    Upload { path: String, data: String },
}

pub(super) fn native(name: &str) -> bool {
    matches!(
        name,
        "ls" | "glob" | "grep" | "read_file" | "write_file" | "edit_file" | "execute"
    )
}
fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "任务文件路径、内容或容量超出范围",
    )
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn decode(data: &str) -> AppResult<Vec<u8>> {
    STANDARD.decode(data).map_err(|_| invalid())
}
fn path_scope(path: &str) -> AppResult<(&str, &str)> {
    let (root, name) = path
        .strip_prefix('/')
        .and_then(|p| p.split_once('/'))
        .ok_or_else(invalid)?;
    if !matches!(root, "work" | "project" | "external") {
        return Err(invalid());
    }
    task_shell::validate_path(name)?;
    Ok((root, name))
}
fn validate(files: &Files) -> AppResult<()> {
    let mut bytes = 0;
    let mut names = std::collections::BTreeSet::new();
    for (path, data) in files {
        path_scope(path)?;
        let size = decode(data)?.len();
        bytes += size;
        if size > 256 * 1024
            || bytes > 1024 * 1024
            || files.len() > 128
            || !names.insert(path.to_lowercase())
        {
            return Err(invalid());
        }
    }
    for path in names.iter() {
        let mut parent = path.as_str();
        while let Some((dir, _)) = parent.rsplit_once('/') {
            if names.contains(dir) {
                return Err(invalid());
            }
            parent = dir;
        }
    }
    Ok(())
}
fn receipt(files: &Files) -> AppResult<Value> {
    let mut artifacts = Vec::new();
    let mut bytes = 0;
    for (path, encoded) in files {
        if let Some(name) = path.strip_prefix("/work/") {
            let data = decode(encoded)?;
            if data.len() > 32768 || artifacts.len() >= 16 || bytes + data.len() > 65536 {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(&data) {
                bytes += data.len();
                artifacts.push(json!({"path":name,"text":text,"bytes":data.len(),"sha256":digest(&data),
                    "role":if name.ends_with(".sh")||name.ends_with(".py"){"script"}else{"deliverable"}}));
            }
        }
    }
    Ok(json!({"exitCode":0,"error":null,"artifacts":artifacts}))
}

impl Sandbox {
    fn apply(&mut self, record: &Record) {
        for (path, data) in &record.delta {
            if let Some(data) = data {
                self.files.insert(path.clone(), data.clone());
            } else {
                self.files.remove(path);
            }
        }
        self.baseline.extend(record.published.clone());
        if let Some(layout) = &record.layout {
            self.layout = layout.clone();
        }
    }
    async fn initialize(&mut self, scope: &Scope<'_>) -> AppResult<()> {
        if self.loaded {
            return Ok(());
        }
        let snapshot: Snapshot = if let Some((s, false)) = scope
            .store
            .begin_operation("sandbox-origin", "sandbox.origin", &json!({}))
            .await?
        {
            serde_json::from_str(&s).map_err(|_| invalid())?
        } else {
            let snapshot = if let Some(project) = scope.project {
                let project = project.clone();
                projects::blocking(scope.slots.clone(), move || project.sandbox_snapshot()).await?
            } else {
                Snapshot::default()
            };
            let data = serde_json::to_string(&snapshot).map_err(|_| invalid())?;
            scope
                .store
                .finish_operation("sandbox-origin", &data, false)
                .await?;
            snapshot
        };
        self.baseline = snapshot
            .files
            .iter()
            .map(|(p, d)| Ok((p.clone(), digest(&decode(d)?))))
            .collect::<AppResult<_>>()?;
        self.files = snapshot.files;
        self.layout = snapshot.layout;
        self.partial = snapshot.partial;
        for data in scope.store.successful_receipts("sandbox.source").await? {
            let source: Files = serde_json::from_str(&data).map_err(|_| invalid())?;
            self.import(source)?;
        }
        for data in scope.store.successful_receipts("sandbox.change").await? {
            self.apply(&serde_json::from_str(&data).map_err(|_| invalid())?);
        }
        self.loaded = true;
        Ok(())
    }

    fn import(&mut self, source: Files) -> AppResult<()> {
        for (p, d) in &source {
            self.baseline.insert(p.clone(), digest(&decode(d)?));
        }
        self.files.extend(source);
        Ok(())
    }
    pub(super) async fn materialize(&mut self, scope: &Scope<'_>, path: &str) -> AppResult<()> {
        self.initialize(scope).await?;
        let Ok((mount @ ("project" | "external"), name)) = path_scope(path) else {
            return Ok(());
        };
        if !self.partial || self.files.contains_key(path) {
            return Ok(());
        }
        task_shell::validate_path(name)?;
        let Some(project) = scope.project.cloned() else {
            return Ok(());
        };
        let name = name.to_owned();
        let mount = mount.to_owned();
        if let Some(data) = projects::blocking(scope.slots.clone(), move || {
            project.target_bytes(&mount, &name, 256 * 1024)
        })
        .await?
        {
            let source = Files::from([(path.to_owned(), STANDARD.encode(data))]);
            let mut view = self.files.clone();
            view.extend(source.clone());
            validate(&view)?;
            let id = format!("source-{}", digest(path.as_bytes()));
            if let Some((previous, false)) = scope
                .store
                .begin_operation(&id, "sandbox.source", &json!({"path":path}))
                .await?
            {
                self.import(serde_json::from_str(&previous).map_err(|_| invalid())?)?;
            } else {
                scope
                    .store
                    .finish_operation(&id, &json!(source).to_string(), false)
                    .await?;
                self.import(source)?;
            }
        }
        Ok(())
    }
    pub(super) async fn call(
        &mut self,
        scope: &Scope<'_>,
        tool: &str,
        id: &str,
        args: Value,
    ) -> AppResult<Value> {
        let op: Primitive = serde_json::from_value(args.clone()).map_err(|_| invalid())?;
        let writable = scope.project.is_none_or(|p| p.writable());
        let mutation = matches!(
            (&op, tool),
            (Primitive::Run { .. }, "execute")
                | (Primitive::Upload { .. }, "write_file" | "edit_file")
        );
        if !native(tool) || (!writable && mutation) {
            return Err(invalid());
        }
        self.initialize(scope).await?;
        if let Primitive::Download { path } = op {
            path_scope(&path)?;
            return Ok(match self.files.get(&path) {
                Some(data) => json!({"error":null,"data":data}),
                None => json!({"error":"file_not_found"}),
            });
        }
        if !mutation {
            if let Primitive::Run { command } = op
                && matches!(tool, "ls" | "read_file" | "glob" | "grep")
            {
                let run = self.run(scope, command, true, false).await?;
                return Ok(run.response(self.partial));
            }
            return Err(invalid());
        }
        let key = json!({"tool":tool,"hash":digest(args.to_string().as_bytes())});
        // A model call can perform an SDK download before its single mutating primitive.
        // Hash the model ID into a disjoint host-owned key, also bounding its length.
        let key_id = format!("native-{}", digest(id.as_bytes()));
        #[cfg(windows)]
        if let Some(intent) = scope.store.pending_writeback(&key_id, &key).await? {
            let record: Record = serde_json::from_value(intent).map_err(|_| invalid())?;
            Self::check_readback(scope, &record.published).await?;
            scope
                .store
                .finish_operation(
                    &key_id,
                    &serde_json::to_string(&record).map_err(|_| invalid())?,
                    false,
                )
                .await?;
            self.apply(&record);
            return Ok(record.result);
        }
        if let Some((data, failed)) = scope
            .store
            .begin_operation(&key_id, "sandbox.change", &key)
            .await?
        {
            if failed {
                return Err(AppErrorDto::new("ai.task_shell_failed", data));
            }
            return Ok(serde_json::from_str::<Record>(&data)
                .map_err(|_| invalid())?
                .result);
        }
        let operation = self.change(scope, op, &key_id).await;
        match operation {
            Ok(record) => {
                scope
                    .store
                    .finish_operation(
                        &key_id,
                        &serde_json::to_string(&record).map_err(|_| invalid())?,
                        false,
                    )
                    .await?;
                self.apply(&record);
                Ok(record.result)
            }
            Err(error) => {
                // A durable transaction intent must survive a failed readback.
                #[cfg(windows)]
                if scope
                    .store
                    .pending_writeback(&key_id, &key)
                    .await?
                    .is_some()
                {
                    return Err(error);
                }
                scope
                    .store
                    .finish_operation(&key_id, &error.message, true)
                    .await?;
                Err(error)
            }
        }
    }

    async fn run(
        &mut self,
        scope: &Scope<'_>,
        command: String,
        verify: bool,
        capture: bool,
    ) -> AppResult<Run> {
        if command.trim().is_empty() || command.contains('\0') || command.len() > 16384 {
            return Err(invalid());
        }
        let frame = json!({"native":true,"files":self.files,"layout":self.layout,"project":scope.project.is_some(),"external":scope.project.is_some_and(|p| p.has_additional()),
            "projectWritable":scope.project.is_some_and(|p| p.writable_mount("project")),
            "externalWritable":scope.project.is_some_and(|p| p.writable_mount("external")),"verify":verify,
            "capture":capture,"command":command,"timeoutMs":5000});
        self.shell.exchange(frame).await
    }
    async fn change(&mut self, scope: &Scope<'_>, op: Primitive, id: &str) -> AppResult<Record> {
        let mut record = Record::default();
        let mut execution_receipt = None;
        let next = match op {
            Primitive::Upload { path, data } => {
                let (root, leaf) = path_scope(&path)?;
                if self.layout.contains_key(&path) && !self.files.contains_key(&path) {
                    return Err(invalid());
                }
                if root != "work"
                    && (!scope.project.is_some_and(|p| p.writable_mount(root)) || protected(leaf))
                {
                    return Err(invalid());
                }
                let mut next = self.files.clone();
                next.insert(path, data);
                record.result = json!({"error":null});
                next
            }
            Primitive::Run { command } => {
                let dirty = self.dirty()?;
                if !dirty.is_empty() {
                    if !task_shell::writeback_qualified() {
                        return Err(AppErrorDto::new(
                            "ai.task_writeback_unavailable",
                            "此构建未放行项目写回",
                        ));
                    }
                    let count_id = format!("verify-{id}");
                    scope
                        .store
                        .begin_operation(&count_id, "sandbox.verify", &json!({}))
                        .await?;
                    if scope.store.operation_count("sandbox.verify").await? > 4 {
                        return Err(AppErrorDto::new(
                            "ai.task_writeback_attempt_limit",
                            "已用完四次项目验证机会",
                        ));
                    }
                    scope
                        .store
                        .finish_operation(&count_id, "null", false)
                        .await?;
                }
                let run = self.run(scope, command, !dirty.is_empty(), true).await?;
                record.result = run.response(self.partial);
                let logs = json!({"stdout":run.stdout,"stderr":run.stderr,"exitCode":run.exit_code,"error":run.error,"artifacts":[]});
                if run.error.is_some() || run.exit_code != Some(0) {
                    record.result["receipt"] = logs;
                    return Ok(record);
                }
                execution_receipt = Some(logs);
                validate(&run.files)?;
                for (p, mode) in &run.layout {
                    path_scope(p)?;
                    if *mode > 0o777 {
                        return Err(invalid());
                    }
                }
                record.layout = Some(run.layout);
                if self.baseline.keys().any(|p| !run.files.contains_key(p)) {
                    return Err(invalid());
                }
                if run.files.iter().any(|(p, d)| {
                    path_scope(p).is_ok_and(|(root, name)| {
                        root != "work"
                            && self.files.get(p) != Some(d)
                            && (!scope.project.is_some_and(|p| p.writable_mount(root))
                                || protected(name))
                    })
                }) {
                    return Err(invalid());
                }
                if !dirty.is_empty() {
                    #[cfg(windows)]
                    {
                        record.published = dirty;
                    }
                    #[cfg(not(windows))]
                    return Err(AppErrorDto::new(
                        "ai.task_writeback_unavailable",
                        "项目写回需要本地 NTFS 事务",
                    ));
                }
                run.files
            }
            _ => return Err(invalid()),
        };
        validate(&next)?;
        for (p, d) in &next {
            if self.files.get(p) != Some(d) {
                record.delta.insert(p.clone(), Some(d.clone()));
            }
        }
        for p in self.files.keys() {
            if !next.contains_key(p) {
                record.delta.insert(p.clone(), None);
            }
        }
        let changed = record
            .delta
            .iter()
            .filter_map(|(k, v)| v.as_ref().map(|d| (k.clone(), d.clone())))
            .collect();
        let mut ui = receipt(if execution_receipt.is_some() {
            &next
        } else {
            &changed
        })?;
        if let Some(mut logs) = execution_receipt {
            logs["artifacts"] = ui["artifacts"].take();
            ui = logs;
        }
        #[cfg(windows)]
        if !record.published.is_empty() {
            let project = scope.project.ok_or_else(invalid)?.clone();
            let changes = record
                .published
                .iter()
                .map(|(p, d)| {
                    let (mount, name) = path_scope(p)?;
                    let text = String::from_utf8(decode(next.get(p).ok_or_else(invalid)?)?)
                        .map_err(|_| invalid())?;
                    if !project.writable_mount(mount) || text.len() > 32768 || protected(name) {
                        return Err(invalid());
                    }
                    Ok(super::task_writeback::Change {
                        mount: mount.into(),
                        path: name.into(),
                        baseline: self.baseline.get(p).cloned(),
                        candidate: d.clone(),
                        text,
                    })
                })
                .collect::<AppResult<Vec<_>>>()?;
            ui["status"] = json!("written_and_verified");
            ui["readback"] = json!(record.published);
            record.result["output"] = json!(format!(
                "{}\nVerified project writeback: {}",
                record.result["output"].as_str().unwrap_or(""),
                record
                    .published
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            record.result["receipt"] = ui;
            scope.store.prepare_writeback(id, &json!(record)).await?;
            let token = scope.cancellation.child_token();
            let _guard = token.clone().drop_guard();
            project.commit(scope.slots.clone(), changes, token).await?;
            Self::check_readback(scope, &record.published).await?;
            return Ok(record);
        }
        record.result["receipt"] = ui;
        Ok(record)
    }
    fn dirty(&self) -> AppResult<Files> {
        let mut dirty = Files::new();
        for (path, data) in &self.files {
            if !path.starts_with("/work/") {
                let hash = digest(&decode(data)?);
                if self.baseline.get(path) != Some(&hash) {
                    dirty.insert(path.clone(), hash);
                }
            }
        }
        if dirty.len() > 16 {
            return Err(invalid());
        }
        Ok(dirty)
    }
    #[cfg(windows)]
    async fn check_readback(scope: &Scope<'_>, hashes: &Files) -> AppResult<()> {
        let project = scope.project.ok_or_else(invalid)?.clone();
        let hashes = hashes.clone();
        projects::blocking(scope.slots.clone(), move || {
            for (p, expected) in hashes {
                let (mount, name) = path_scope(&p)?;
                if project
                    .target_text(mount, name)?
                    .is_none_or(|s| digest(s.as_bytes()) != expected)
                {
                    return Err(AppErrorDto::new(
                        "ai.task_writeback_conflict",
                        "项目内容与待核对的已验证候选不一致",
                    ));
                }
            }
            Ok(())
        })
        .await
    }
    pub(super) async fn close(&mut self) -> AppResult<()> {
        self.shell.close().await
    }
}

fn protected(name: &str) -> bool {
    name.split('/')
        .any(|s| s.eq_ignore_ascii_case("AGENTS.md") || s.eq_ignore_ascii_case("config.toml"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    error: Option<String>,
    #[serde(default)]
    files: Files,
    #[serde(default)]
    layout: Layout,
}
impl Run {
    fn response(&self, partial: bool) -> Value {
        let mut output = self.stdout.clone();
        if !self.stderr.is_empty() {
            output.push_str(&self.stderr);
        }
        if let Some(error) = &self.error {
            output.push_str(&format!("\n{error}"));
        }

        json!({"partial":partial,"output":output,"exitCode":if self.error.is_some(){Some(1)}else{self.exit_code},"truncated":self.error.as_deref()==Some("ai.task_shell_output_limit")})
    }
}
