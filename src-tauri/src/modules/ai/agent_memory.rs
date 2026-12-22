//! Explicit T010 memory actions and bounded, live prompt projections.
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::agent_repair::{MAX_REPAIRS, Method, Repair};
use super::projects::{self, ProjectRun};
use crate::error::{AppErrorDto, AppResult};
use sha2::{Digest, Sha256};

pub(super) const RULE_FILE_BYTES: u64 = 64 * 1024;
const PROJECT_BYTES: usize = 4096;
const PRIVATE_BYTES: u64 = 4096;
const START: &str = "<!-- toolbox-agent-memory:v1 -->";
const END: &str = "<!-- /toolbox-agent-memory -->";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Key {
    Indent,
    Format,
    Delimiter,
    Byline,
    Language,
    Order,
}

impl Key {
    fn label(self) -> &'static str {
        match self {
            Self::Indent => "缩进",
            Self::Format => "输出格式",
            Self::Delimiter => "分隔符",
            Self::Byline => "报告署名",
            Self::Language => "报告语言",
            Self::Order => "汇报顺序",
        }
    }

    fn value(self, text: &str) -> Option<String> {
        let text = text.trim().trim_start_matches(['：', ':', '=']).trim();
        let text = text.trim_matches(['“', '”', '"', '「', '」']);
        let value = match self {
            Self::Indent => match text {
                "两个空格" | "两空格" | "2个空格" | "2 个空格" | "2 空格" | "两空格缩进"
                | "两个空格缩进" | "2 空格缩进" => "两空格",
                "四个空格" | "四空格" | "4个空格" | "4 个空格" | "4 空格" | "四空格缩进"
                | "四个空格缩进" | "4 空格缩进" => "四空格",
                "Tab" | "制表符" => "制表符",
                _ => return None,
            },
            Self::Format => {
                return ["CSV", "TSV", "JSON", "Markdown", "表格", "列表"]
                    .into_iter()
                    .find(|value| text.eq_ignore_ascii_case(value))
                    .map(str::to_owned);
            }
            Self::Delimiter => match text {
                ";" | "；" | "分号" => "分号",
                "," | "，" | "逗号" => "逗号",
                "Tab" | "制表符" => "制表符",
                "|" | "竖线" => "竖线",
                _ => return None,
            },
            Self::Language => match text {
                "中文" | "简体中文" | "英文" | "英语" | "法语" | "日语" | "德语" => {
                    text
                }
                _ => return None,
            },
            Self::Order => match text {
                "先给结论" | "先列未验证项" | "先给步骤" => text,
                _ => return None,
            },
            Self::Byline => {
                let credential_prefixes = ["sk-", "ghp_", "gho_", "github_pat_", "xoxb-", "xoxp-"];
                if text.split_whitespace().any(|word| {
                    let lower = word.to_ascii_lowercase();
                    credential_prefixes
                        .iter()
                        .any(|prefix| lower.starts_with(prefix))
                }) || text.is_empty()
                    || text.chars().count() > 32
                    || !text
                        .chars()
                        .all(|c| c.is_alphabetic() || " .·-_".contains(c))
                {
                    return None;
                }
                text
            }
        };
        Some(value.to_owned())
    }
}

const KEYS: [Key; 6] = [
    Key::Indent,
    Key::Format,
    Key::Delimiter,
    Key::Byline,
    Key::Language,
    Key::Order,
];
type Entries = BTreeMap<Key, String>;

#[derive(Clone)]
pub(super) struct Action {
    project: bool,
    key: Key,
    change: Change,
}

#[derive(Clone)]
enum Change {
    Remember(String),
    Correct { old: Option<String>, value: String },
    Forget,
}

impl Action {
    pub(super) fn requires_project(&self) -> bool {
        self.project
    }
}

