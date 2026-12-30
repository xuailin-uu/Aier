//! Private backend primitives for Deep Agents. Only the Rust host owns project paths,
//! filesystem transactions and the WSL process. Backend receipts are task-local.
#[cfg(windows)]
use super::task_writeback::WritebackBudget;
use super::{
    agent::{AgentDiffFile, AgentDiffKind, AgentDiffPage, AgentDiffText},
    projects::{self, ProjectRun},
    task_shell::{self, TaskShell},
    task_writeback::{self, Change, Entry, Tree},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ai_agent_repository::{AgentJournal, EvidenceTarget, StorageRequest},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

const MAX_COMMAND_BYTES: usize = 16_384;

type Files = BTreeMap<String, String>;
type Layout = BTreeMap<String, u32>;
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct DeferredFile {
    pub bytes: u64,
    pub version: String,
}
pub(super) type Catalog = BTreeMap<String, DeferredFile>;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
enum CatalogOperation {
    Move { from: String, path: String },
    Copy { from: String, path: String },
    Delete { path: String },
}
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub files: Files,
    #[serde(default)]
    pub layout: Layout,
    pub partial: bool,
    #[serde(default)]
    pub listing_truncated: bool,
    #[serde(default)]
    pub catalog: Catalog,
    // Metadata only. Unmaterialized directories must never look like deletions.
    #[serde(default)]
    pub directories: BTreeMap<String, Option<String>>,
}

#[derive(Serialize, Deserialize)]
struct FileReview {
    path: String,
    version: String,
    resolved: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Record {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    staging: Option<bool>,
    result: Value,
    #[serde(default)]
    layout: Option<Layout>,
    delta: BTreeMap<String, Option<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    work_blocks: work_blocks::Index,
    // Old receipts only persisted the hashes of published files.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    published: Files,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    effects: Vec<Change>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    parents: BTreeMap<String, Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh: Option<FileReview>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    catalog_delta: BTreeMap<String, Option<DeferredFile>>,
}

// A command may switch to the background only before it starts publishing
// project files. The same gate is shared by the host and the sandbox owner.
#[derive(Default)]
pub(super) struct CommandYield(std::sync::atomic::AtomicU8);

impl CommandYield {
    const FOREGROUND: u8 = 0;
    const BACKGROUND: u8 = 1;
    const PUBLISHING: u8 = 2;

    pub(super) fn to_background(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.0
            .compare_exchange(
                Self::FOREGROUND,
                Self::BACKGROUND,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(super) fn keep_foreground(&self) {
        use std::sync::atomic::Ordering;
        self.0.store(Self::FOREGROUND, Ordering::Release);
    }

    fn defer_writeback(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.0.compare_exchange(
            Self::FOREGROUND,
            Self::PUBLISHING,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) == Err(Self::BACKGROUND)
    }
}

#[derive(Default)]
pub(super) struct Sandbox {
    browser_diagnostic: Option<Value>,
    team_project: bool,
    candidate_runs: Vec<String>,
    pending_work: work_blocks::Index,
    writable_drives: bool,
    staging: bool,
    loaded: bool,
    origin_files: Files,
    origin_catalog: Catalog,
    files: Files,
    baseline: Tree,
    pending_merges: BTreeMap<String, String>,
    directories: BTreeMap<String, Option<String>>,
    catalog: Catalog,
    layout: Layout,
    partial: bool,
    listing_truncated: bool,
    shell: TaskShell,
    command_timeouts: Option<(u64, u64)>,
    yielding_command: Option<Arc<CommandYield>>,
}
pub(super) fn background_writeback_unavailable() -> AppErrorDto {
    AppErrorDto::new("ai.task_writeback_unavailable", "后台项目写回需要本地 NTFS 事务")
}

pub(super) struct Scope<'a> {
    pub project: Option<&'a Arc<ProjectRun>>,
    pub store: &'a AgentJournal,
    pub slots: Arc<Semaphore>,
    pub cancellation: &'a CancellationToken,
}
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum CommandClass {
    Ordinary,
    Long,
    Download,
    Proxy,
}

// Match the sidecar's signed timer range after the Windows approval
// period and command result teardown. Each runtime still owns its finite lease.
pub(super) const MAX_COMMAND_TIMEOUT_MS: u64 = i32::MAX as u64 - 95_000;

pub(super) fn command_timeout(requested: Option<u64>, default: u64) -> AppResult<u64> {
    let effective = requested.unwrap_or(default);
    if !(1..=MAX_COMMAND_TIMEOUT_MS).contains(&effective) {
        return Err(AppErrorDto::new(
            "ai.agent_tool_arguments_invalid",
            format!("命令超时须为 1 到 {MAX_COMMAND_TIMEOUT_MS} 毫秒"),
        ));
    }
    Ok(effective)
}

#[cfg(windows)]
pub(super) fn wsl_unavailable(code: &str) -> bool {
    matches!(
        code,
        "ai.task_shell_unavailable" | "ai.task_runtime_unavailable"
    )
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Primitive {
    ContextRead {
        path: String,
        offset: u32,
        limit: u32,
    },
    ContextGrep {
        path: String,
        pattern: String,
        glob: Option<String>,
        limit: u32,
        cursor: Option<super::context_files::SearchCursor>,
    },
    BeginEdit,
    RefreshEdit {
        path: String,
        version: Option<String>,
    },
    VerifyEdit {
        command: String,
    },
    Run {
        command: Invocation,
        #[serde(rename = "timeoutMs")]
        timeout_ms: Option<u64>,
        #[serde(rename = "commandClass")]
        _command_class: Option<CommandClass>,
        #[serde(rename = "retryOf")]
        _retry_of: Option<String>,
    },
    Download {
        path: String,
    },
    DriveGlob {
        path: String,
        pattern: String,
        #[serde(rename = "projectFirst")]
        project_first: bool,
    },
    Upload {
        path: String,
        data: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Invocation {
    Shell(String),
    Script {
        runtime: Interpreter,
        file_path: String,
        args: Vec<String>,
    },
}

impl Invocation {
    fn names_file(&self, path: &str) -> bool {
        let matches = |name: &str| match self {
            Self::Script {
                file_path, args, ..
            } => file_path == name || args.iter().any(|arg| arg == name),
            Self::Shell(command) => {
                let boundary = |c: char| c.is_whitespace() || "'\";|&()=<>".contains(c);
                command.match_indices(name).any(|(i, _)| {
                    let left = command[..i].strip_suffix("./").unwrap_or(&command[..i]);
                    let right = &command[i + name.len()..];
                    left.chars().next_back().is_none_or(boundary)
                        && (right.starts_with("::") || right.chars().next().is_none_or(boundary))
                })
            }
        };
        matches(path) || path.strip_prefix("/project/").is_some_and(matches)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Interpreter {
    Python,
    Node,
    Bash,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SkillRun {
    id: String,
    revision: String,
    content_hash: String,
    directory: String,
    files: Files,
    cwd: String,
    env: BTreeMap<String, String>,
    output_dir: String,
}

pub(super) struct SkillCommand {
    execution: SkillRun,
    invocation: Value,
}

pub(super) struct SkillBackgroundResult {
    result: Value,
    changes: BTreeMap<String, (Option<String>, Option<String>)>,
}

mod batch;
pub(super) mod browser;
mod file_workers;
mod handoff;
mod snapshot_query;
mod work_blocks;

pub(super) fn native(name: &str) -> bool {
    matches!(
        name,
        "ls" | "glob"
            | "read_batch"
            | "grep"
            | "read_file"
            | "write_file"
            | "edit_file"
            | "execute"
            | "run_script"
            | "project_edit"
    )
}
fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "任务文件路径、内容或容量超出范围",
    )
}
fn catalog_error() -> AppErrorDto {
    AppErrorDto::new(
        "ai.task_file_operation_invalid",
        "文件操作清单含无效来源或重复目标，请核对目录清单",
    )
}
pub(super) fn diff_unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_diff_unavailable",
        "这条回复的文件差异记录已不可用",
    )
}

fn mutation_intent(tool: &str, args: &Value) -> Value {
    json!({"tool":tool,"hash":digest(args.to_string().as_bytes())})
}

fn team_read_probe(command: &str) -> bool {
    use super::agent_repair::Method;
    if matches!(Method::from_command(command), Some(Method::Document(_))) {
        return true;
    }
    let mut words = command.split(' ');
    matches!(words.next(), Some("test" | "/usr/bin/test"))
        && matches!(words.next(), Some("-e" | "-f" | "-d" | "-s" | "-r"))
        && words.next().is_some_and(|path| {
            !path.is_empty()
                && path
                    .chars()
                    .all(|c| c.is_alphanumeric() || "/._-".contains(c))
        })
        && words.next().is_none()
}

pub(super) async fn team_command_retry(
    store: &AgentJournal,
    tool: &str,
    call: &str,
    args: &Value,
    cancellation: &CancellationToken,
    on_event: &mut (impl FnMut(super::agent::AgentEvent) -> AppResult<()> + Send),
) -> AppResult<Option<AgentJournal>> {
    use super::agent_questions::{QuestionSession, wait_for_user};

    if !matches!(
        (tool, args["operation"].as_str()),
        ("execute" | "run_script", Some("run")) | ("project_edit", Some("verifyEdit"))
    ) {
        return Ok(None);
    }
    let key = mutation_intent(tool, args);
    let Some(saved) = store
        .previous_team_command(&mutation_key(call), &key)
        .await?
    else {
        return Ok(None);
    };
    let record: Record = serde_json::from_str(&saved).map_err(|_| {
        AppErrorDto::new(
            "ai.agent_operation_uncertain",
            "上次命令回执不完整，需先核对执行结果",
        )
    })?;
    if !record.effects.is_empty()
        || !record.published.is_empty()
        || !record.work_blocks.is_empty()
        || !record.delta.is_empty()
        || !record.catalog_delta.is_empty()
    {
        return Ok(None);
    }

    if tool == "execute" && args["command"].as_str().is_some_and(team_read_probe) {
        return Ok(Some(store.clone().with_team_priors(&[])));
    }
    let mut details = json!({"tool":tool,"arguments":args});
    super::agent_trace::redact_credentials(&mut details, 0);
    let question = QuestionSession::team_recheck(details.to_string())?;
    if !wait_for_user(question, cancellation, on_event).await? {
        return Err(AppErrorDto::new(
            "ai.team_command_recheck_declined",
            "未获重新执行授权，不能用旧回执证明当前结果。可改用只读工具核对",
        ));
    }
    Ok(Some(store.clone().with_team_priors(&[])))
}

pub(super) fn mutation_key(id: &str) -> String {
    format!("native-{}", digest(id.as_bytes()))
}

fn project_basis(files: &Files) -> AppResult<String> {
    let project = files
        .iter()
        .filter(|(k, _)| k.starts_with("/project/"))
        .collect::<BTreeMap<_, _>>();
    Ok(digest(
        &serde_json::to_vec(&project).map_err(|_| invalid())?,
    ))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn decode(data: &str) -> AppResult<Vec<u8>> {
    STANDARD.decode(data).map_err(|_| invalid())
}
pub(super) fn snapshot_preview(
    path: &str,
    encoded: &str,
) -> AppResult<crate::contracts::FilePreview> {
    crate::modules::file_browser::FileBrowserService::preview_snapshot(path, decode(encoded)?)
}

// Keep a single journal key for the shell mount and the public delivery path.
pub(super) fn canonical_output(path: &str) -> std::borrow::Cow<'_, str> {
    if path == "/outputs" || path.starts_with("/outputs/") {
        format!("/work{path}").into()
    } else {
        path.into()
    }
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

fn drive_path(path: &str) -> bool {
    let Some(relative) = path.strip_prefix("/mnt/") else {
        return false;
    };
    let mut parts = relative.trim_end_matches('/').split('/');
    parts
        .next()
        .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase())
        && path.len() <= 4096
        && parts.all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains(['\\', ':', '\0']))
}
fn validate(files: &Files) -> AppResult<()> {
    let mut names = std::collections::BTreeSet::new();
    for (path, data) in files {
        path_scope(path)?;
        let _ = decode(data)?;
        if !names.insert(path.to_lowercase()) {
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
fn project_tree(files: &Files, layout: &Layout) -> AppResult<Tree> {
    let mut tree = Tree::new();
    for (path, mode) in layout {
        path_scope(path)?;
        if *mode > 0o777 {
            return Err(invalid());
        }
        if !path.starts_with("/work/") && !files.contains_key(path) {
            tree.insert(path.clone(), Entry::Directory);
        }
    }
    for (path, data) in files {
        if !path.starts_with("/work/") {
            tree.insert(path.clone(), Entry::File(digest(&decode(data)?)));
        }
    }
    let paths: Vec<_> = tree.keys().cloned().collect();
    for path in paths {
        let mut current = path.as_str();
        while let Some((parent, _)) = current.rsplit_once('/') {
            if parent.matches('/').count() < 2 {
                break;
            }
            if matches!(
                tree.entry(parent.to_owned()).or_insert(Entry::Directory),
                Entry::File(_)
            ) {
                return Err(invalid());
            }
            current = parent;
        }
    }
    let mut names = BTreeSet::new();
    if tree.keys().any(|p| !names.insert(p.to_lowercase())) {
        return Err(invalid());
    }
    Ok(tree)
}

struct ChangedFile<'a> {
    old: Option<&'a String>,
    new: Option<&'a String>,
    kind: AgentDiffKind,
    deferred: bool,
}

impl ChangedFile<'_> {
    fn text(&self) -> AppResult<Option<AgentDiffText>> {
        if self.deferred {
            return Ok(None);
        }
        let old = decode(self.old.map_or("", String::as_str))?;
        let new = decode(self.new.map_or("", String::as_str))?;
        Ok(match (String::from_utf8(old), String::from_utf8(new)) {
            (Ok(before), Ok(after)) if !before.contains('\0') && !after.contains('\0') => {
                Some(AgentDiffText { before, after })
            }
            _ => None,
        })
    }

    fn line_counts(&self) -> AppResult<Option<(u32, u32)>> {
        use imara_diff::{Algorithm, diff, intern::InternedInput, sources::lines_with_terminator};
        Ok(self.text()?.map(|text| {
            let mut counts = (0, 0);
            let input = InternedInput::new(
                lines_with_terminator(&text.before),
                lines_with_terminator(&text.after),
            );
            diff(
                Algorithm::Histogram,
                &input,
                |old: std::ops::Range<u32>, new: std::ops::Range<u32>| {
                    counts.0 += new.end - new.start;
                    counts.1 += old.end - old.start;
                },
            );
            counts
        }))
    }
}

struct FileChanges<'a> {
    before: &'a Files,
    after: &'a Files,
    old_catalog: &'a Catalog,
    catalog: &'a Catalog,
}

impl<'a> FileChanges<'a> {
    fn paths(&self, include: impl Fn(&str) -> bool) -> BTreeSet<&'a String> {
        self.before
            .keys()
            .chain(self.after.keys())
            .chain(self.old_catalog.keys())
            .chain(self.catalog.keys())
            .filter(|path| include(path))
            .collect()
    }

    fn changed_file(&self, path: &str) -> AppResult<Option<ChangedFile<'a>>> {
        let old = self.before.get(path);
        let new = self.after.get(path);
        let old_deferred = self.old_catalog.get(path);
        let new_deferred = self.catalog.get(path);
        let deferred = old_deferred.is_some() || new_deferred.is_some();
        let equal = if deferred {
            let version =
                |data: Option<&String>, file: Option<&DeferredFile>| -> AppResult<Option<String>> {
                    if let Some(file) = file {
                        Ok(Some(file.version.clone()))
                    } else {
                        data.map(|value| decode(value).map(|bytes| digest(&bytes)))
                            .transpose()
                    }
                };
            version(old, old_deferred)? == version(new, new_deferred)?
        } else {
            old == new
        };
        if equal {
            return Ok(None);
        }
        let kind = if old.is_none() && old_deferred.is_none() {
            AgentDiffKind::Created
        } else if new.is_none() && new_deferred.is_none() {
            AgentDiffKind::Deleted
        } else {
            AgentDiffKind::Modified
        };
        Ok(Some(ChangedFile {
            old,
            new,
            kind,
            deferred,
        }))
    }
}

// Presentation only. Images remain in the task journal and writeback transaction.
fn image_path(path: &str) -> bool {
    matches!(
        path.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "bmp"
                | "ico"
                | "svg"
                | "avif"
                | "heic"
                | "heif"
                | "tif"
                | "tiff"
                | "jxl"
        )
    )
}

