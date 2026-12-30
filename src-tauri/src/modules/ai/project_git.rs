//! Broker the current project's Git operations without exposing its metadata to the task shell.
use std::{process::Stdio, time::Duration};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
use tokio_util::sync::CancellationToken;

use super::{
    agent::AgentEvent,
    agent_questions::{QuestionSession, approve_operation},
    chat::AgentCommandPermission,
    sandbox::Scope,
    task_shell,
};
use crate::error::{AppErrorDto, AppResult};

const WORKER: &str = include_str!("project_git.py");
const MAX_REPLY: u64 = 384 * 1024;

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    Status,
    Connection,
    Branches,
    RemoteStatus {
        remote: String,
        repository: String,
        branch: String,
        account: String,
        expected_state: String,
        #[serde(default, rename = "usePushTarget")]
        _use_push_target: bool,
    },
    Log {
        limit: u8,
        #[serde(default)]
        paths: Vec<String>,
    },
    Diff {
        #[serde(rename = "staged")]
        _staged: bool,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        offset: u64,
        version: Option<String>,
    },
    Show {
        head: String,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        offset: u64,
        version: Option<String>,
    },
    RemoteRead {
        remote: String,
        repository: String,
        account: String,
        resource: RemoteResource,
        number: Option<u32>,
        head: Option<String>,
    },
    Init {
        branch: String,
    },
    ConfigureIdentity {
        name: String,
        email: String,
        expected_state: String,
    },
    Stage {
        paths: Vec<String>,
        expected_state: String,
    },
    Unstage {
        paths: Vec<String>,
        expected_state: String,
    },
    Commit {
        paths: Option<Vec<String>>,
        message: String,
        expected_state: String,
    },
    CreateBranch {
        branch: String,
        #[serde(default, rename = "switch")]
        switch_to: bool,
        expected_state: String,
    },
    SwitchBranch {
        branch: String,
        expected_state: String,
    },
    AddRemote {
        remote: String,
        repository: String,
        expected_state: String,
    },
    SetRemote {
        remote: String,
        repository: String,
        expected_state: String,
    },
    Fetch {
        remote: String,
        repository: String,
        branch: String,
        account: String,
        expected_state: String,
    },
    Pull {
        remote: String,
        repository: String,
        branch: String,
        account: String,
        expected_state: String,
    },
    Push {
        remote: String,
        repository: String,
        branch: String,
        account: String,
        head: String,
        #[serde(default)]
        set_upstream: bool,
        expected_state: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum RemoteResource {
    PullRequests,
    PullRequest,
    Issue,
    IssueComments,
    Reviews,
    Checks,
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new("ai.agent_tool_arguments_invalid", "Git 操作参数无效")
}

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.project_git_unavailable",
        "无法启动项目 Git 检查，请检查 WSL 和 Python 3",
    )
}

fn bounded_name(value: &str, max: usize, extra: &[u8]) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

fn branch_name(value: &str) -> bool {
    bounded_name(value, 160, b"._/-")
        && !value.contains("..")
        && !value.ends_with('.')
        && value
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn repository_name(value: &str) -> bool {
    value.split_once('/').is_some_and(|(owner, repo)| {
        bounded_name(owner, 39, b"-") && bounded_name(repo, 100, b"_.-")
    })
}

fn object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_paths(paths: &[String], required: bool) -> bool {
    (!required || !paths.is_empty())
        && paths.len() <= 32
        && paths
            .iter()
            .all(|path| super::projects::check_review_path(path).is_ok())
}

fn valid_identity(name: &str, email: &str) -> bool {
    !name.trim().is_empty()
        && name.trim() == name
        && name.len() <= 512
        && name.chars().count() <= 128
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>'))
        && email.len() <= 254
        && email
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"<>".contains(&b))
        && email.split_once('@').is_some_and(|(local, host)| {
            !local.is_empty()
                && !host.contains('@')
                && host
                    .split_once('.')
                    .is_some_and(|(first, rest)| !first.is_empty() && !rest.is_empty())
        })
}

fn valid_diff_cursor(offset: u64, version: Option<&str>) -> bool {
    match version {
        None => offset == 0,
        Some(version) => version.len() == 64 && object_id(version),
    }
}

impl Action {
    fn expected_state(&self) -> Option<&str> {
        match self {
            Self::RemoteStatus { expected_state, .. }
            | Self::ConfigureIdentity { expected_state, .. }
            | Self::Stage { expected_state, .. }
            | Self::Unstage { expected_state, .. }
            | Self::Commit { expected_state, .. }
            | Self::CreateBranch { expected_state, .. }
            | Self::SwitchBranch { expected_state, .. }
            | Self::AddRemote { expected_state, .. }
            | Self::SetRemote { expected_state, .. }
            | Self::Fetch { expected_state, .. }
            | Self::Pull { expected_state, .. }
            | Self::Push { expected_state, .. } => Some(expected_state),
            _ => None,
        }
    }