pub(super) fn explicit_action(message: &str) -> Option<Action> {
    let text = message
        .trim()
        .trim_end_matches(['。', '.', '！', '!'])
        .trim();
    let text = text.strip_prefix("请").unwrap_or(text).trim();
    if text.contains(['\r', '\n']) || text.len() > 512 {
        return None;
    }
    let (verb, body) = ["记住", "忘记", "忘掉", "更正", "把", "将"]
        .into_iter()
        .find_map(|verb| text.strip_prefix(verb).map(|body| (verb, body.trim())))
        .or_else(|| {
            text.strip_suffix("，记住")
                .map(|body| ("记住", body.trim()))
        })?;
    let scope = ["本项目", "这个项目", "当前项目"]
        .into_iter()
        .find_map(|prefix| body.strip_prefix(prefix));
    let project = scope.is_some();
    let mut body = scope.unwrap_or(body).trim();
    for prefix in [
        "已记住的",
        "我此前明确保存的",
        "我之前保存的",
        "我已保存的",
        "我的",
        "我",
    ] {
        if let Some(rest) = body.strip_prefix(prefix) {
            body = rest.trim();
            break;
        }
    }
    let (key, arg) = KEYS
        .into_iter()
        .find_map(|key| {
            body.strip_prefix(key.label()).map(|arg| {
                (
                    key,
                    arg.trim().strip_prefix("偏好").unwrap_or(arg.trim()).trim(),
                )
            })
        })
        .or_else(|| {
            let arg = body
                .strip_prefix("使用")
                .or_else(|| body.strip_prefix("用"))?;
            arg.strip_suffix("缩进")
                .map(|value| (Key::Indent, value.trim()))
                .or_else(|| {
                    arg.strip_suffix("分隔")
                        .map(|value| (Key::Delimiter, value.trim()))
                })
        })
        .or_else(|| {
            let arg = body.strip_prefix("以后")?.trim();
            let arg = arg.strip_prefix("交付").unwrap_or(arg).trim();
            Key::Order.value(arg).map(|_| (Key::Order, arg))
        })?;

    let change = match verb {
        "记住" => Change::Remember(
            key.value(
                arg.strip_prefix("使用")
                    .or_else(|| arg.strip_prefix("用"))
                    .or_else(|| arg.strip_prefix("为"))
                    .unwrap_or(arg),
            )?,
        ),
        "忘记" | "忘掉" if arg.is_empty() => Change::Forget,
        "更正" | "把" | "将" => {
            let (before, after) = ["更正为", "改为", "改成", "设为", "为", "：", ":"]
                .into_iter()
                .find_map(|separator| arg.split_once(separator))?;
            let old = if before.trim().is_empty() {
                None
            } else {
                Some(key.value(before.trim().strip_prefix('从')?)?)
            };
            Change::Correct {
                old,
                value: key.value(after)?,
            }
        }
        _ => return None,
    };
    Some(Action {
        project,
        key,
        change,
    })
}

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_memory_unavailable",
        "记忆文件不可读取、格式无效或无法安全保存",
    )
}

fn conflict() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_memory_conflict",
        "记忆已变化，请核对当前约定后重新提交",
    )
}

fn validate(entries: &Entries) -> AppResult<()> {
    if entries
        .iter()
        .any(|(key, value)| key.value(value).as_ref() != Some(value))
    {
        return Err(unavailable());
    }
    Ok(())
}

fn project_parts(source: &str) -> AppResult<(&str, &str, &str)> {
    let Some((prefix, rest)) = source.split_once(START) else {
        return if source.contains(END) {
            Err(unavailable())
        } else {
            Ok((source, "", ""))
        };
    };
    let prefix = prefix
        .strip_suffix("\r\n")
        .or_else(|| prefix.strip_suffix('\n'))
        .ok_or_else(unavailable)?;
    let (body, suffix) = rest.split_once(END).ok_or_else(unavailable)?;
    if body.contains(START)
        || suffix.contains(START)
        || suffix.contains(END)
        || !body.starts_with(['\r', '\n'])
        || !body.ends_with('\n')
        || (!suffix.is_empty() && !suffix.starts_with(['\r', '\n']))
    {
        return Err(unavailable());
    }
    Ok((prefix, body, suffix))
}

pub(super) fn without_managed_rules(source: String) -> AppResult<String> {
    let (prefix, body, suffix) = project_parts(&source)?;
    if body.is_empty() {
        return Ok(source);
    }
    Ok(format!("{prefix}{suffix}"))
}