// The journal also backs downloads and external edits. Only the selected project
// contributes to code statistics, including edits staged for verification.
fn project_file(path: &str) -> bool {
    path.starts_with("/project/")
}

fn change_summary(
    before: &Files,
    after: &Files,
    old_catalog: &Catalog,
    catalog: &Catalog,
) -> AppResult<super::agent::AgentChangeSummary> {
    let mut summary = super::agent::AgentChangeSummary::default();
    let changes = FileChanges {
        before,
        after,
        old_catalog,
        catalog,
    };
    for path in changes.paths(|path| project_file(path) || image_path(path)) {
        if let Some(file) = changes.changed_file(path)? {
            if image_path(path) {
                *summary.image_count.get_or_insert(0) += 1;
                continue;
            }
            summary.files += 1;
            if let Some((added, removed)) = file.line_counts()? {
                summary.added += added;
                summary.removed += removed;
            } else {
                summary.uncounted += 1;
            }
        }
    }
    if summary.files > 0 {
        summary.project_only = Some(true);
        summary.image_count.get_or_insert(0);
    }
    Ok(summary)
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
    #[cfg(windows)]
    async fn resolve_parents(
        &self,
        scope: &Scope<'_>,
        record: &mut Record,
        paths: Vec<String>,
    ) -> AppResult<()> {
        if (!self.partial && !self.team_project) || paths.is_empty() {
            return Ok(());
        }
        let mut unknown = BTreeSet::new();
        for path in paths {
            let mut current = path.as_str();
            while let Some((parent, _)) = current.rsplit_once('/') {
                if parent.matches('/').count() < 2 {
                    break;
                }
                if let Some(identity) = self.directories.get(parent) {
                    record.parents.insert(parent.to_owned(), identity.clone());
                } else if !self.baseline.contains_key(parent) {
                    if self.team_project && !self.listing_truncated {
                        record.parents.insert(parent.to_owned(), None);
                    } else {
                        unknown.insert(parent.to_owned());
                    }
                }
                current = parent;
            }
        }
        if !unknown.is_empty() {
            let project = scope.project.ok_or_else(invalid)?.clone();
            let found = projects::blocking(scope.slots.clone(), move || {
                unknown
                    .into_iter()
                    .map(|p| {
                        let identity = project.parent_identity(&p)?;
                        Ok((p, identity))
                    })
                    .collect::<AppResult<Vec<_>>>()
            })
            .await?;
            record.parents.extend(found);
        }
        // Suppress only implicit mkdir for a verified ancestor. Never suppress
        // file creates, deletes, replacements, or a known-absent parent.
        record.effects.retain(|c| {
            !(c.before.is_none()
                && c.after == Some(Entry::Directory)
                && record.parents.get(&c.path).is_some_and(Option::is_some))
        });
        Ok(())
    }

    pub(super) fn stage_team_project(&mut self) {
        self.team_project = true;
    }

    pub(super) fn set_drive_access(&mut self, writable: bool) {
        self.writable_drives = writable;
    }

    pub(super) fn set_command_timeouts(&mut self, params: super::agent_settings::HostParameters) {
        self.command_timeouts = Some((
            u64::from(params.project_command_timeout_s) * 1000,
            u64::from(params.sandbox_command_timeout_s) * 1000,
        ));
    }

    pub(super) fn set_originals(&mut self, images: Vec<task_shell::TaskOriginal>) {
        self.shell.originals = images;
    }

    pub(super) fn set_environment(&mut self, environment: BTreeMap<String, String>) {
        self.shell.environment = environment;
    }

    // A branch starts at the parent's observed versions, but must never borrow
    // its live shell or publish its unverified changes.
    pub(super) fn fork(&self) -> Self {
        let mut child = Self {
            team_project: self.team_project,
            writable_drives: self.writable_drives,
            loaded: self.loaded,
            origin_files: self.origin_files.clone(),
            origin_catalog: self.origin_catalog.clone(),
            files: self.files.clone(),
            baseline: self.baseline.clone(),
            directories: self.directories.clone(),
            catalog: self.catalog.clone(),
            layout: self.layout.clone(),
            partial: self.partial,
            listing_truncated: self.listing_truncated,
            command_timeouts: self.command_timeouts,
            ..Self::default()
        };
        child.set_environment(self.shell.environment.clone());
        child.set_originals(self.shell.originals.clone());
        child
    }

    pub(super) fn has_candidates(&self) -> bool {
        self.staging || !self.pending_merges.is_empty()
    }

    pub(super) fn is_staging(&self) -> bool {
        self.staging
    }

    pub(super) fn set_command_yield(&mut self, gate: Option<Arc<CommandYield>>) {
        self.yielding_command = gate;
    }

    fn apply(&mut self, record: &Record) {
        self.remember_browser_environment(&record.result);
        if let Some(staging) = record.staging {
            self.staging = staging;
        }
        for (path, data) in &record.delta {
            if let Some(data) = data {
                self.files.insert(path.clone(), data.clone());
            } else {
                self.files.remove(path);
            }
        }
        for (path, hash) in &record.published {
            self.baseline
                .insert(path.clone(), Entry::File(hash.clone()));
        }
        for (path, entry) in &record.catalog_delta {
            if let Some(file) = entry {
                self.catalog.insert(path.clone(), file.clone());
            } else {
                self.catalog.remove(path);
            }
        }
        if let Some(FileReview {
            path,
            version,
            resolved,
        }) = &record.refresh
        {
            if !*resolved {
                self.pending_merges.insert(path.clone(), version.clone());
            } else {
                self.pending_merges.remove(path);
                if version == "missing" {
                    self.baseline.remove(path);
                    self.origin_files.remove(path);
                } else {
                    self.baseline
                        .insert(path.clone(), Entry::File(version.clone()));
                    if let Some(data) = self.files.get(&format!("/work/current-{version}")) {
                        self.origin_files.insert(path.clone(), data.clone());
                    }
                }
            }
        }
        self.directories.extend(record.parents.clone());
        if !record.effects.is_empty() {
            for (path, identity) in &record.parents {
                if identity.is_some() {
                    self.baseline
                        .entry(path.clone())
                        .or_insert(Entry::Directory);
                }
            }
        }
        for change in &record.effects {
            if change.before == Some(Entry::Directory)
                || (change.after == Some(Entry::Directory)
                    && !record
                        .parents
                        .get(&change.path)
                        .is_some_and(Option::is_some))
            {
                self.directories.remove(&change.path);
            }
            if record.catalog_delta.contains_key(&change.path) {
                continue;
            }
            if let Some(entry) = &change.after {
                self.baseline.insert(change.path.clone(), entry.clone());
            } else {
                self.baseline.remove(&change.path);
            }
        }
        if let Some(layout) = &record.layout {
            self.layout = layout.clone();
        }
    }
    // Restore before dispatch so the very first Git, Windows or Skill action
    // sees staged edits too. A task with no prior snapshot stays lazy.
    pub(super) async fn restore_saved(
        &mut self,
        store: &AgentJournal,
        slots: Arc<Semaphore>,
    ) -> AppResult<()> {
        let mut saved = store.sandbox_receipts(true).await?.into_iter();
        let Some((name, data)) = saved.next() else {
            return Ok(());
        };
        if name != "sandbox.origin" {
            return Err(invalid());
        }
        self.load_origin(serde_json::from_str(&data).map_err(|_| invalid())?)?;
        for (name, data) in saved {
            self.replay_receipt(&name, &data)?;
        }
        self.restore_work(store, slots).await?;
        self.loaded = true;
        Ok(())
    }

    pub(super) async fn initialize(&mut self, scope: &Scope<'_>) -> AppResult<()> {
        if self.loaded {
            return Ok(());
        }
        let snapshot: Snapshot = if let Some((s, false)) = scope.store.sandbox_origin().await? {
            serde_json::from_str(&s).map_err(|_| invalid())?
        } else {
            let snapshot = if let Some(project) = scope.project {
                let project = project.clone();
                projects::blocking(scope.slots.clone(), move || project.sandbox_snapshot()).await?
            } else {
                Snapshot::default()
            };
            let snapshot = self.attach_handoff(scope, snapshot).await?;
            let data = serde_json::to_string(&snapshot).map_err(|_| invalid())?;
            scope
                .store
                .finish_operation("sandbox-origin", &data, false)
                .await?;
            let (data, false) = scope.store.sandbox_origin().await?.ok_or_else(invalid)? else {
                return Err(invalid());
            };
            serde_json::from_str(&data).map_err(|_| invalid())?
        };
        self.load_origin(snapshot)?;
        for (name, data) in scope.store.sandbox_receipts(false).await? {
            self.replay_receipt(&name, &data)?;
        }
        self.restore_work(scope.store, scope.slots.clone()).await?;
        self.loaded = true;
        Ok(())
    }

    fn load_origin(&mut self, snapshot: Snapshot) -> AppResult<()> {
        self.baseline = project_tree(&snapshot.files, &snapshot.layout)?;
        self.origin_files = snapshot.files.clone();
        self.origin_catalog = snapshot.catalog.clone();
        self.files = snapshot.files;
        self.layout = snapshot.layout;
        self.partial = snapshot.partial;
        self.listing_truncated = snapshot.listing_truncated;
        self.catalog = snapshot.catalog;
        self.directories = snapshot.directories;
        Ok(())
    }

    fn replay_receipt(&mut self, name: &str, data: &str) -> AppResult<()> {
        if name == "sandbox.source" {
            self.import(serde_json::from_str(data).map_err(|_| invalid())?)?;
        } else {
            let mut record: Record = serde_json::from_str(data).map_err(|_| invalid())?;
            for path in record.delta.keys() {
                self.pending_work.remove(path);
            }
            self.pending_work.append(&mut record.work_blocks);
            if name == "skills.sync" {
                self.apply_skill_sync(&record);
            } else {
                self.apply(&record);
            }
        }
        Ok(())
    }

    // Open a read-only projection at the journal boundary for the selected reply.
    // This projection never initializes a sandbox from live disk or starts a shell.
    pub(super) async fn diff_snapshot(
        pool: &sqlx::SqlitePool,
        conversation: String,
        message: String,
        call: String,
    ) -> AppResult<Self> {
        let receipts = AgentJournal::message_diff_receipts(
            pool,
            conversation.clone(),
            message.clone(),
            mutation_key(&call),
        );
        futures::pin_mut!(receipts);
        let mut snapshot = Self::default();
        let mut origin = false;
        while let Some((name, data)) = receipts.try_next().await.map_err(|_| {
            crate::error::AppErrorDto::new("ai.chat_read_failed", "无法读取文件差异记录")
        })? {
            if name == "sandbox.origin" {
                snapshot
                    .load_origin(serde_json::from_str(&data).map_err(|_| diff_unavailable())?)?;
                origin = true;
            } else if origin {
                snapshot.replay_receipt(&name, &data)?;
            }
        }
        if origin {
            snapshot
                .restore_diff_work(pool, &conversation, &message)
                .await?;
            Ok(snapshot)
        } else {
            Err(diff_unavailable())
        }
    }

    fn file_changes(&self) -> FileChanges<'_> {
        FileChanges {
            before: &self.origin_files,
            after: &self.files,
            old_catalog: &self.origin_catalog,
            catalog: &self.catalog,
        }
    }

    pub(super) fn artifacts(&self) -> AppResult<super::agent::AgentArtifacts> {
        let changes = self.file_changes();
        let summary = change_summary(
            changes.before,
            changes.after,
            changes.old_catalog,
            changes.catalog,
        )?;
        let mut images = Vec::new();
        let mut files = Vec::new();
        // A reply can only deliver a retained file it created, never a pre-existing input.
        for path in changes.after.keys() {
            if !changes.before.contains_key(path) && !changes.old_catalog.contains_key(path) {
                let public = if path.starts_with("/work/outputs/") {
                    &path["/work".len()..]
                } else {
                    path.as_str()
                };
                if image_path(path) {
                    images.push(public.to_owned());
                } else {
                    files.push(public.to_owned());
                }
            }
        }
        Ok(super::agent::AgentArtifacts {
            summary,
            images,
            files,
        })
    }

    pub(super) fn diff_page(&self, offset: u32) -> AppResult<AgentDiffPage> {
        const PAGE_SIZE: usize = 5;
        let changes = self.file_changes();
        let mut items = Vec::with_capacity(PAGE_SIZE);
        let mut remaining_skip = offset;
        let mut next_offset = None;
        for path in changes.paths(project_file) {
            if image_path(path) {
                continue;
            }
            let Some(file) = changes.changed_file(path)? else {
                continue;
            };
            if remaining_skip > 0 {
                remaining_skip -= 1;
                continue;
            }
            if items.len() == PAGE_SIZE {
                next_offset = Some(offset + PAGE_SIZE as u32);
                break;
            }
            let counts = file.line_counts()?;
            items.push(AgentDiffFile {
                path: path.clone(),
                kind: file.kind,
                added: counts.map(|(added, _)| added),
                removed: counts.map(|(_, removed)| removed),
            });
        }
        Ok(AgentDiffPage { items, next_offset })
    }

    pub(super) fn created_file(&self, path: &str) -> AppResult<Option<&String>> {
        let path = canonical_output(path);
        path_scope(&path).map_err(|_| diff_unavailable())?;
        let file = self
            .file_changes()
            .changed_file(&path)?
            .ok_or_else(diff_unavailable)?;
        if !matches!(file.kind, AgentDiffKind::Created) {
            return Err(diff_unavailable());
        }
        Ok(file.new)
    }

    pub(super) fn team_project_revision(
        &self,
        path: &str,
        before: &str,
        after: &str,
    ) -> AppResult<Option<String>> {
        if !path.starts_with("/project/") || path_scope(path).is_err() {
            return Err(diff_unavailable());
        }
        let Some(file) = self.file_changes().changed_file(path)? else {
            return Ok(None);
        };
        let (AgentDiffKind::Modified, Some(new)) = (file.kind, file.new) else {
            return Ok(None);
        };
        let base = match file.old {
            Some(old) => digest(&decode(old)?),
            None => match self.origin_catalog.get(path) {
                Some(entry) => entry.version.clone(),
                None => return Ok(None),
            },
        };
        if !base.eq_ignore_ascii_case(before) || !digest(&decode(new)?).eq_ignore_ascii_case(after)
        {
            return Ok(None);
        }
        Ok(Some(new.clone()))
    }

    pub(super) fn diff_preview(
        &self,
        path: &str,
    ) -> AppResult<Option<crate::contracts::FilePreview>> {
        self.created_file(path)?
            .map(|encoded| snapshot_preview(path, encoded))
            .transpose()
    }

    pub(super) fn diff_text(&self, path: &str) -> AppResult<Option<AgentDiffText>> {
        if !project_file(path) || image_path(path) {
            return Err(diff_unavailable());
        }
        path_scope(path).map_err(|_| diff_unavailable())?;
        self.file_changes()
            .changed_file(path)?
            .ok_or_else(diff_unavailable)?
            .text()
    }

    fn import(&mut self, source: Files) -> AppResult<()> {
        self.baseline.extend(project_tree(&source, &Layout::new())?);
        for (path, data) in &source {
            if self.origin_catalog.get(path).is_some_and(|entry| {
                self.catalog
                    .get(path)
                    .is_some_and(|current| current.version == entry.version)
            }) {
                self.origin_catalog.remove(path);
                self.origin_files.insert(path.clone(), data.clone());
            }
            self.catalog.remove(path);
        }
        self.files.extend(source);
        Ok(())
    }
    pub(super) async fn materialize(&mut self, scope: &Scope<'_>, path: &str) -> AppResult<()> {
        if path.starts_with("/conversation/") {
            return Ok(());
        }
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
            project.target_bytes(&mount, &name, u64::MAX)
        })
        .await?
        {
            let source = Files::from([(path.to_owned(), STANDARD.encode(data))]);
            let mut view = self.files.clone();
            view.extend(source.clone());
            validate(&view)?;
            let id = format!(
                "source-{}",
                digest(json!([path, source]).to_string().as_bytes())
            );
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
    // Materialization may update the journal. Complete it on the owning sandbox
    // before handing an isolated, bounded snapshot to a read-only tool.
    pub(super) async fn read_view(
        &mut self,
        scope: &Scope<'_>,
        path: Option<&str>,
    ) -> AppResult<Self> {
        if let Some(path) = path.filter(|p| {
            p.starts_with("/inputs/images/")
                || p.strip_prefix("/upfiles/").is_some_and(|s| !s.is_empty())
        }) {
            let mut view = Self::default();
            view.shell.originals.extend(
                self.shell
                    .originals
                    .iter()
                    .find(|item| item.virtual_path() == path)
                    .cloned(),
            );
            return Ok(view);
        }
        // Browser captures live only in the task journal. Reading one needs no project snapshot.
        if path.is_some_and(|p| p.starts_with("/screenshots/")) {
            return Ok(Self::default());
        }
        self.initialize(scope).await?;
        if let Some(path) = path {
            self.materialize(scope, path).await?;
        }
        let mut shell = task_shell::TaskShell::default();
        shell.originals.extend(
            self.shell
                .originals
                .iter()
                .filter(|file| file.upload)
                .cloned(),
        );
        Ok(Self {
            files: self.files.clone(),
            catalog: self.catalog.clone(),
            layout: self.layout.clone(),
            partial: self.partial,
            listing_truncated: self.listing_truncated,
            loaded: true,
            shell,
            ..Self::default()
        })
    }

    pub(super) async fn call(
        &mut self,
        scope: &Scope<'_>,
        tool: &str,
        id: &str,
        args: Value,
    ) -> AppResult<Value> {
        let image = (tool == "read_file" && args["operation"] == "download")
            .then(|| args["path"].as_str().map(str::to_owned))
            .flatten();
        let result = self.call_inner(scope, tool, id, args, None).await?;
        if let (Some(path), Some(data)) = (image, result["data"].as_str())
            && image_path(&path)
            && let Err(error) = scope
                .store
                .record_image(id, &path, data, drive_path(&path))
                .await
        {
            // A preview must never turn a successful model read into a failed tool call.
            tracing::warn!(code = %error.code, "agent image preview unavailable");
        }
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_skill(
        scope: &Scope<'_>,
        call: &str,
        id: &str,
        revision: &str,
        content_hash: &str,
        directory: String,
        files: Files,
        runtime: &str,
        script: String,
        args: Vec<String>,
        cwd: Option<String>,
        env: BTreeMap<String, String>,
        timeout_ms: Option<u64>,
    ) -> AppResult<SkillCommand> {
        let cwd = cwd.unwrap_or_else(|| {
            if scope.project.is_some() {
                "/project".into()
            } else {
                "/work".into()
            }
        });
        let root = if matches!(cwd.as_str(), "/work" | "/project" | "/external") {
            &cwd[1..]
        } else {
            path_scope(&cwd)?.0
        };
        if root == "project" && scope.project.is_none()
            || root == "external" && !scope.project.is_some_and(|p| p.has_additional())
            || env.len() > 16
            || env.iter().any(|(key, value)| {
                !key.starts_with("SKILL_")
                    || key.len() > 64
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                    || matches!(key.as_str(), "SKILL_DIR" | "SKILL_WORKSPACE_DIR")
                    || value.len() > 512
                    || value.contains('\0')
            })
        {
            return Err(invalid());
        }
        let file_path = format!("{directory}/{script}");
        let args = json!({"operation":"run","command":{"runtime":runtime,"file_path":file_path,"args":args},"timeoutMs":timeout_ms});
        let execution = SkillRun {
            id: id.into(),
            revision: revision.into(),
            content_hash: content_hash.into(),
            directory,
            files,
            cwd,
            env,
            output_dir: format!("/work/skill-output-{}", &digest(call.as_bytes())[..16]),
        };
        Ok(SkillCommand {
            execution,
            invocation: args,
        })
    }

    pub(super) async fn run_skill(
        &mut self,
        scope: &Scope<'_>,
        call: &str,
        command: SkillCommand,
    ) -> AppResult<Value> {
        self.call_inner(
            scope,
            "skills.run",
            call,
            command.invocation,
            Some(&command.execution),
        )
        .await
    }

    pub(super) async fn run_skill_background(
        mut self,
        scope: &Scope<'_>,
        job: &str,
        command: SkillCommand,
    ) -> AppResult<SkillBackgroundResult> {
        let Primitive::Run {
            command: invocation,
            timeout_ms,
            ..
        } = serde_json::from_value(command.invocation).map_err(|_| invalid())?
        else {
            return Err(invalid());
        };
        let run = tokio::select! {
            biased;
            _ = scope.cancellation.cancelled() => None,
            result = self.run(scope, invocation, true, true, timeout_ms, Some(&command.execution)) => Some(result),
        };
        let Some(run) = run else {
            self.close().await?;
            return Ok(SkillBackgroundResult {
                result: json!({"taskId":job,"status":"cancelled"}),
                changes: BTreeMap::new(),
            });
        };
        let run = run?;
        let success = run.exit_code == Some(0) && run.error.is_none();
        let mut changes = BTreeMap::new();
        if success {
            validate(&run.files)?;
            for name in self
                .files
                .keys()
                .chain(run.files.keys())
                .filter(|name| name.starts_with("/work/"))
                .collect::<BTreeSet<_>>()
            {
                let (before, after) = (self.files.get(name), run.files.get(name));
                if before != after {
                    changes.insert(name.clone(), (before.cloned(), after.cloned()));
                }
            }
        }
        let artifacts: Vec<_> = changes
            .iter()
            .filter_map(|(path, (_, after))| {
                after.as_ref().map(|data| {
                    decode(data).map(
                        |bytes| json!({"path":path,"bytes":bytes.len(),"sha256":digest(&bytes)}),
                    )
                })
            })
            .collect::<AppResult<_>>()?;
        let result = json!({"taskId":job,"status":if success {"completed"} else {"failed"},
            "skillId":command.execution.id,"revision":command.execution.revision, "cwd":command.execution.cwd,
            "exitCode":run.exit_code,"stdout":run.stdout,"stderr":run.stderr,"error":run.error,
            "outputFiles":run.output_files,"artifacts":artifacts});
        Ok(SkillBackgroundResult { result, changes })
    }

    pub(super) async fn sync_project_files(
        &mut self,
        scope: &Scope<'_>,
        call: &str,
        relative_paths: &[String],
    ) -> AppResult<()> {
        if !self.loaded || relative_paths.is_empty() {
            return Ok(());
        }
        let Some(project) = scope.project.cloned() else {
            return Ok(());
        };
        let key_id = format!("skill-sync-{}", digest(call.as_bytes()));
        let key = json!({"tool":"skills.sync","call":call});
        if let Some((data, false)) = scope
            .store
            .begin_operation(&key_id, "sandbox.change", &key)
            .await?
        {
            self.apply_skill_sync(&serde_json::from_str::<Record>(&data).map_err(|_| invalid())?);
            return Ok(());
        }
        let mut next = self.files.clone();
        let mut record = Record::default();
        for rel in relative_paths {
            let rel = rel.trim_start_matches('/');
            if rel.is_empty() || task_shell::validate_path(rel).is_err() {
                continue;
            }
            let vpath = format!("/project/{rel}");
            let rel_owned = rel.to_owned();
            let project_clone = project.clone();
            let bytes = projects::blocking(scope.slots.clone(), move || {
                project_clone.target_bytes("project", &rel_owned, u64::MAX)
            })
            .await?;
            match bytes {
                Some(data) => {
                    let encoded = STANDARD.encode(&data);
                    if self.files.get(&vpath) != Some(&encoded)
                        || self.catalog.contains_key(&vpath)
                    {
                        next.insert(vpath.clone(), encoded.clone());
                        if validate(&next).is_ok() {
                            record.delta.insert(vpath.clone(), Some(encoded));
                            record.published.insert(vpath.clone(), digest(&data));
                            record.catalog_delta.insert(vpath, None);
                        } else if let Some(prev) = self.files.get(&vpath) {
                            next.insert(vpath.clone(), prev.clone());
                            record.catalog_delta.insert(vpath, None);
                        } else {
                            next.remove(&vpath);
                            record.catalog_delta.insert(vpath, None);
                        }
                    }
                }
                None => {
                    if self.files.contains_key(&vpath) || self.catalog.contains_key(&vpath) {
                        next.remove(&vpath);
                        record.delta.insert(vpath.clone(), None);
                        record.catalog_delta.insert(vpath, None);
                    }
                }
            }
        }
        scope
            .store
            .finish_operation(
                &key_id,
                &serde_json::to_string(&record).map_err(|_| invalid())?,
                false,
            )
            .await?;
        self.apply_skill_sync(&record);
        Ok(())
    }

    // The installer already wrote these files outside the sandbox transaction.
    // Rebase only its actual changes so later edits to the same files still count.
    fn apply_skill_sync(&mut self, record: &Record) {
        self.apply(record);
        for (path, data) in &record.delta {
            self.origin_catalog.remove(path);
            if let Some(data) = data {
                self.origin_files.insert(path.clone(), data.clone());
            } else {
                self.origin_files.remove(path);
                self.baseline.remove(path);
            }
        }
    }

    pub(super) async fn collect_skill_background(
        &mut self,
        scope: &Scope<'_>,
        job: &str,
        output: SkillBackgroundResult,
    ) -> AppResult<Value> {
        self.initialize(scope).await?;
        let key_id = mutation_key(job);
        let key = json!({"tool":"skills.background","job":job});
        if let Some((data, _)) = scope
            .store
            .begin_operation(&key_id, "sandbox.change", &key)
            .await?
        {
            return Ok(serde_json::from_str::<Record>(&data)
                .map_err(|_| invalid())?
                .result);
        }
        let mut next = self.files.clone();
        let mut record = Record {
            result: output.result,
            ..Record::default()
        };
        for (path, (previous, current)) in output.changes {
            if next.get(&path) != previous.as_ref() {
                record.delta.clear();
                record.result["status"] = json!("failed");
                record.result["error"] = json!("ai.skill_background_conflict");
                break;
            }
            if let Some(content) = &current {
                next.insert(path.clone(), content.clone());
            } else {
                next.remove(&path);
            }
            record.delta.insert(path, current);
        }
        if validate(&next).is_err() {
            record.delta.clear();
            record.result["status"] = json!("failed");
            record.result["error"] = json!("ai.skill_background_output_limit");
        }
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

    pub(super) async fn skill_doctor(
        &mut self,
        scope: &Scope<'_>,
        requirements: &[(&str, &str)],
    ) -> AppResult<Value> {
        if requirements.is_empty() {
            return Ok(json!({"exitCode":0,"output":"未声明沙盒依赖"}));
        }
        scope.store.verify_owner(false).await?;
        let mut source = String::from("missing=0\n");
        for (kind, name) in requirements {
            if name.is_empty()
                || name.len() > 128
                || name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._@/-".contains(&b))
            {
                return Err(invalid());
            }
            let check = match *kind {
                "command" if !name.contains('/') => format!("command -v -- '{name}'"),
                "python" if !name.contains('/') && !name.contains('@') => format!(
                    "python3 -I -c 'import importlib.machinery as m, sys; sys.exit(m.PathFinder.find_spec(sys.argv[1], [\"/work/skill-env/python\", *sys.path]) is None)' '{name}'"
                ),
                "node" if !name.starts_with(['.', '/']) => {
                    format!("node --eval 'require.resolve(process.argv[1])' '{name}'")
                }
                _ => return Err(invalid()),
            };
            source.push_str(&format!(
                "if {check} >/dev/null 2>&1; then printf '%s\\n' 'available {kind}:{name}'; else printf '%s\\n' 'missing {kind}:{name}'; missing=1; fi\n"
            ));
        }
        source.push_str("exit \"$missing\"");
        self.initialize(scope).await?;
        let frame = json!({
            "native":true, "files":self.files, "layout":self.layout,
            "project":scope.project.is_some(), "external":scope.project.is_some_and(|p| p.has_additional()),
            "verify":true, "capture":false, "network":false, "skillProbe":true,
            "command":source, "timeoutMs":5000
        });
        let result: Run = self.shell.read_only(frame, scope.cancellation).await?;
        Ok(result.response(self.partial, self.listing_truncated))
    }

    async fn call_inner(
        &mut self,
        scope: &Scope<'_>,
        tool: &str,
        id: &str,
        args: Value,
        skill: Option<&SkillRun>,
    ) -> AppResult<Value> {
        let mut args = args;
        let query = if matches!(tool, "read_file" | "grep") && args["operation"] == "run" {
            args.as_object_mut()
                .and_then(|a| a.remove("readQuery"))
                .map(serde_json::from_value::<snapshot_query::Query>)
                .transpose()
                .map_err(|_| invalid())?
        } else {
            None
        };
        let mut op: Primitive = serde_json::from_value(args.clone()).map_err(|_| invalid())?;
        if let Primitive::Download { path } | Primitive::Upload { path, .. } = &mut op
            && path.starts_with("/outputs/")
        {
            *path = canonical_output(path).into_owned();
        }
        let writable = scope.project.is_none_or(|p| p.writable());
        let mutation = matches!(
            (&op, tool),
            (
                Primitive::Run {
                    command: Invocation::Shell(_),
                    ..
                },
                "execute"
            ) | (
                Primitive::Run {
                    command: Invocation::Script { .. },
                    ..
                },
                "run_script"
            ) | (
                Primitive::Run {
                    command: Invocation::Script { .. },
                    ..
                },
                "skills.run"
            ) | (Primitive::Upload { .. }, "write_file" | "edit_file")
                | (
                    Primitive::BeginEdit
                        | Primitive::RefreshEdit { .. }
                        | Primitive::VerifyEdit { .. },
                    "project_edit"
                )
        );
        if !(native(tool) || tool == "skills.run" && skill.is_some())
            || (!writable && mutation)
            || (tool == "project_edit" && scope.project.is_none())
        {
            return Err(invalid());
        }
        match op {
            Primitive::Download { ref path }
                if tool == "read_file"
                    && (path.starts_with("/inputs/images/") || path.starts_with("/upfiles/")) =>
            {
                let Some(image) = self
                    .shell
                    .originals
                    .iter()
                    .find(|item| item.virtual_path() == *path)
                else {
                    return Ok(json!({"error":"file_not_found"}));
                };
                scope.store.verify_owner(true).await?;
                let file = image.open().await?.into_std().await;
                let size = image.bytes;
                return projects::blocking(scope.slots.clone(), move || {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    if file.take(size).read_to_end(&mut bytes).ok() != Some(size as usize) {
                        return Err(invalid());
                    }
                    Ok(json!({"error":null,"data":STANDARD.encode(bytes)}))
                })
                .await;
            }
            Primitive::Download { ref path }
                if tool == "read_file" && path.starts_with("/screenshots/") =>
            {
                let digest = path
                    .strip_prefix("/screenshots/")
                    .and_then(|p| p.strip_suffix(".png"))
                    .unwrap_or("");
                return Ok(match scope.store.screenshot(digest).await? {
                    Some(data) => json!({"error":null,"data":data}),
                    None => json!({"error":"file_not_found"}),
                });
            }
            Primitive::ContextRead {
                path,
                offset,
                limit,
            } if tool == "read_file" => {
                return super::context_files::read(scope, &path, offset, limit).await;
            }
            Primitive::ContextGrep {
                path,
                pattern,
                glob,
                limit,
                cursor,
            } if tool == "grep" => {
                return super::context_files::grep(scope, &path, pattern, glob, limit, cursor).await;
            }
            Primitive::ContextRead { .. } | Primitive::ContextGrep { .. } => return Err(invalid()),
            _ => (),
        }
        self.initialize(scope).await?;
        // Only this fixed HTTPS GET is replayable. It runs with read-only project mounts;
        // its returned files and manifest are never applied to the sandbox or project.
        if tool == "execute"
            && let Primitive::Run {
                command: Invocation::Shell(text),
                timeout_ms,
                ..
            } = &op
            && let Some(super::agent_repair::Method::Link(url)) =
                super::agent_repair::Method::from_command(text)
        {
            scope.store.verify_owner(true).await?;
            let command = format!(
                "/usr/bin/curl -q -fsS --max-time 8 --write-out '\\n%{{http_code}}' -- '{url}'"
            );
            let mut run = self
                .run(
                    scope,
                    Invocation::Shell(command),
                    true,
                    true,
                    *timeout_ms,
                    None,
                )
                .await?;
            let http = run
                .stdout
                .rsplit_once('\n')
                .and_then(|(_, status)| status.parse::<u16>().ok());
            if http.is_some() {
                run.stdout
                    .truncate(run.stdout.rfind('\n').unwrap_or(run.stdout.len()));
            }
            if run.exit_code == Some(0) && !http.is_some_and(|s| (200..300).contains(&s)) {
                run.error = Some("ai.agent_http_probe_incomplete".into());
            }
            let mut result = run.response(self.partial, self.listing_truncated);
            result["retryableProbe"] = json!(
                run.error.is_none()
                    && run.stdout.is_empty()
                    && matches!(run.exit_code, Some(6 | 7 | 28 | 52 | 56))
            );
            result["receipt"] = json!({"stdout":run.stdout,"stderr":run.stderr,"exitCode":run.exit_code,"error":run.error,"httpStatus":http,"retryableProbe":result["retryableProbe"]});
            return Ok(result);
        }
        if let Primitive::DriveGlob {
            mut path,
            pattern,
            project_first,
        } = op
        {
            if tool != "glob" {
                return Err(invalid());
            }
            let mut state = Value::Null;
            if let Some(token) = path.strip_prefix("/mnt/.glob-page/") {
                let token = uuid::Uuid::parse_str(token).map_err(|_| invalid())?;
                let source = uuid::Uuid::parse_str(&scope.store.task).map_err(|_| invalid())?;
                let entry = scope.store.read_target(
                    source, format!("drive-glob-{token}"), 0, 1024, EvidenceTarget::End, None,
                ).await?;
                let snapshot: Value = serde_json::from_str(entry["text"].as_str().ok_or_else(invalid)?)
                    .map_err(|_| invalid())?;
                if snapshot["pattern"].as_str() != Some(pattern.as_str()) || !snapshot["state"].is_object() {
                    return Err(invalid());
                }
                path = snapshot["path"].as_str().ok_or_else(invalid)?.to_owned();
                state = snapshot["state"].clone();
            }
            if !(path == "/mnt" || drive_path(&path))
                || pattern.is_empty()
                || pattern.len() > 1024
                || pattern.contains(['\0', '\\', ':'])
                || pattern
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
            {
                return Err(invalid());
            }
            let name = pattern.strip_prefix("**/").unwrap_or(&pattern);
            let exact_name = !name.contains(['/', '*', '?', '[']);
            if project_first && exact_name {
                // The SDK shell search sees only the materialized project snapshot.
                // Include catalogued files as well before leaving the workspace.
                for root in ["/project/", "/external/", "/work/"] {
                    let matches: Vec<_> = self
                        .files
                        .keys()
                        .chain(self.catalog.keys())
                        .filter(|p| {
                            p.starts_with(root)
                                && p.rsplit('/')
                                    .next()
                                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
                        })
                        .take(129)
                        .collect();
                    if !matches.is_empty() {
                        return Ok(
                            json!({"paths":matches.iter().take(128).collect::<Vec<_>>(),"truncated":matches.len() > 128}),
                        );
                    }
                }
            }
            let indexed: Vec<String> = Vec::new();
            #[cfg(windows)]
            let indexed = if state.is_null() && path == "/mnt"
                && exact_name
                && super::projects::validate_leaf(name).is_ok()
            {
                let name = name.to_owned();
                projects::blocking(scope.slots.clone(), move || {
                    use crate::infrastructure::platform::windows::everything;
                    let mut paths = Vec::new();
                    if let Ok(found) =
                        everything::search(&format!("file: \"{name}\""), 0, 128, Default::default())
                    {
                        for item in found.results {
                            if !item.name.eq_ignore_ascii_case(&name) {
                                continue;
                            }
                            if let Some((drive, rest)) = item.display_path.split_once(":\\")
                                && drive.len() == 1
                                && drive.as_bytes()[0].is_ascii_alphabetic()
                            {
                                paths.push(format!(
                                    "/mnt/{}/{}",
                                    drive.to_ascii_lowercase(),
                                    rest.replace('\\', "/")
                                ));
                            }
                        }
                    }
                    Ok(paths)
                })
                .await?
            } else {
                indexed
            };
            let mut result: Value = self.shell.read_only(
                json!({"project":false,"capture":false,"files":{},"timeoutMs":5000,
                "driveGlob":{"path":path,"pattern":pattern,"indexed":indexed,"state":state}}),
                scope.cancellation,
            ).await?;
            if let Some(code) = result["error"].as_str() {
                return Err(AppErrorDto::new(
                    if code == "ai.drive_search_stale" { "ai.drive_search_stale" } else { "ai.drive_search_incomplete" },
                    if code == "ai.drive_search_stale" { "搜索期间目录已变化，请从原目录重新搜索" } else { "无法读取后续目录，请缩小搜索范围后重试" },
                ));
            }
            if let Some(map) = result.as_object_mut()
                && let Some(next) = map.remove("next").filter(Value::is_object)
            {
                let token = uuid::Uuid::new_v4();
                scope.store.storage(StorageRequest::PutEvidence {
                    call: format!("drive-glob-{token}"),
                    content: json!({"path":path,"pattern":pattern,"state":next}).to_string(),
                }).await?;
                map.insert("nextPath".into(), json!(format!("/mnt/.glob-page/{token}")));
            }
            return Ok(result);
        }
        if let Primitive::Download { path } = op {
            if tool == "read_file" && drive_path(&path) {
                let result: Value = self
                    .shell
                    .read_only(
                        json!({"project":false,"capture":false,
                    "files":{},"timeoutMs":5000,"download":path}),
                        scope.cancellation,
                    )
                    .await?;
                if result["error"] == "too_large" {
                    return Err(AppErrorDto::new(
                        "ai.task_file_content_limit",
                        "二进制文件超过单次 2 MiB 读取上限，可通过 execute 分段读取",
                    ));
                }
                return Ok(result);
            }
            if self.catalog.contains_key(&path) {
                return Err(AppErrorDto::new(
                    "ai.task_file_content_limit",
                    "本文件已列入项目清单，内容超过沙盒读取预算，可按清单移动或复制",
                ));
            }
            path_scope(&path)?;
            return Ok(match self.files.get(&path) {
                Some(data) => json!({"error":null,"data":data}),
                None => json!({"error":"file_not_found"}),
            });
        }
        if !mutation {
            if let Primitive::Run {
                command,
                timeout_ms: None,
                _command_class: None,
                _retry_of: None,
            } = op
                && matches!(command, Invocation::Shell(_))
                && matches!(tool, "ls" | "read_file" | "glob" | "grep")
            {
                if let Some(query) = query
                    && let Some(result) = self.snapshot_query(scope, tool, query).await?
                {
                    return Ok(result);
                }
                let run = self.run(scope, command, true, false, None, None).await?;
                return Ok(run.response(self.partial, self.listing_truncated));
            }
            return Err(invalid());
        }
        let mut key = mutation_intent(tool, &args);
        if let Some(run) = skill {
            key["skill"] = json!([
                run.id,
                run.revision,
                run.content_hash,
                run.cwd,
                digest(json!(run.env).to_string().as_bytes())
            ]);
        }
        // A model call can perform an SDK download before its single mutating primitive.
        // Hash the model ID into a disjoint host-owned key, also bounding its length.
        let key_id = mutation_key(id);
        #[cfg(windows)]
        if let Some(intent) = scope.store.pending_writeback(&key_id, &key).await? {
            let mut record: Record = serde_json::from_value(intent).map_err(|_| invalid())?;
            let token = scope.cancellation.child_token();
            let _guard = token.clone().drop_guard();
            let budget = WritebackBudget::new(token);
            if let Err(error) = Self::check_readback(scope, &record, budget.clone()).await {
                // A staged, validated batch can survive a crash before NTFS commit.
                // Reconcile the entire original baseline before publishing its saved bytes.
                if error.code != "ai.task_writeback_conflict"
                    || record.staging != Some(false)
                    || record.effects.is_empty()
                {
                    return Err(error);
                }
                let before = record
                    .effects
                    .iter()
                    .map(|c| (c.path.clone(), c.before.clone()))
                    .collect();
                Self::check_entries(scope, before, BTreeMap::new(), budget.clone()).await?;
                let mut changes = record.effects.clone();
                for change in &mut changes {
                    if let Some(Entry::File(hash)) = &change.after
                        && change.moved_from.is_none()
                        && change.copied_from.is_none()
                    {
                        let data = record
                            .delta
                            .get(&change.path)
                            .and_then(Option::as_ref)
                            .or_else(|| self.files.get(&change.path))
                            .ok_or_else(invalid)?;
                        change.bytes = decode(data)?;
                        if digest(&change.bytes) != *hash {
                            return Err(invalid());
                        }
                    }
                }
                let project = scope.project.ok_or_else(invalid)?;
                record.parents = project
                    .publication(&budget)
                    .await?
                    .commit(
                        scope.slots.clone(),
                        changes,
                        record.parents.clone(),
                        budget.clone(),
                    )
                    .await?;
                Self::check_readback(scope, &record, budget).await?;
            }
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
        let operation = self.change(scope, op, &key_id, skill).await;
        match operation {
            Ok(record) => {
                let record = work_blocks::finish(scope, &key_id, record).await?;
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

    #[cfg(windows)]
    pub(super) async fn prepare_background_edit(
        scope: &Scope<'_>,
        command: &str,
        verify: &str,
        timeout_ms: u64,
    ) -> AppResult<Value> {
        if !task_shell::writeback_qualified() {
            return Err(background_writeback_unavailable());
        }
        let project = scope.project.filter(|project| project.writable_mount("project"))
            .ok_or_else(invalid)?.clone();
        let snapshot = projects::blocking(scope.slots.clone(), move || project.sandbox_snapshot()).await?;
        let baseline = project_tree(&snapshot.files, &snapshot.layout)?;
        let mut shell = TaskShell::default();
        let started = tokio::time::Instant::now();
        let external = snapshot.files.keys().any(|path| path.starts_with("/external/"))
            || snapshot.layout.keys().any(|path| path.starts_with("/external/"));
        let prepare = async {
            let stage: Run = shell.exchange_at(json!({
                "command":command, "project":true, "projectWritable":true,
                "external":external, "externalWritable":false, "capture":true, "network":false,
                "native":true, "hostDrives":false, "timeoutMs":timeout_ms, "files":snapshot.files,
                "layout":snapshot.layout, "catalog":snapshot.catalog,
            }), scope.cancellation, Some(scope.store)).await?;
            if stage.exit_code != Some(0) || stage.error.is_some() {
                return Err(AppErrorDto::new("ai.agent_background_edit_failed", "候选命令失败，未发布项目文件"));
            }
            if !stage.operations.is_empty() {
                return Err(catalog_error());
            }
            validate(&stage.files)?;
            let after = project_tree(&stage.files, &stage.layout)?;
            let effects = task_writeback::differences(&baseline, &after, &BTreeMap::new());
            if effects.iter().any(|change| !change.path.starts_with("/project/")
                || snapshot.catalog.contains_key(&change.path))
            {
                return Err(invalid());
            }
            let remaining = timeout_ms.saturating_sub(started.elapsed().as_millis() as u64);
            if remaining == 0 {
                return Err(AppErrorDto::new("ai.agent_timeout", "候选验证前已达到命令期限"));
            }
            let verification: Run = shell.exchange_at(json!({
                "command":verify, "project":true, "projectWritable":false,
                "external":external, "externalWritable":false, "capture":false, "network":false,
                "verify":true, "hostDrives":false, "timeoutMs":remaining,
                "files":stage.files, "layout":stage.layout, "catalog":snapshot.catalog,
            }), scope.cancellation, Some(scope.store)).await?;
            if verification.exit_code != Some(0) || verification.error.is_some() {
                return Err(AppErrorDto::new("ai.agent_background_edit_failed", "候选验证失败，未发布项目文件"));
            }
            let delta = effects.iter().filter_map(|change| match (&change.before, &change.after) {
                (_, Some(Entry::File(_))) => Some((change.path.clone(), stage.files.get(&change.path).cloned())),
                (Some(Entry::File(_)), _) => Some((change.path.clone(), None)),
                _ => None,
            }).collect();
            Ok(json!(Record {
                staging: Some(false),
                result: json!({"receipt":{"status":"written_and_verified","exitCode":0,"error":null,
                    "operations":effects.iter().map(Change::audit).collect::<Vec<_>>()}}),
                effects,
                delta,
                layout: Some(stage.layout),
                ..Default::default()
            }))
        };
        let result = tokio::select! {
            biased;
            _ = scope.cancellation.cancelled() => Err(AppErrorDto::new("ai.cancelled", "候选命令已取消")),
            result = prepare => result,
        };
        shell.close().await?;
        result
    }

    #[cfg(windows)]
    pub(super) async fn publish_background_edit(
        &mut self,
        scope: &Scope<'_>,
        handle: &str,
        candidate: Value,
    ) -> AppResult<Value> {
        self.initialize(scope).await?;
        if self.staging || !self.pending_merges.is_empty() {
            return Err(AppErrorDto::new("ai.task_writeback_conflict", "前台仍有候选文件，后台候选未发布"));
        }
        let project = scope.project.filter(|project| project.writable_mount("project")).ok_or_else(invalid)?;
        let key = json!(["verified-background-edit", handle]);
        let id = mutation_key(handle);
        let token = scope.cancellation.child_token();
        let _guard = token.clone().drop_guard();
        let budget = WritebackBudget::new(token);
        let pending = scope.store.pending_writeback(&id, &key).await?;
        let mut record: Record = serde_json::from_value(pending.clone().unwrap_or(candidate)).map_err(|_| invalid())?;
        if pending.is_none() {
            if let Some((saved, failed)) = scope.store.begin_operation(&id, "sandbox.change", &key).await? {
                if failed {
                    return Err(AppErrorDto::new("ai.task_shell_failed", saved));
                }
                return Ok(serde_json::from_str::<Record>(&saved).map_err(|_| invalid())?.result);
            }
            let paths = record.effects.iter().map(|change| change.path.clone()).collect();
            self.resolve_parents(scope, &mut record, paths).await?;
            let mut layout = self.layout.clone();
            let candidate_layout = record.layout.take().unwrap_or_default();
            for change in &record.effects {
                if let Some(mode) = candidate_layout.get(&change.path) {
                    layout.insert(change.path.clone(), *mode);
                } else {
                    layout.remove(&change.path);
                }
            }
            record.layout = Some(layout);
        }
        let publication = project.publication(&budget).await?;
        if pending.is_none() {
            publication.reconcile(&mut record.effects, &mut record.parents);
            record.result["receipt"]["operations"] =
                json!(record.effects.iter().map(Change::audit).collect::<Vec<_>>());
            scope.store.prepare_writeback(&id, &json!(record)).await?;
        }
        let needs_commit = if pending.is_some() {
            match Self::check_readback(scope, &record, budget.clone()).await {
                Ok(()) => false,
                Err(error) if error.code == "ai.task_writeback_conflict" => {
                    let previous = record.effects.iter().map(|change| (change.path.clone(), change.before.clone())).collect();
                    Self::check_entries(scope, previous, BTreeMap::new(), budget.clone()).await?;
                    true
                }
                Err(error) => return Err(error),
            }
        } else {
            true
        };
        if needs_commit {
            let mut changes = record.effects.clone();
            for change in &mut changes {
                if let Some(Entry::File(hash)) = &change.after {
                    change.bytes = decode(record.delta.get(&change.path).and_then(Option::as_ref).ok_or_else(invalid)?)?;
                    if digest(&change.bytes) != *hash {
                        return Err(invalid());
                    }
                }
            }
            if !changes.is_empty() {
                record.parents = publication
                    .commit(
                        scope.slots.clone(),
                        changes,
                        record.parents.clone(),
                        budget.clone(),
                    )
                    .await?;
            }
            Self::check_readback(scope, &record, budget).await?;
        }
        scope.store.finish_operation(&id, &serde_json::to_string(&record).map_err(|_| invalid())?, false).await?;
        self.apply(&record);
        Ok(record.result)
    }

    async fn run(
        &mut self,
        scope: &Scope<'_>,
        command: Invocation,
        verify: bool,
        is_execute: bool,
        requested_timeout_ms: Option<u64>,
        skill: Option<&SkillRun>,
    ) -> AppResult<Run> {
        match &command {
            Invocation::Shell(text)
                if text.trim().is_empty()
                    || text.contains('\0')
                    || text.len() > MAX_COMMAND_BYTES =>
            {
                return Err(invalid());
            }
            Invocation::Script {
                file_path, args, ..
            } => {
                if let Some(skill) = skill {
                    let relative = file_path
                        .strip_prefix(&skill.directory)
                        .and_then(|name| name.strip_prefix('/'))
                        .ok_or_else(invalid)?;
                    if !skill.files.contains_key(relative) {
                        return Err(invalid());
                    }
                } else {
                    path_scope(&canonical_output(file_path))?;
                }
                if args.len() > 64
                    || args.iter().any(|s| s.contains('\0'))
                    || args.iter().map(String::len).sum::<usize>() > MAX_COMMAND_BYTES
                {
                    return Err(invalid());
                }
            }
            _ => {}
        }
        let (project_ms, scratch_ms) = self.command_timeouts.unwrap_or((360_000, 30_000));
        let default_timeout_ms = if !is_execute {
            5_000
        } else if scope.project.is_some() {
            project_ms
        } else {
            scratch_ms
        };
        let timeout_ms = command_timeout(requested_timeout_ms, default_timeout_ms)?;
        let catalog = self
            .catalog
            .iter()
            .map(|(path, file)| (path, file.bytes))
            .collect::<BTreeMap<_, _>>();
        let mut frame = json!({"native":true,"catalog":catalog,"files":self.files,"layout":self.layout,"project":scope.project.is_some(),"external":scope.project.is_some_and(|p| p.has_additional()),
            "projectWritable":scope.project.is_some_and(|p| p.writable_mount("project")),
            "externalWritable":scope.project.is_some_and(|p| p.writable_mount("external")),"verify":verify,
            "capture":is_execute,"network":is_execute,"command":command,
            "writableDrives":self.writable_drives && is_execute && !verify,
            "timeoutMs":timeout_ms});
        if let Some(skill) = skill {
            frame["skill"] = json!(skill);
        }
        if is_execute {
            tokio::select! {
                biased;
                _ = scope.cancellation.cancelled() => {
                    self.shell.close().await?;
                    Err(AppErrorDto::new("ai.cancelled", "命令已中断"))
                }
                reply = self.shell.exchange_at(frame, scope.cancellation, Some(scope.store)) => reply,
            }
        } else {
            self.shell.read_only(frame, scope.cancellation).await
        }
    }
    // Reading a conflict must not implicitly authorize replacement. A separate
    // acknowledgement binds the merged candidate to the exact version reviewed.
    async fn refresh_edit(
        &self,
        scope: &Scope<'_>,
        path: String,
        version: Option<String>,
    ) -> AppResult<Record> {
        let (mount, name) = path_scope(&path)?;
        let project = scope.project.ok_or_else(invalid)?.clone();
        if !self.staging
            || mount == "work"
            || !project.writable_mount(mount)
            || !self.files.contains_key(&path)
        {
            return Err(invalid());
        }
        let mount = mount.to_owned();
        let name = name.to_owned();
        let bytes = projects::blocking(scope.slots.clone(), move || {
            project.target_bytes(&mount, &name, u64::MAX)
        })
        .await?;
        let current = bytes.as_deref().map(digest);
        let actual = current.clone().unwrap_or_else(|| "missing".into());
        let mut record = Record::default();
        if let Some(expected) = version {
            let copy_changed = bytes.as_ref().is_some_and(|data| {
                self.files.get(&format!("/work/current-{actual}")) != Some(&STANDARD.encode(data))
            });
            if expected != actual
                || self.pending_merges.get(&path) != Some(&expected)
                || copy_changed
            {
                return Err(AppErrorDto::new(
                    "ai.task_writeback_conflict",
                    format!("写回冲突 {path}：预期 {expected}，实际 {actual}，请重新 refresh"),
                ));
            }
            record.result = json!({"status":"merged","path":path,"version":actual});
            record.refresh = Some(FileReview {
                path,
                version: actual,
                resolved: true,
            });
        } else {
            if self.baseline.get(&path) == current.map(Entry::File).as_ref()
                && !self.pending_merges.contains_key(&path)
            {
                return Err(AppErrorDto::new(
                    "ai.task_no_conflict",
                    format!("{path} 与原基线一致，无需重新合并"),
                ));
            }
            let mut copy = None;
            if let Some(data) = bytes {
                let dest = format!("/work/current-{actual}");
                let encoded = STANDARD.encode(data);
                if self.files.get(&dest).is_some_and(|v| v != &encoded) {
                    return Err(invalid());
                }
                let mut view = self.files.clone();
                view.insert(dest.clone(), encoded.clone());
                validate(&view)?;
                record.delta.insert(dest.clone(), Some(encoded));
                copy = Some(dest);
            }
            record.result =
                json!({"status":"merge_required","path":path,"version":actual,"current":copy});
            record.refresh = Some(FileReview {
                path,
                version: actual,
                resolved: false,
            });
        }
        Ok(record)
    }

    async fn change(
        &mut self,
        scope: &Scope<'_>,
        op: Primitive,
        id: &str,
        skill: Option<&SkillRun>,
    ) -> AppResult<Record> {
        let mut record = Record::default();
        let mut execution_receipt = None;
        let mut file_action = None;
        #[cfg(windows)]
        let mut staged_path = None;
        #[cfg(windows)]
        let token = scope.cancellation.child_token();
        #[cfg(windows)]
        let _guard = token.clone().drop_guard();
        #[cfg(windows)]
        let mut writeback_budget = None;
        if matches!(op, Primitive::BeginEdit) {
            record.staging = Some(true);
            record.result = json!({"receipt":{"status":"staging","exitCode":0,"error":null}});
            return Ok(record);
        }
        if let Primitive::RefreshEdit { path, version } = op {
            return self.refresh_edit(scope, path, version).await;
        }
        let explicit_verify = matches!(op, Primitive::VerifyEdit { .. });
        if explicit_verify && let Some(path) = self.pending_merges.keys().next() {
            return Err(AppErrorDto::new(
                "ai.task_writeback_conflict",
                format!("请先合并并确认冲突文件 {path}，其他候选已保留"),
            ));
        }
        let op = if let Primitive::VerifyEdit { command } = op {
            if !self.staging {
                return Err(invalid());
            }
            Primitive::Run {
                command: Invocation::Shell(command),
                timeout_ms: None,
                _command_class: None,
                _retry_of: None,
            }
        } else {
            op
        };
        let next = match op {
            Primitive::Upload { path, data } => {
                if self.catalog.contains_key(&path) {
                    return Err(catalog_error());
                }
                let (root, _) = path_scope(&path)?;
                if self.layout.contains_key(&path) && !self.files.contains_key(&path) {
                    return Err(invalid());
                }
                if root != "work" && !scope.project.is_some_and(|p| p.writable_mount(root)) {
                    return Err(invalid());
                }
                let mut next = self.files.clone();
                file_action = Some(if next.contains_key(&path) {
                    "modify"
                } else {
                    "create"
                });
                let staged = root != "work" && (self.staging || self.team_project);
                #[cfg(windows)]
                if staged {
                    staged_path = Some(path.clone());
                }
                next.insert(path.clone(), data);
                record.result = json!({"error":null});
                if staged && (self.staging || next != self.files) {
                    record.staging = Some(true);
                    record.result["output"] =
                        json!("Candidate saved. Use project_edit verify to publish.");
                }
                // An upload commits exactly this path and missing ancestors. Older
                // task journals can also contain unrelated, still-staged changes.
                if root != "work" && !staged {
                    let after = project_tree(&next, &self.layout)?;
                    for (name, entry) in after {
                        if name == path
                            || (!self.baseline.contains_key(&name)
                                && std::path::Path::new(&path).starts_with(&name))
                        {
                            record.effects.push(Change {
                                before: self.baseline.get(&name).cloned(),
                                after: Some(entry),
                                path: name,
                                moved_from: None,
                                copied_from: None,
                                bytes: Vec::new(),
                            });
                        }
                    }
                }
                next
            }
            Primitive::Run {
                command,
                timeout_ms,
                ..
            } => {
                let verifying = explicit_verify
                    || (!self.staging && project_tree(&self.files, &self.layout)? != self.baseline);
                if (self.staging || verifying) && self.partial {
                    // Hydrate only named, catalogued inputs into the same bounded
                    // task snapshot. The shell still sees read-only candidates.
                    let files: Vec<_> = self
                        .catalog
                        .keys()
                        .filter(|path| command.names_file(path))
                        .cloned()
                        .collect();
                    for path in files {
                        self.materialize(scope, &path).await?;
                        if self.catalog.contains_key(&path) {
                            return Err(AppErrorDto::new(
                                "ai.task_writeback_conflict",
                                format!("验证所需文件已变更或不可读取：{path}"),
                            ));
                        }
                    }
                }
                let mut attempt = None;
                if verifying {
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
                    attempt = Some(scope.store.operation_count("sandbox.verify").await?);
                    scope
                        .store
                        .finish_operation(&count_id, "null", false)
                        .await?;
                }
                let skill_script_path = match (&command, skill) {
                    (Invocation::Script { file_path, .. }, Some(_)) => Some(file_path.clone()),
                    _ => None,
                };
                let run = self
                    .run(
                        scope,
                        command,
                        verifying || self.staging,
                        true,
                        timeout_ms,
                        skill,
                    )
                    .await?;
                record.result = run.response(self.partial, self.listing_truncated);
                let mut logs = json!({"partial":self.partial,"listingTruncated":self.listing_truncated,"catalogFiles":self.catalog.len(),"sandboxMoves":run.moves,"stdout":run.stdout,"stderr":run.stderr,"exitCode":run.exit_code,"error":run.error,"storageKind":run.storage_kind,"artifacts":[]});
                if let Some(detail) = &run.artifact_failure {
                    logs["artifactFailure"] = json!(detail);
                }
                if let Some(skill) = skill {
                    logs["skillId"] = json!(skill.id);
                    logs["scriptPath"] = json!(skill_script_path);
                    logs["revision"] = json!(skill.revision);
                    logs["cwd"] = json!(skill.cwd);
                    logs["taskId"] = json!(scope.store.task);
                    logs["outputFiles"] = json!(&run.output_files);
                }
                if let Some(n) = attempt {
                    logs["verificationAttempt"] = json!(n);
                    logs["remainingAttempts"] = json!(4 - n);
                    record.result["output"] = json!(format!(
                        "{}\n[Project verification {n}/4; {} remaining]",
                        record.result["output"].as_str().unwrap_or_default(),
                        4 - n
                    ));
                }
                if run.error.is_some() || run.exit_code != Some(0) {
                    record.result["receipt"] = logs;
                    return Ok(record);
                }
                execution_receipt = Some(logs);
                validate(&run.files)?;
                // Validate newly produced archives before any workspace delta or NTFS commit.
                // The existing snapshot budget bounds both the candidate count and compressed bytes.
                let archives: Vec<_> = run
                    .files
                    .iter()
                    .filter(|(path, data)| {
                        path.to_ascii_lowercase().ends_with(".zip")
                            && self.files.get(*path) != Some(data)
                    })
                    .map(|(_, data)| data.clone())
                    .collect();
                if !archives.is_empty() {
                    projects::blocking(scope.slots.clone(), move || {
                        for archive in archives {
                            let data = decode(&archive)?;
                            zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| {
                                AppErrorDto::new(
                                    "ai.agent_artifact_invalid",
                                    "命令输出的 ZIP 目录损坏，已保留原文件",
                                )
                            })?;
                        }
                        Ok(())
                    })
                    .await?;
                }
                let after = project_tree(&run.files, &run.layout)?;
                if self.staging && !run.operations.is_empty() {
                    return Err(AppErrorDto::new(
                        "ai.task_verification_read_only",
                        "候选编辑期间不支持清单操作",
                    ));
                }
                if explicit_verify {
                    record.staging = Some(false);
                }
                if !self.staging || explicit_verify {
                    record.effects =
                        task_writeback::differences(&self.baseline, &after, &run.moves);
                }
                if record
                    .effects
                    .iter()
                    .any(|c| self.catalog.contains_key(&c.path))
                {
                    return Err(catalog_error());
                }
                let team_candidate = self.team_project
                    && !explicit_verify
                    && !record.effects.is_empty()
                    && run.operations.is_empty();
                let defer_publication = team_candidate
                    || ((!record.effects.is_empty() || !run.operations.is_empty())
                        && self
                            .yielding_command
                            .as_ref()
                            .is_some_and(|gate| gate.defer_writeback()));
                if defer_publication && !run.operations.is_empty() {
                    return Err(AppErrorDto::new(
                        "ai.task_verification_read_only",
                        "后台候选不支持清单操作",
                    ));
                }
                #[cfg(windows)]
                let budget = writeback_budget.insert(WritebackBudget::new(token.clone()));
                #[cfg(windows)]
                if !run.operations.is_empty() {
                    if verifying {
                        return Err(AppErrorDto::new(
                            "ai.task_verification_read_only",
                            "当前调用正在验证待写回内容，请在验证成功后的独立命令中执行清单操作",
                        ));
                    }
                    self.plan_catalog(scope, &mut record, &after, run.operations, budget.clone())
                        .await?;
                }
                for change in &record.effects {
                    let (root, _) = path_scope(&change.path)?;
                    if !scope.project.is_some_and(|p| p.writable_mount(root)) {
                        return Err(AppErrorDto::new(
                            "ai.project_read_only",
                            "当前目录配置为只读",
                        ));
                    }
                }
                if defer_publication {
                    record.effects.clear();
                    record.staging = Some(true);
                    record.result["output"] = json!(format!(
                        "{}\nProject changes are staged. Verify them through the project changes tool before publication.",
                        record.result["output"].as_str().unwrap_or_default()
                    ));
                    if let Some(receipt) = &mut execution_receipt {
                        receipt["status"] = json!("staging");
                    }
                }
                #[cfg(not(windows))]
                if !run.operations.is_empty() {
                    return Err(AppErrorDto::new(
                        "ai.task_writeback_unavailable",
                        "项目写回需要本地 NTFS 事务",
                    ));
                }
                let mut layout = run.layout;
                for change in &record.effects {
                    if change.after == Some(Entry::Directory) {
                        layout.entry(change.path.clone()).or_insert(0o755);
                    }
                }
                record.layout = Some(layout);
                run.files
            }
            _ => return Err(invalid()),
        };
        validate(&next)?;
        #[cfg(windows)]
        {
            let paths = record
                .effects
                .iter()
                .map(|c| c.path.clone())
                .chain(staged_path)
                .collect();
            self.resolve_parents(scope, &mut record, paths).await?;
        }
        if !record.effects.is_empty() {
            if !task_shell::writeback_qualified() {
                return Err(AppErrorDto::new(
                    "ai.task_writeback_unavailable",
                    "此构建未放行项目写回",
                ));
            }
            #[cfg(not(windows))]
            return Err(AppErrorDto::new(
                "ai.task_writeback_unavailable",
                "项目写回需要本地 NTFS 事务",
            ));
        }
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
        if let Some(action) = file_action {
            ui["fileAction"] = json!(action);
        }
        if let Some(mut logs) = execution_receipt {
            logs["artifacts"] = ui["artifacts"].take();
            ui = logs;
        }
        if record.staging == Some(true) {
            ui["status"] = json!("staging");
        }
        if !record.delta.is_empty() || !record.catalog_delta.is_empty() {
            let original = self.origin_files.clone();
            let current = next.clone();
            let original_catalog = self.origin_catalog.clone();
            let mut catalog = self.catalog.clone();
            for (path, file) in &record.catalog_delta {
                if let Some(file) = file {
                    catalog.insert(path.clone(), file.clone());
                } else {
                    catalog.remove(path);
                }
            }
            let summary = projects::blocking(scope.slots.clone(), move || {
                change_summary(&original, &current, &original_catalog, &catalog)
            })
            .await?;
            ui["changeSummary"] = json!(summary);
        }
        #[cfg(windows)]
        if !record.effects.is_empty() {
            let project = scope.project.ok_or_else(invalid)?.clone();
            let budget = writeback_budget.unwrap_or_else(|| WritebackBudget::new(token));
            let publication = project.publication(&budget).await?;
            publication.reconcile(&mut record.effects, &mut record.parents);
            let mut changes = record.effects.clone();
            for change in &mut changes {
                if matches!(change.after, Some(Entry::File(_)))
                    && change.moved_from.is_none()
                    && change.copied_from.is_none()
                {
                    change.bytes = decode(next.get(&change.path).ok_or_else(invalid)?)?;
                }
            }
            let moved: BTreeSet<_> = changes
                .iter()
                .filter_map(|c| c.moved_from.as_ref())
                .collect();
            ui["operations"] = json!(
                changes
                    .iter()
                    .filter(|c| !moved.contains(&c.path))
                    .map(Change::audit)
                    .collect::<Vec<_>>()
            );
            ui["status"] = json!("written_and_verified");
            if explicit_verify && self.team_project {
                ui["projectBasis"] = json!(project_basis(&next)?);
            }
            ui["readback"] = json!(
                changes
                    .iter()
                    .filter_map(|c| match &c.after {
                        Some(Entry::File(hash)) => Some((&c.path, hash)),
                        _ => None,
                    })
                    .collect::<BTreeMap<_, _>>()
            );
            record.result["output"] = json!(format!(
                "{}\nVerified project writeback: {}",
                record.result["output"].as_str().unwrap_or(""),
                ui["operations"]
            ));
            record.result["receipt"] = ui;
            scope.store.prepare_writeback(id, &json!(record)).await?;
            match publication
                .commit(
                    scope.slots.clone(),
                    changes,
                    record.parents.clone(),
                    budget.clone(),
                )
                .await
            {
                Ok(parents) => record.parents = parents,
                // Keep the intent for digest reconciliation if WSL rollback was incomplete.
                Err(error) if error.code == "ai.task_writeback_incomplete" => return Err(error),
                Err(error) => {
                    scope
                        .store
                        .finish_operation(id, &error.message, true)
                        .await?;
                    return Err(error);
                }
            }
            Self::check_readback(scope, &record, budget).await?;
            return Ok(record);
        }
        record.result["receipt"] = ui;
        Ok(record)
    }
    #[cfg(windows)]
    async fn plan_catalog(
        &self,
        scope: &Scope<'_>,
        record: &mut Record,
        after: &Tree,
        operations: Vec<CatalogOperation>,
        budget: WritebackBudget,
    ) -> AppResult<()> {
        let project = scope.project.ok_or_else(catalog_error)?.clone();
        let mut destinations: BTreeSet<_> = after
            .keys()
            .chain(self.catalog.keys())
            .chain(record.effects.iter().map(|c| &c.path))
            .map(|p| p.to_lowercase())
            .collect();
        let mut consumed = BTreeSet::new();
        let mut parents = BTreeSet::new();
        let mut jobs = Vec::new();
        for op in operations {
            let (source, target, copy) = match op {
                CatalogOperation::Move { from, path } => (from, Some(path), false),
                CatalogOperation::Copy { from, path } => (from, Some(path), true),
                CatalogOperation::Delete { path } => (path, None, false),
            };
            let (mount, _) = path_scope(&source)?;
            if !project.writable_mount(mount) || !consumed.insert(source.clone()) {
                return Err(catalog_error());
            }
            let file = self.catalog.get(&source).ok_or_else(catalog_error)?.clone();
            if let Some(target) = &target {
                let (to, _) = path_scope(target)?;
                if !project.writable_mount(to) || !destinations.insert(target.to_lowercase()) {
                    return Err(catalog_error());
                }
                let mut path = target.as_str();
                while let Some((parent, _)) = path.rsplit_once('/') {
                    if parent.matches('/').count() < 2 {
                        break;
                    }
                    if matches!(after.get(parent), Some(Entry::File(_)))
                        || self.catalog.contains_key(parent)
                    {
                        return Err(catalog_error());
                    }
                    if !after.contains_key(parent) {
                        parents.insert(parent.to_owned());
                    }
                    path = parent;
                }
            }
            jobs.push((source, target, copy, file));
        }
        let (mut effects, delta) = projects::blocking(scope.slots.clone(), move || {
            let mut effects = Vec::new();
            let mut delta = BTreeMap::new();
            for path in parents {
                let (mount, leaf) = path_scope(&path)?;
                budget.check()?;
                match project.readback_entry(mount, leaf, false, &budget)? {
                    None => effects.push(Change {
                        path,
                        before: None,
                        after: Some(Entry::Directory),
                        moved_from: None,
                        copied_from: None,
                        bytes: vec![],
                    }),
                    Some(Entry::Directory) => (),
                    _ => return Err(catalog_error()),
                }
            }
            for (source, target, copy, file) in jobs {
                let (mount, name) = path_scope(&source)?;
                let hash = project.catalog_digest(mount, name, &file, &budget)?;
                let entry = Entry::File(hash.clone());
                if !copy {
                    effects.push(Change {
                        path: source.clone(),
                        before: Some(entry.clone()),
                        after: None,
                        moved_from: None,
                        copied_from: None,
                        bytes: vec![],
                    });
                    delta.insert(source.clone(), None);
                }
                if let Some(path) = target {
                    delta.insert(
                        path.clone(),
                        Some(DeferredFile {
                            bytes: file.bytes,
                            version: hash,
                        }),
                    );
                    effects.push(Change {
                        path,
                        before: None,
                        after: Some(entry),
                        moved_from: (!copy).then(|| source.clone()),
                        copied_from: copy.then_some(source),
                        bytes: vec![],
                    });
                }
            }
            Ok((effects, delta))
        })
        .await?;
        record.effects.append(&mut effects);
        record.effects.sort_by(|a, b| a.path.cmp(&b.path));
        record.catalog_delta = delta;
        Ok(())
    }

    #[cfg(windows)]
    async fn check_readback(
        scope: &Scope<'_>,
        record: &Record,
        budget: WritebackBudget,
    ) -> AppResult<()> {
        let mut expected: BTreeMap<_, _> = record
            .published
            .iter()
            .map(|(p, hash)| (p.clone(), Some(Entry::File(hash.clone()))))
            .collect();
        expected.extend(
            record
                .effects
                .iter()
                .map(|c| (c.path.clone(), c.after.clone())),
        );
        let parents = record
            .parents
            .iter()
            .filter_map(|(path, id)| {
                if matches!(expected.get(path), Some(None | Some(Entry::File(_)))) {
                    return None;
                }
                id.as_ref().map(|id| (path.clone(), id.clone()))
            })
            .collect();
        Self::check_entries(scope, expected, parents, budget).await
    }

    #[cfg(windows)]
    async fn check_entries(
        scope: &Scope<'_>,
        expected: BTreeMap<String, Option<Entry>>,
        parents: BTreeMap<String, String>,
        budget: WritebackBudget,
    ) -> AppResult<()> {
        let project = scope.project.ok_or_else(invalid)?.clone();
        let mut names = BTreeSet::new();
        let aliases: BTreeSet<_> = expected
            .keys()
            .filter_map(|p| {
                let folded = p.to_lowercase();
                (!names.insert(folded.clone())).then_some(folded)
            })
            .collect();
        projects::blocking(scope.slots.clone(), move || {
            for (path, entry) in &expected {
                let (mount, name) = path_scope(path)?;
                budget.check()?;
                if project.readback_entry(
                    mount,
                    name,
                    aliases.contains(&path.to_lowercase()),
                    &budget,
                )? != *entry
                {
                    return Err(AppErrorDto::new(
                        "ai.task_writeback_conflict",
                        format!("项目目标与操作清单不一致：{path}"),
                    ));
                }
            }
            for (path, id) in parents {
                budget.check()?;
                if project.parent_identity(&path)? != Some(id) {
                    return Err(AppErrorDto::new(
                        "ai.task_writeback_conflict",
                        format!("写回冲突 {path}：读回时父目录身份已变化"),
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

#[derive(Serialize, Deserialize)]
struct CaptureFailure {
    stage: String,
    kind: String,
    path: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    artifact_failure: Option<CaptureFailure>,
    #[serde(default)]
    log_truncated: bool,
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    timeout_ms: Option<u64>,
    error: Option<String>,
    storage_kind: Option<String>,
    #[serde(default)]
    not_started: bool,
    #[serde(default)]
    files: Files,
    #[serde(default)]
    layout: Layout,
    #[serde(default)]
    moves: BTreeMap<String, String>,
    #[serde(default)]
    operations: Vec<CatalogOperation>,
    #[serde(default)]
    output_files: Vec<String>,
}
impl Run {
    fn response(&self, partial: bool, listing_truncated: bool) -> Value {
        let mut output = self.stdout.clone();
        if !self.stderr.is_empty() {
            output.push_str(&self.stderr);
        }
        if let Some(error) = &self.error {
            output.push_str(&format!("\n{error}"));
        }

        if let Some(detail) = &self.artifact_failure {
            output.push_str(&format!(
                "\n[Artifact capture failed. No files were published. {}]",
                json!(detail)
            ));
        }
        if partial {
            output.push_str("\n[Partial file contents. Query /inputs/project-files.json with execute for additional on-disk entries. Omitted paths may still exist.]");
        }
        if listing_truncated {
            output.push_str("\n[Directory scan reached 2,048 entries; the catalog is incomplete.]");
        }
        json!({"partial":partial,"output":output,"error":self.error,"notStarted":self.not_started,"exitCode":self.exit_code,"timeoutMs":self.timeout_ms,"truncated":self.log_truncated})
    }
}

#[cfg(test)]
mod diff_tests {
    use super::*;
    #[test]
    fn capture_error_keeps_the_real_exit_and_escapes_the_virtual_name() {
        let run: Run = serde_json::from_value(json!({
            "stdout":"ok","stderr":"","exitCode":0,"error":"ai.task_shell_artifact_invalid",
            "artifactFailure":{"stage":"capture","kind":"symlink","path":"/project/x\nend"}
        }))
        .unwrap();
        let reply = run.response(false, false);
        assert_eq!(reply["exitCode"], 0);
        assert_eq!(reply["error"], "ai.task_shell_artifact_invalid");
        let text = reply["output"].as_str().unwrap();
        assert!(text.contains("symlink") && text.contains(r"/project/x\nend"));
        let old: Run =
            serde_json::from_value(json!({"stdout":"ok","stderr":"","exitCode":0})).unwrap();
        assert_eq!(old.response(false, false)["output"], "ok");
    }

    fn files(entries: &[(&str, &[u8])]) -> Files {
        entries
            .iter()
            .map(|(name, data)| (name.to_string(), STANDARD.encode(data)))
            .collect()
    }

    #[tokio::test]
    async fn team_replayed_publication_never_runs_again_or_proves_a_new_test() {
        let (_, first, retry) = AgentJournal::team_test_journals().await;
        let args = json!({"operation":"run", "command":"make publish"});
        let key = mutation_intent("execute", &args);
        let saved = Record {
            result: json!({"output":"ok","receipt":{"exitCode":0}}),
            published: [("/project/release.txt".to_owned(), "committed".to_owned())].into(),
            ..Record::default()
        };
        first
            .begin_operation("write", "sandbox.change", &key)
            .await
            .unwrap();
        first
            .finish_operation("write", &json!(saved).to_string(), false)
            .await
            .unwrap();
        let cancel = CancellationToken::new();
        let mut unexpected = |_| panic!("published commands must not be reissued");
        assert!(
            team_command_retry(&retry, "execute", "new", &args, &cancel, &mut unexpected)
                .await
                .unwrap()
                .is_none()
        );
        let (payload, failed) = retry
            .begin_operation(&mutation_key("new"), "sandbox.change", &key)
            .await
            .unwrap()
            .unwrap();
        let saved: Record = serde_json::from_str(&payload).unwrap();
        assert!(!failed);
        assert_eq!(saved.result["receipt"]["reused"], true);
        assert_eq!(saved.published["/project/release.txt"], "committed");
    }

    #[tokio::test]
    async fn team_direct_read_probe_is_fresh_without_approval() {
        let (_, first, retry) = AgentJournal::team_test_journals().await;
        let args = json!({"operation":"run", "command":"test -s accepted"});
        let key = mutation_intent("execute", &args);
        let saved = Record {
            result: json!({"receipt":{"exitCode":1}}),
            ..Record::default()
        };
        first
            .begin_operation("old", "sandbox.change", &key)
            .await
            .unwrap();
        first
            .finish_operation("old", &json!(saved).to_string(), false)
            .await
            .unwrap();
        let current = team_command_retry(
            &retry,
            "execute",
            "new",
            &args,
            &CancellationToken::new(),
            &mut |_| panic!("read-only probe prompted"),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            current
                .begin_operation(&mutation_key("new"), "sandbox.change", &key)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn team_command_retry_checks_current_state_only_after_approval() {
        use crate::modules::ai::{agent::AgentEvent, agent_questions::AgentQuestionAnswer};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("accepted");
        let command = || {
            std::process::Command::new("/bin/bash")
                .current_dir(dir.path())
                .args(["--norc", "--noprofile", "-c", "test -s accepted && true"])
                .status()
                .unwrap()
                .code()
                .unwrap()
        };
        for (old, expected) in [(1, 0), (0, 1)] {
            let (_, first, retry) = AgentJournal::team_test_journals().await;
            let args = json!({"operation":"run", "command":"test -s accepted && true"});
            let key = mutation_intent("execute", &args);
            assert_eq!(command(), old);
            let record = Record {
                result: json!({"receipt":{"exitCode":old}}),
                ..Record::default()
            };
            first
                .begin_operation("old", "sandbox.change", &key)
                .await
                .unwrap();
            first
                .finish_operation("old", &json!(record).to_string(), false)
                .await
                .unwrap();
            std::fs::write(&file, if expected == 0 { "ready" } else { "" }).unwrap();
            let cancel = CancellationToken::new();
            for choice in [1, 0] {
                let decision =
                    team_command_retry(&retry, "execute", "retry", &args, &cancel, &mut |event| {
                        if let AgentEvent::QuestionPanel(Some(panel)) = event {
                            assert_eq!(panel.pending_approval(), Some(true));
                            let id = panel.snapshot().unwrap().id;
                            panel.answer(&id, Some((0, AgentQuestionAnswer::Choice(choice))))?;
                        }
                        Ok(())
                    })
                    .await;
                if choice == 1 {
                    assert_eq!(
                        decision.err().unwrap().code,
                        "ai.team_command_recheck_declined"
                    );
                    continue;
                }
                let approved = decision.unwrap().unwrap();
                let call = mutation_key("retry");
                assert!(
                    approved
                        .begin_operation(&call, "sandbox.change", &key)
                        .await
                        .unwrap()
                        .is_none()
                );
                let fresh = command();
                assert_eq!(fresh, expected);
                let current = Record {
                    result: json!({"receipt":{"exitCode":fresh}}),
                    ..Record::default()
                };
                approved
                    .finish_operation(&call, &json!(current).to_string(), false)
                    .await
                    .unwrap();
                assert!(
                    team_command_retry(
                        &retry,
                        "execute",
                        "retry",
                        &args,
                        &cancel,
                        &mut |_| panic!("duplicate approval")
                    )
                    .await
                    .unwrap()
                    .is_none()
                );
                let (stored, _) = retry
                    .begin_operation(&call, "sandbox.change", &key)
                    .await
                    .unwrap()
                    .unwrap();
                let replay: Record = serde_json::from_str(&stored).unwrap();
                assert_eq!(replay.result["receipt"]["exitCode"], expected);
            }
        }
    }

    #[test]
    fn command_yield_guard_keeps_publication_in_one_lane() {
        let publishing = CommandYield::default();
        assert!(!publishing.defer_writeback());
        assert!(!publishing.to_background());

        let background = CommandYield::default();
        assert!(background.to_background());
        assert!(background.defer_writeback());

        let unregistered = CommandYield::default();
        assert!(unregistered.to_background());
        unregistered.keep_foreground();
        assert!(!unregistered.defer_writeback());
        assert!(!unregistered.to_background());
    }

    #[test]
    fn task_snapshot_allows_large_files_and_many_entries_while_rejecting_collisions() {
        let large_file = vec![b'a'; 6 * 1024 * 1024];
        let companion = vec![b'b'; 1024 * 1024];
        let mut snapshot = files(&[
            ("/project/main.ts", &large_file),
            ("/project/support.ts", &companion),
        ]);
        for i in 0..140 {
            snapshot.insert(format!("/work/file-{i}.txt"), STANDARD.encode(b"x"));
        }
        validate(&snapshot).unwrap();
        snapshot.insert("/project/MAIN.ts".into(), STANDARD.encode(b"dup"));
        assert!(validate(&snapshot).is_err());
    }

    #[test]
    fn output_alias_exposes_only_created_reply_files() {
        let mut sandbox = Sandbox::default();
        sandbox.origin_files = files(&[("/work/outputs/old.pdf", b"old")]);
        sandbox.files = files(&[
            ("/work/outputs/old.pdf", b"changed"),
            ("/work/outputs/图纸/en.pdf", b"%PDF-1.6"),
            ("/work/outputs/icon.png", &[0, 1]),
            ("/work/private.txt", b"private"),
        ]);
        let listed = sandbox.artifacts().unwrap();
        assert_eq!(listed.files, ["/outputs/图纸/en.pdf", "/work/private.txt"]);
        assert_eq!(listed.images, ["/outputs/icon.png"]);
        assert_eq!(listed.summary.files, 0);
        for path in ["/outputs/图纸/en.pdf", "/work/outputs/图纸/en.pdf"] {
            assert_eq!(
                sandbox.created_file(path).unwrap().unwrap(),
                &STANDARD.encode(b"%PDF-1.6")
            );
        }
        for path in [
            "/outputs/old.pdf",
            "/outputs/../private.txt",
            "/outputs//private.txt",
            "/outputsX/private.txt",
            "/upfiles/图纸/en.pdf",
        ] {
            assert!(sandbox.created_file(path).is_err(), "{path}");
        }
    }

    #[test]
    fn images_are_artifacts_not_code_changes() {
        let mut sandbox = Sandbox::default();
        sandbox.files = files(&[
            ("/work/page.PNG", &[0, 1]),
            ("/project/icon.svg", b"<svg/>"),
        ]);
        sandbox.origin_files = files(&[("/project/old.jpg", &[0, 2])]);
        let result = sandbox.artifacts().unwrap();
        assert_eq!(result.summary.files, 0);
        assert_eq!(result.summary.image_count, Some(3));
        assert_eq!(result.summary.removed, 0);
        assert_eq!(result.images, ["/project/icon.svg", "/work/page.PNG"]);
        assert!(sandbox.diff_page(0).unwrap().items.is_empty());
        assert!(sandbox.diff_text("/project/icon.svg").is_err());
        sandbox
            .files
            .insert("/work/main.ts".into(), STANDARD.encode(b"ok"));
        sandbox
            .files
            .insert("/work/file.pdf".into(), STANDARD.encode([0, 4]));
        let listed = sandbox.artifacts().unwrap();
        assert_eq!(listed.files, ["/work/file.pdf", "/work/main.ts"]);
        assert_eq!(
            sandbox.created_file("/work/file.pdf").unwrap().unwrap(),
            &STANDARD.encode([0, 4])
        );
        assert!(sandbox.created_file("/project/old.jpg").is_err());
        assert!(sandbox.created_file("/work/../secret").is_err());
        let stats = listed.summary;
        assert_eq!((stats.files, stats.added, stats.uncounted), (0, 0, 0));
        assert!(sandbox.diff_page(0).unwrap().items.is_empty());
        assert!(sandbox.diff_text("/work/main.ts").is_err());
    }

    #[test]
    fn code_diff_excludes_work_skill_and_external_mounts() {
        let mut sandbox = Sandbox::default();
        sandbox.files = files(&[
            ("/work/skill-env/python/library.py", b"library"),
            ("/work/check.py", b"script"),
            ("/external/outside.ts", b"outside"),
            ("/work/report.md", b"deliverable"),
        ]);
        assert_eq!(sandbox.artifacts().unwrap().summary, Default::default());
        assert!(sandbox.diff_page(0).unwrap().items.is_empty());
        assert!(sandbox.diff_text("/external/outside.ts").is_err());
        assert!(sandbox.created_file("/work/report.md").unwrap().is_some());

        sandbox
            .files
            .insert("/project/main.ts".into(), STANDARD.encode(b"code"));
        let stats = sandbox.artifacts().unwrap().summary;
        assert_eq!(stats.project_only, Some(true));
        assert_eq!((stats.files, stats.added, stats.removed), (1, 1, 0));
        let page = sandbox.diff_page(0).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].path, "/project/main.ts");
        assert!(page.next_offset.is_none());
    }

    #[test]
    fn net_line_counts_include_edits_creates_deletes_and_binary() {
        let old = files(&[
            ("/project/a", b"keep\nold\nend\n"),
            ("/project/gone", b"bye"),
            ("/project/bin", &[0, 4]),
        ]);
        let new = files(&[
            ("/project/a", b"keep\nnew\nend\n"),
            ("/project/new", b"1\n2\n"),
            ("/project/bin", &[0, 5]),
        ]);
        let stats = change_summary(&old, &new, &Catalog::new(), &Catalog::new()).unwrap();
        assert_eq!(
            (stats.files, stats.added, stats.removed, stats.uncounted),
            (4, 3, 2, 1)
        );
        assert_eq!(
            change_summary(&old, &old, &Catalog::new(), &Catalog::new()).unwrap(),
            Default::default()
        );
    }

    #[tokio::test]
    async fn reply_diff_pages_use_the_committed_call_and_conversation_boundary() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO ai_chat_conversations(id,title,title_source,is_pinned,created_at,updated_at)
             VALUES('chat','Diff','manual',0,'2026-01-01','2026-01-01');
             INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,status,content,created_at,updated_at,agent_task_id)
             VALUES('user','chat',0,'user','completed','','2026-01-01','2026-01-01',NULL),
                  ('reply','chat',1,'assistant','streaming','','2026-01-01','2026-01-01','run');
             INSERT INTO ai_agent_runs(task_id,thread_id,assistant_id,user_id,options)
             VALUES('run','chat','reply','user','{}');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let journal = AgentJournal::new(&pool, "chat", "run");
        let origin = Snapshot {
            files: files(&[
                ("/project/a.ts", b"original\n"),
                ("/project/g.ts", b"gone\n"),
            ]),
            ..Snapshot::default()
        };
        let skill_path = "/project/.agents/skills/demo/SKILL.md";
        let installed = Record {
            delta: [(skill_path.to_owned(), Some(STANDARD.encode(b"installed")))].into(),
            ..Record::default()
        };
        let first = Record {
            staging: Some(true),
            delta: [
                ("/project/a.ts".to_owned(), Some(STANDARD.encode(b"new\n"))),
                ("/project/b.ts".to_owned(), Some(STANDARD.encode(b"new\n"))),
                ("/project/c.ts".to_owned(), Some(STANDARD.encode(b"new\n"))),
                ("/project/d.ts".to_owned(), Some(STANDARD.encode(b"new\n"))),
                ("/project/e.ts".to_owned(), Some(STANDARD.encode(b"new\n"))),
                ("/project/f.bin".to_owned(), Some(STANDARD.encode([0, 4]))),
                ("/project/g.ts".to_owned(), None),
            ]
            .into(),
            ..Record::default()
        };
        let second = Record {
            delta: [(
                "/project/a.ts".to_owned(),
                Some(STANDARD.encode(b"original\n")),
            )]
            .into(),
            ..Record::default()
        };
        for (key, name, data) in [
            ("sandbox-origin".to_owned(), "sandbox.origin", json!(origin)),
            ("skill-sync-demo".to_owned(), "sandbox.change", json!(installed)),
            (mutation_key("first"), "sandbox.change", json!(first)),
            (mutation_key("second"), "sandbox.change", json!(second)),
        ] {
            journal
                .begin_operation(&key, name, &json!({}))
                .await
                .unwrap();
            journal
                .finish_operation(&key, &data.to_string(), false)
                .await
                .unwrap();
        }
        let mut recovered = Sandbox::default();
        recovered
            .restore_saved(&journal, Arc::new(Semaphore::new(1)))
            .await
            .unwrap();
        assert!(recovered.is_staging());
        assert!(recovered.loaded);
        assert!(recovered.diff_text(skill_path).is_err());
        recovered.files.insert(skill_path.into(), STANDARD.encode(b"edited"));
        let edited = recovered.diff_text(skill_path).unwrap().unwrap();
        assert_eq!((edited.before.as_str(), edited.after.as_str()), ("installed", "edited"));
        assert_eq!(recovered.files["/project/b.ts"], STANDARD.encode(b"new\n"));
        assert_eq!(
            recovered.files["/project/a.ts"],
            STANDARD.encode(b"original\n")
        );
        assert!(!recovered.files.contains_key("/project/g.ts"));
        assert!(
            Sandbox::default()
                .restore_saved(
                    &AgentJournal::new(&pool, "other", "run"),
                    Arc::new(Semaphore::new(1))
                )
                .await
                .is_err()
        );
        let load = |conversation: &str, message: &str, call: &str| {
            Sandbox::diff_snapshot(&pool, conversation.into(), message.into(), call.into())
        };
        let previous = load("chat", "reply", "first").await.unwrap();
        let page = previous.diff_page(0).unwrap();
        assert_eq!(page.items.len(), 5);
        assert_eq!(page.next_offset, Some(5));
        assert!(matches!(page.items[0].kind, AgentDiffKind::Modified));
        assert_eq!(
            (page.items[0].added, page.items[0].removed),
            (Some(1), Some(1))
        );
        let last = previous.diff_page(5).unwrap();
        assert_eq!(last.next_offset, None);
        assert_eq!(last.items[0].added, None);
        assert!(matches!(last.items[1].kind, AgentDiffKind::Deleted));
        let removed = previous.diff_text("/project/g.ts").unwrap().unwrap();
        assert_eq!(
            (removed.before.as_str(), removed.after.as_str()),
            ("gone\n", "")
        );
        assert!(previous.diff_text("/project/f.bin").unwrap().is_none());
        assert!(previous.diff_preview("/project/a.ts").is_err());
        assert!(previous.created_file("/project/a.ts").is_err());
        assert!(
            !previous
                .artifacts()
                .unwrap()
                .files
                .iter()
                .any(|path| path == "/project/a.ts")
        );
        assert!(previous.diff_preview("/project/../outside.png").is_err());
        let mut binary = Sandbox::default();
        binary.files.insert(
            "/work/image.png".into(),
            STANDARD.encode([137, 80, 78, 71, 0]),
        );
        let image = binary.diff_preview("/work/image.png").unwrap().unwrap();
        assert_eq!(
            image.data_url.as_deref(),
            Some("data:image/png;base64,iVBORwA=")
        );
        binary
            .files
            .insert("/work/report.pdf".into(), STANDARD.encode(b"%PDF-1.7\0"));
        assert_eq!(
            binary
                .diff_preview("/work/report.pdf")
                .unwrap()
                .unwrap()
                .kind,
            crate::contracts::FilePreviewKind::Pdf
        );
        assert_eq!(
            previous
                .diff_preview("/project/f.bin")
                .unwrap()
                .unwrap()
                .text
                .as_deref(),
            Some("00000000  00 04")
        );
        binary.files.insert(
            "/work/book.xlsx".into(),
            STANDARD.encode(include_bytes!(
                "../../../../test/fixtures/cloud-documents/spreadsheets/sample.xlsx"
            )),
        );
        assert_eq!(
            binary
                .diff_preview("/work/book.xlsx")
                .unwrap()
                .unwrap()
                .kind,
            crate::contracts::FilePreviewKind::Spreadsheet
        );
        let data = first.delta["/project/f.bin"].as_ref().unwrap();
        journal
            .record_image("read1", "/project/f.bin", data, false)
            .await
            .unwrap();
        assert_eq!(
            AgentJournal::reply_image(&pool, "chat", "reply", "read1")
                .await
                .unwrap()
                .unwrap()
                .1,
            *data
        );
        assert!(
            AgentJournal::reply_image(&pool, "other", "reply", "read1")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            AgentJournal::reply_image(&pool, "chat", "user", "read1")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            AgentJournal::reply_image(&pool, "chat", "reply", "unknown")
                .await
                .unwrap()
                .is_none()
        );
        assert!(previous.diff_text("/project/../outside").is_err());
        journal
            .record_image("drive", "/mnt/c/photo.png", data, true)
            .await
            .unwrap();
        assert_eq!(
            AgentJournal::reply_image(&pool, "chat", "reply", "drive")
                .await
                .unwrap()
                .unwrap()
                .1,
            *data
        );
        journal
            .record_image("missing", "/project/f.bin", "other", false)
            .await
            .unwrap();
        assert!(
            AgentJournal::reply_image(&pool, "chat", "reply", "missing")
                .await
                .unwrap()
                .is_none()
        );
        let latest = load("chat", "reply", "second").await.unwrap();
        assert!(latest.diff_text("/project/a.ts").is_err());
        assert!(load("other", "reply", "first").await.is_err());
        assert!(load("chat", "user", "first").await.is_err());
        assert!(load("chat", "reply", "unsaved").await.is_err());
    }
}