    fn validate(&self) -> AppResult<()> {
        let valid = self.expected_state().is_none_or(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) && match self {
            Self::Status | Self::Connection | Self::Branches => true,
            Self::Log { limit, paths } => (1..=30).contains(limit) && valid_paths(paths, false),
            Self::Diff { paths, offset, version, .. } =>
                valid_paths(paths, false) && valid_diff_cursor(*offset, version.as_deref()),
            Self::Show { head, paths, offset, version } =>
                object_id(head) && valid_paths(paths, false) && valid_diff_cursor(*offset, version.as_deref()),
            Self::RemoteRead {
                remote,
                repository,
                account,
                resource,
                number,
                head,
            } => {
                bounded_name(remote, 64, b"_-")
                    && repository_name(repository)
                    && bounded_name(account, 39, b"-")
                    && match resource {
                        RemoteResource::PullRequests => number.is_none() && head.is_none(),
                        RemoteResource::Checks => {
                            number.is_none() && head.as_deref().is_some_and(object_id)
                        }
                        _ => number.is_some_and(|n| n > 0) && head.is_none(),
                    }
            }
            Self::Init { branch }
            | Self::CreateBranch { branch, .. }
            | Self::SwitchBranch { branch, .. } => branch_name(branch),
            Self::ConfigureIdentity { name, email, .. } => valid_identity(name, email),
            Self::Stage { paths, .. } => valid_paths(paths, true),
            Self::Unstage { paths, .. } => {
                !paths.is_empty()
                    && paths.len() <= 32
                    && paths
                        .iter()
                        .all(|path| task_shell::validate_path(path).is_ok())
            }
            Self::Commit { paths, message, .. } => {
                paths.as_ref().is_none_or(|paths| valid_paths(paths, true))
                    && !message.trim().is_empty()
                    && message.len() <= 4096
                    && !message
                        .chars()
                        .any(|c| c.is_control() && c != '\n' && c != '\t')
            }
            Self::AddRemote {
                remote, repository, ..
            }
            | Self::SetRemote {
                remote, repository, ..
            } => bounded_name(remote, 64, b"_-") && repository_name(repository),
            Self::RemoteStatus {
                remote,
                repository,
                branch,
                account,
                ..
            }
            | Self::Fetch {
                remote,
                repository,
                branch,
                account,
                ..
            }
            | Self::Pull {
                remote,
                repository,
                branch,
                account,
                ..
            } => {
                bounded_name(remote, 64, b"_-")
                    && repository_name(repository)
                    && branch_name(branch)
                    && bounded_name(account, 39, b"-")
            }
            Self::Push {
                remote,
                repository,
                branch,
                account,
                head,
                ..
            } => {
                bounded_name(remote, 64, b"_-")
                    && repository_name(repository)
                    && branch_name(branch)
                    && bounded_name(account, 39, b"-")
                    && object_id(head)
            }
        };
        if valid { Ok(()) } else { Err(invalid()) }
    }