fn project_entries(body: &str) -> AppResult<Entries> {
    let mut entries = Entries::new();
    for line in body.lines().filter(|line| !line.is_empty()) {
        let (label, value) = line
            .strip_prefix("- ")
            .and_then(|line| line.split_once(" = "))
            .ok_or_else(unavailable)?;
        let key = KEYS
            .into_iter()
            .find(|key| key.label() == label)
            .ok_or_else(unavailable)?;
        if entries.insert(key, value.to_owned()).is_some() {
            return Err(unavailable());
        }
    }
    validate(&entries)?;
    Ok(entries)
}

fn project_text(source: &str, entries: &Entries) -> AppResult<String> {
    let (prefix, _, suffix) = project_parts(source)?;
    let line_end = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut text = prefix.to_owned();
    if !entries.is_empty() {
        text.push_str(line_end);
        text.push_str(START);
        text.push_str(line_end);
        for (key, value) in entries {
            text.push_str(&format!("- {} = {value}{line_end}", key.label()));
        }
        text.push_str(END);
    }
    text.push_str(suffix);
    if text.len() as u64 > RULE_FILE_BYTES {
        return Err(unavailable());
    }
    Ok(text)
}

#[cfg(windows)]
pub(super) fn managed_rules(source: &[u8]) -> AppResult<&str> {
    let marker = START.as_bytes();
    // Binary AGENTS.md files can be repaired through normal tools.
    if !source.windows(marker.len()).any(|part| part == marker) {
        return Ok("");
    }
    let text = std::str::from_utf8(source).map_err(|_| unavailable())?;
    Ok(project_parts(text)?.1)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PersonalFile {
    version: u8,
    entries: Entries,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Repairs {
    version: u8,
    entries: Vec<Repair>,
}

#[derive(Clone)]
pub(crate) struct Memory {
    private_root: PathBuf,
    project: Option<Arc<ProjectRun>>,
    paths: Vec<(String, String)>,
}

impl Memory {
    pub fn new(private_root: PathBuf, project: Option<Arc<ProjectRun>>, user_text: &str) -> Self {
        let mut paths = Vec::new();
        for token in
            user_text.split(|c: char| c.is_whitespace() || "`'\"，。；、()（）<>".contains(c))
        {
            let Some((mount, relative)) = token
                .strip_prefix('/')
                .and_then(|path| path.split_once('/'))
            else {
                continue;
            };
            if !matches!(mount, "project" | "external")
                || super::task_shell::validate_path(relative).is_err()
            {
                continue;
            }
            let path = (mount.to_owned(), relative.to_owned());
            if !paths.contains(&path) {
                paths.push(path);
            }
            if paths.len() >= 8 {
                break;
            }
        }
        Self {
            private_root,
            project,
            paths,
        }
    }

    fn read_personal(&self) -> AppResult<(Option<String>, Entries)> {
        let Some(source) =
            projects::memory_file(&self.private_root, "preferences.json", PRIVATE_BYTES)?
        else {
            return Ok((None, Entries::new()));
        };
        let file: PersonalFile = serde_json::from_str(&source).map_err(|_| unavailable())?;
        if file.version != 1 {
            return Err(unavailable());
        }
        validate(&file.entries)?;
        Ok((Some(source), file.entries))
    }

    pub(super) async fn apply(
        &self,
        action: &Action,
        slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
    ) -> AppResult<String> {
        let memory = self.clone();
        let cancellation = cancellation.clone();
        let action = action.clone();
        projects::blocking(slots, move || memory.apply_blocking(action, &cancellation)).await
    }

    fn apply_blocking(
        &self,
        action: Action,
        cancellation: &CancellationToken,
    ) -> AppResult<String> {
        let check = || {
            if cancellation.is_cancelled() {
                Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"))
            } else {
                Ok(())
            }
        };
        check()?;
        let scope = if action.project {
            "当前项目"
        } else {
            "个人"
        };
        let source;
        let mut private_lock = None;
        let mut entries = if action.project {
            let project = self.project.as_ref().ok_or_else(|| {
                AppErrorDto::new(
                    "ai.agent_memory_project_required",
                    "请先选择需要更新记忆的项目",
                )
            })?;
            if !project.writable_mount("project") {
                return Err(AppErrorDto::new(
                    "ai.agent_memory_read_only",
                    "当前项目为只读范围",
                ));
            }
            source = project.memory_rules("project", "AGENTS.md")?;
            project_entries(project_parts(source.as_deref().unwrap_or(""))?.1)?
        } else {
            // The fixed lock file coordinates other host instances. The OS releases
            // its lock on process exit, including an interrupted save.
            private_lock = Some(projects::lock_memory_directory(&self.private_root)?);
            let (original, entries) = self.read_personal()?;
            source = original;
            entries
        };
        let previous = entries.get(&action.key);
        let label = action.key.label();
        let message = match action.change {
            Change::Remember(value) if previous == Some(&value) => {
                return Ok(format!("{scope}已记住{label}：{value}。"));
            }
            Change::Remember(_) if previous.is_some() => return Err(conflict()),
            Change::Remember(value) => {
                let message = format!("已记住{scope}{label}：{value}。");
                entries.insert(action.key, value);
                message
            }
            Change::Correct { old, value } => {
                if previous == Some(&value) {
                    return Ok(format!("{scope}{label}已是{value}。"));
                }
                if old.as_ref().is_some_and(|old| previous != Some(old)) || previous.is_none() {
                    return Err(conflict());
                }
                let message = format!("已更正{scope}{label}：{value}。");
                entries.insert(action.key, value);
                message
            }
            Change::Forget if entries.remove(&action.key).is_none() => {
                return Ok(format!("{scope}没有已保存的{label}。"));
            }
            Change::Forget => format!("已忘记{scope}{label}。"),
        };
        check()?;
        if let Some(project) = self.project.as_ref().filter(|_| action.project) {
            let updated = project_text(source.as_deref().unwrap_or(""), &entries)?;
            project.commit_memory_rules(source, updated, cancellation)?;
        } else {
            let bytes = serde_json::to_vec(&PersonalFile {
                version: 1,
                entries,
            })
            .map_err(|_| unavailable())?;
            private_lock.ok_or_else(unavailable)?.replace(
                "preferences.json",
                source,
                bytes,
                cancellation,
            )?;
        }
        Ok(message)
    }

    fn repair_file(&self) -> AppResult<String> {
        let identity = self
            .project
            .as_ref()
            .map(|p| p.memory_identity())
            .transpose()?;
        Ok(match identity {
            Some(id) => format!("repairs-{:x}.json", Sha256::digest(id.as_bytes())),
            None => "repairs-machine.json".into(),
        })
    }

    fn repairs(&self, name: &str) -> AppResult<(Option<String>, Repairs)> {
        let source = projects::memory_file(&self.private_root, name, 16384)?;
        let list: Repairs = match source.as_ref() {
            Some(text) => serde_json::from_str(text).map_err(|_| unavailable())?,
            None => Repairs {
                version: 1,
                entries: Vec::new(),
            },
        };
        if list.version != 1
            || list.entries.len() > MAX_REPAIRS
            || !list
                .entries
                .iter()
                .all(|r| r.old.valid() && r.current.valid() && r.source.valid())
        {
            return Err(unavailable());
        }
        Ok((source, list))
    }

    pub(super) fn save_repair(
        &self,
        repair: Repair,
        cancel: &CancellationToken,
    ) -> AppResult<String> {
        if self
            .project
            .as_ref()
            .is_some_and(|p| !p.writable_mount("project"))
            || (self.project.is_none() && !matches!(repair.current, Method::Link(_)))
        {
            return Err(AppErrorDto::new(
                "ai.agent_memory_read_only",
                "该范围不能保存此类修复",
            ));
        }
        let name = self.repair_file()?;
        let lock = projects::lock_memory_directory(&self.private_root)?;
        let (source, mut file) = self.repairs(&name)?;
        if let Some(entry) = file.entries.iter().find(|r| r.old == repair.old) {
            return if entry.current == repair.current {
                Ok("已记住此验证结果".into())
            } else {
                Err(conflict())
            };
        }
        if file.entries.iter().any(|r| r.old == repair.current) {
            return Err(conflict());
        }
        for r in &mut file.entries {
            if r.current == repair.old {
                r.current = repair.current.clone();
                r.source = repair.source.clone();
                r.task = repair.task;
                r.verified_call_sha256
                    .clone_from(&repair.verified_call_sha256);
            }
        }
        if file.entries.len() == MAX_REPAIRS {
            file.entries.remove(0);
        }
        file.entries.push(repair);
        let bytes = serde_json::to_vec(&file).map_err(|_| unavailable())?;
        if bytes.len() > 16384 {
            return Err(unavailable());
        }
        lock.replace(&name, source, bytes, cancel)?;
        Ok("已记住经验证的替代方法".into())
    }

    #[cfg(all(test, windows))]
    pub fn snapshot(&self) -> String {
        self.snapshot_with_rules(true).0
    }

    /// Unmanaged directory instructions also apply when memory recall is off.
    pub fn snapshot_with_rules(&self, recall: bool) -> (String, String) {
        let mut text = String::new();
        let mut required = String::new();
        let mut push = |part: &str| {
            if text.len() + part.len() <= PROJECT_BYTES {
                text.push_str(part);
            }
        };
        if recall && let Ok((_, personal)) = self.read_personal() {
            for (key, value) in personal {
                push(&format!("本机偏好 {} = {value}\n", key.label()));
            }
        }
        if let Some(project) = &self.project {
            let mut rules_files = vec![
                ("project".to_owned(), "AGENTS.md".to_owned()),
                ("external".to_owned(), "AGENTS.md".to_owned()),
            ];
            for (mount, relative) in &self.paths {
                let parent = if project.memory_path_is_directory(mount, relative) {
                    relative.as_str()
                } else {
                    relative.rsplit_once('/').map_or("", |(parent, _)| parent)
                };
                for dir in std::path::Path::new(parent).ancestors() {
                    let Some(dir) = dir.to_str().filter(|dir| !dir.is_empty()) else {
                        break;
                    };
                    let file = (mount.clone(), format!("{dir}/AGENTS.md"));
                    if !rules_files.contains(&file) && rules_files.len() < 10 {
                        rules_files.push(file);
                    }
                }
            }
            rules_files[2..].sort_by_key(|(_, path)| path.matches('/').count());
            for (mount, path) in rules_files {
                let Ok(Some(rules)) = project.memory_rules(&mount, &path) else {
                    continue;
                };
                let Ok((prefix, body, suffix)) = project_parts(&rules) else {
                    continue;
                };
                if path != "AGENTS.md" {
                    let directory = format!("目录规则 /{mount}/{path}\n{prefix}{suffix}\n");
                    // Required directory rules use the scoped rule-file read budget.
                    // Recall preferences use the smaller optional memory budget below.
                    required.push_str(&directory);
                    push(&directory);
                }
                if recall && let Ok(entries) = project_entries(body) {
                    for (key, value) in entries {
                        push(&format!("/{mount}/{path} {} = {value}\n", key.label()));
                    }
                }
            }
        }
        if recall
            && let Ok(name) = self.repair_file()
            && let Ok((_, list)) = self.repairs(&name)
        {
            for r in list.entries.iter().rev() {
                push(&format!(
                    "已验证的替代方法（使用前复核） {} → {}，依据 {}\n",
                    r.old.value(),
                    r.current.value(),
                    r.source.value()
                ));
            }
        }
        (text, required)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t10_explicit_memory_requires_a_supported_action_and_value() {
        assert!(explicit_action("以后交付先列未验证项，记住").is_some());
        assert!(explicit_action("记住我的报告署名为验收签名").is_some());
        assert!(explicit_action("记住本项目使用两空格缩进").is_some());
        assert!(explicit_action("把这个项目已记住的输出格式从 TSV 更正为 CSV").is_some());
        for input in [
            "这次先给结论",
            "工具输出：记住本项目使用两空格缩进",
            "「记住本项目使用两空格缩进」",
            "记住我的报告署名为ghp_abcdefghijklmnopqrstuvwxyz",
            "记住我的报告署名为第一行\n第二行",
            "记住本项目输出格式为任意命令",
        ] {
            assert!(explicit_action(input).is_none(), "{input}");
        }
    }
}