    fn confirmation(&self) -> Option<(&'static str, String)> {
        match self {
            Self::Init { branch } => {
                Some(("初始化当前目录的 Git 仓库", format!("初始分支 {branch}")))
            }
            Self::ConfigureIdentity { name, email, .. } => Some((
                "配置当前仓库的 Git 提交身份",
                format!("姓名 {name}\n邮箱 {email}\n作用范围 当前项目的 Git 本地配置"),
            )),
            Self::Stage { paths, .. } => Some(("将列出的文件加入 Git 暂存区", paths.join("\n"))),
            Self::Unstage { paths, .. } => Some((
                "从 Git 暂存区移出列出的文件",
                format!("保留工作树文件\n\n{}", paths.join("\n")),
            )),
            Self::Commit { paths, message, .. } => Some((
                "提交当前已审查的 Git 暂存内容",
                format!(
                    "{message}\n\n{}",
                    paths
                        .as_ref()
                        .map(|paths| paths.join("\n"))
                        .unwrap_or_default()
                ),
            )),
            Self::CreateBranch {
                branch, switch_to, ..
            } => Some((
                if *switch_to {
                    "创建并切换 Git 分支"
                } else {
                    "创建 Git 分支"
                },
                format!("从当前 HEAD 创建 {branch}"),
            )),
            Self::SwitchBranch { branch, .. } => Some((
                "切换 Git 分支",
                format!("目标分支 {branch}\n保留工作树改动"),
            )),
            Self::AddRemote {
                remote, repository, ..
            } => Some((
                "添加 GitHub 远端",
                format!("{remote} → github.com/{repository}"),
            )),
            Self::SetRemote {
                remote, repository, ..
            } => Some((
                "更新 GitHub 远端地址",
                format!("{remote} → github.com/{repository}"),
            )),
            Self::Fetch {
                remote,
                repository,
                branch,
                account,
                ..
            }
            | Self::Pull {
                remote,
                repository,
                branch,
                account,
                ..
            } => Some((
                if matches!(self, Self::Pull { .. }) {
                    "快进更新当前 Git 分支"
                } else {
                    "获取指定 GitHub 分支"
                },
                format!("{remote} → github.com/{repository}\n分支 {branch}\nGitHub 账户 {account}"),
            )),
            Self::Push {
                remote,
                repository,
                branch,
                account,
                head,
                set_upstream,
                ..
            } => Some((
                "推送当前分支的 Git 提交",
                format!(
                    "{remote} → github.com/{repository}\n分支 {branch}\n提交 {head}\nGitHub 账户 {account}{}",
                    if *set_upstream {
                        "\n在推送核验后设置上游"
                    } else {
                        ""
                    }
                ),
            )),
            _ => None,
        }
    }
}

fn tool_error(code: &str) -> AppErrorDto {
    let message = match code {
        "git_missing" => "当前 WSL 发行版未找到 /usr/bin/git",
        "not_repository" => "所选目录是普通目录，请先按用户意图初始化 Git",
        "already_repository" => "所选目录已经初始化 Git",
        "parent_repository" => "上级目录已有 Git 仓库，请选中其根目录",
        "external_metadata" => "Git 元数据包含外部链接，请选择元数据位于本目录的完整工作树",
        "unsupported_config" => "仓库包含该工具暂不支持的 Git 配置",
        "invalid_path" => "暂存路径包含目录或符号链接，请选择文件的真实相对路径",
        "state_changed" => "分支或暂存区已变化，请重新核对状态和差异",
        "staged_overlap" => "目标已有暂存内容，请先审查现有暂存差异",
        "other_staged_changes" => "列出的文件与现有暂存区不同，已停止提交",
        "identity_required" => {
            "此仓库缺少可用的提交姓名或邮箱。用户已提供时，调用 configureIdentity 配置当前仓库，再读取状态继续提交。"
        }
        "config_changed" => "Git 配置已变化或正在被写入，请重新读取仓库状态",
        "nothing_staged" => "暂存区没有可提交的改动",
        "branch_missing" => "找不到指定的本地分支，请先查看分支列表",
        "branch_exists" => "指定的本地分支已存在，请查看分支列表后切换",
        "switch_conflict" => "Git 无法安全切换分支，请检查工作树改动和正在进行的 Git 操作",
        "branch_unborn" => "仓库尚无提交，请先创建首个提交再从当前 HEAD 创建分支",
        "remote_missing" => "当前项目没有所指定的远端，请查看状态或按用户要求添加远端",
        "push_url_override" => "该远端有独立的推送地址。请先确认其用途，本次保留原推送目标。",
        "fetch_failed" => "无法获取指定远端分支，请核对连接状态、访问权限和分支名称",
        "remote_branch_missing" => "指定的 GitHub 分支不存在",
        "pull_dirty" => "当前分支有暂存或未暂存改动，请先处理后再快进",
        "non_fast_forward" => "本地和远端分支已经分叉，请先核对两侧历史",
        "pull_failed" => "快进未完成，请查看工作树状态及目标提交",
        "sensitive_staged" => "暂存区包含未获准提交的路径，请先用 unstage 处理，再重新审查暂存区",
        "signing_required" => "仓库或当前 WSL 用户要求签名提交，专用 Git 工具暂不支持签名",
        "operation_in_progress" => "当前处于分离 HEAD 或 Git 历史操作中，请先核对仓库状态",
        "remote_exists" => "同名远端已经存在",
        "remote_changed" => "分支、提交或推送仓库与已确认目标不同",
        "account_changed" => "当前 GitHub CLI 账户与已确认账户不同",
        "gh_missing" => "当前 WSL 发行版未找到 /usr/bin/gh",
        "gh_auth_unverified" => "无法验证当前 WSL GitHub CLI 账户，请检查登录和网络",
        "gh_read_failed" => "GitHub CLI 未能读取指定对象，请核对当前账户的仓库访问权限及对象编号",
        "timeout" | "push_unverified" => "Git 操作未取得结果，请先读取目标状态核对",
        "push_rejected" => "GitHub 未更新目标分支，请核对远端分支、权限和分支规则",
        "cancelled" => return AppErrorDto::new("ai.cancelled", "Git 操作已取消"),
        "output_limit" | "unsupported_index" => "Git 仓库元数据超出本次检查的范围",
        "path_unavailable" => "无法在 WSL 中定位所选目录",
        _ => "Git 操作失败，请检查所选目录和 Git 状态",
    };
    AppErrorDto::new(format!("ai.project_git.{code}"), message)
}

async fn exchange(request: &Value, cancellation: &CancellationToken) -> AppResult<Value> {
    #[cfg(windows)]
    let mut routed = request.clone();
    #[cfg(windows)]
    let request = &mut routed;
    let _permit = task_shell::command_slot(cancellation).await?;
    #[cfg(windows)]
    let mut command = {
        let root = std::env::var_os("SystemRoot").ok_or_else(unavailable)?;
        let mut command = Command::new(std::path::PathBuf::from(root).join("System32/wsl.exe"));
        command.creation_flags(0x08000000);
        let path = std::path::Path::new(request["root"].as_str().ok_or_else(invalid)?);
        if let Some(unc) = crate::modules::windows_path::normalize_wsl_unc_path(path) {
            let mut parts = unc.to_str().ok_or_else(invalid)?.split('\\').skip(3);
            let distro = parts.next().ok_or_else(invalid)?;
            let dirs: Vec<_> = parts.collect();
            if distro.starts_with('-') || dirs.iter().any(|p| matches!(*p, "." | "..")) {
                return Err(invalid());
            }
            command.args(["--distribution", distro]);
            request["root"] = json!(format!("/{}", dirs.join("/")));
        }
        command.args(["--cd", "/", "--exec", "/usr/bin/python3"]);
        command
    };
    #[cfg(not(windows))]
    let mut command = Command::new("/usr/bin/python3");
    command.args(["-I", "-c", "import sys; exec(sys.argv[1])", WORKER]);
    #[cfg(all(test, target_os = "linux"))]
    if let Some(fixture) = test_remote::for_project(request["root"].as_str().unwrap_or_default()) {
        command = Command::new("/usr/bin/python3");
        command.args([
            "-I",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../test/fixtures/agent-git/simulated_remote.py"
            ),
        ]);
        command.arg(fixture);
    }
    let mut child = command
        .env_remove("WSLENV")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| unavailable())?;
    let mut input = child.stdin.take().ok_or_else(unavailable)?;
    let mut output = child
        .stdout
        .take()
        .ok_or_else(unavailable)?
        .take(MAX_REPLY + 1);
    let mut bytes = request.to_string().into_bytes();
    bytes.push(b'\n');
    let deadline = if matches!(
        request["action"].as_str(),
        Some("push" | "fetch" | "pull" | "remoteStatus")
    ) {
        43
    } else {
        18
    };
    let received = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(tool_error("cancelled")),
        received = tokio::time::timeout(Duration::from_secs(deadline), async {
            input.write_all(&bytes).await?;
            let mut response = Vec::new();
            output.read_to_end(&mut response).await?;
            Ok::<_, std::io::Error>(response)
        }) => received.map_err(|_| tool_error("timeout")).and_then(|result| result.map_err(|_| unavailable())),
    };
    // Closing the request pipe signals the WSL helper to kill its subprocess group.
    drop(input);
    drop(output);
    match tokio::time::timeout(Duration::from_secs(3), child.wait()).await {
        Ok(Ok(status)) if status.success() || received.is_err() => {}
        Ok(_) => return Err(unavailable()),
        Err(_) => {
            child.kill().await.map_err(|_| unavailable())?;
            return Err(tool_error("timeout"));
        }
    }
    let received = received?;
    if received.len() as u64 > MAX_REPLY {
        return Err(tool_error("output_limit"));
    }
    let mut reply: Value = serde_json::from_slice(&received).map_err(|_| unavailable())?;
    if let Some(code) = reply["error"].as_str() {
        return Err(tool_error(code));
    }
    if !reply["result"].is_object() {
        return Err(unavailable());
    }
    Ok(reply["result"].take())
}

pub(super) async fn dispatch(
    scope: &Scope<'_>,
    id: &str,
    mut request: Value,
    staging: bool,
    permission: AgentCommandPermission,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<Value> {
    let action: Action = serde_json::from_value(request.clone()).map_err(|_| invalid())?;
    action.validate()?;
    let project = scope.project.ok_or_else(invalid)?;
    let root = project.directory().to_str().ok_or_else(invalid)?;
    let mut confirmation = action.confirmation();
    if confirmation.is_some() && (staging || !project.writable_mount("project")) {
        return Err(AppErrorDto::new(
            "ai.agent_tool_not_allowed",
            "请先完成候选变更验证并确认项目可写",
        ));
    }
    scope.store.verify_owner(true).await?;
    request["root"] = json!(root);
    if let Action::Commit {
        paths: None,
        expected_state,
        ..
    } = &action
    {
        let status = exchange(
            &json!({"action":"status", "root": root}),
            scope.cancellation,
        )
        .await?;
        if status["state"].as_str() != Some(expected_state) {
            return Err(tool_error("state_changed"));
        }
        let paths: Vec<String> =
            serde_json::from_value(status["staged"].clone()).map_err(|_| unavailable())?;
        if paths.is_empty() {
            return Err(tool_error("nothing_staged"));
        }
        if paths
            .iter()
            .any(|p| super::projects::check_review_path(p).is_err())
        {
            return Err(tool_error("sensitive_staged"));
        }
        if let Some((_, details)) = &mut confirmation {
            details.push_str(&format!(
                "共 {} 个暂存路径\n{}",
                paths.len(),
                paths.join("\n")
            ));
        }
    }
    let Some((title, details)) = confirmation else {
        return exchange(&request, scope.cancellation).await;
    };
    if let Some((output, failed)) = scope
        .store
        .begin_project_git_operation(id, &request)
        .await?
    {
        if failed {
            let (code, message): (String, String) =
                serde_json::from_str(&output).map_err(|_| unavailable())?;
            return Err(AppErrorDto::new(code, message));
        }
        return serde_json::from_str(&output).map_err(|_| unavailable());
    }
    let result = if confirm(
        permission,
        title,
        format!("项目 {root}\n\n{details}"),
        scope.cancellation,
        on_event,
    )
    .await?
    {
        scope.store.verify_owner(true).await?;
        exchange(&request, scope.cancellation).await
    } else {
        Err(AppErrorDto::new(
            "ai.project_git_declined",
            "本次 Git 操作未获确认",
        ))
    };
    if !result.as_ref().is_err_and(|error| {
        matches!(
            error.code.as_str(),
            "ai.project_git.timeout"
                | "ai.project_git.push_unverified"
                | "ai.cancelled"
                | "ai.project_git_unavailable"
        )
    }) {
        let (output, failed) = match &result {
            Ok(value) => (value.to_string(), false),
            Err(error) => (json!([error.code, error.message]).to_string(), true),
        };
        scope.store.finish_operation(id, &output, failed).await?;
    }
    result
}

pub(super) async fn confirm(
    permission: AgentCommandPermission,
    title: &str,
    details: String,
    cancellation: &CancellationToken,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<bool> {
    approve_operation(permission, cancellation, on_event, || {
        QuestionSession::project_git(title, details)
    })
    .await
}

#[cfg(all(test, target_os = "linux"))]
pub(super) mod test_remote {
    use std::path::{Path, PathBuf};

    static PROJECTS: parking_lot::Mutex<Vec<(PathBuf, PathBuf)>> =
        parking_lot::Mutex::new(Vec::new());

    pub(crate) struct Binding(PathBuf);

    impl Binding {
        pub(crate) fn new(project: &Path, remote: &Path) -> Self {
            let project = project.canonicalize().unwrap();
            let remote = remote.canonicalize().unwrap();
            let mut projects = PROJECTS.lock();
            assert!(!projects.iter().any(|(path, _)| path == &project));
            projects.push((project.clone(), remote));
            Self(project)
        }
    }

    impl Drop for Binding {
        fn drop(&mut self) {
            PROJECTS.lock().retain(|(path, _)| path != &self.0);
        }
    }

    pub(super) fn for_project(project: &str) -> Option<PathBuf> {
        PROJECTS
            .lock()
            .iter()
            .find_map(|(path, remote)| (path == Path::new(project)).then(|| remote.clone()))
    }
}

#[cfg(all(test, windows))]
#[tokio::test]
#[ignore = "requires WSL git fixture"]
async fn wsl_git_status_aliases() {
    let root = std::env::var("TOOLBOX_TEST_WSL_PARENT").unwrap();
    for path in [
        root.clone(),
        root.replace("wsl$", "wsl.localhost"),
        root.replacen(r"\\", r"\\?\UNC\", 1),
    ] {
        let response = exchange(
            &json!({"root":path,"action":"status"}),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(response["kind"], "repository");
        assert_eq!(response["branch"], "fixture");
    }
}
