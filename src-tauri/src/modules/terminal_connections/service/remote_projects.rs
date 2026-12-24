use super::TerminalConnectionService;
use crate::{
    error::{AppErrorDto, AppResult},
    modules::terminal_assets::TerminalAssetTarget,
    tasks::TaskState,
};
use parking_lot::Mutex;
use russh::keys::{HashAlg, PublicKey};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{collections::VecDeque, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DIRECTORY_OUTPUT_BYTES: usize = 1024 * 1024;
const COMMAND_PREVIEW_BYTES: usize = 32 * 1024;
const RECEIPT_CAPACITY: usize = 64;
const HOST_KEY_ALIAS: &str = "aier-remote-project";

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProjectConnection {
    pub asset_id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub current_directory: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteProjectDirectoriesRequest {
    pub asset_id: String,
    pub directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProjectDirectoryListing {
    pub directory: String,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteProjectBinding {
    pub asset_id: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub directory: String,
    pub host_key_fingerprint: String,
    pub host_public_key: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RemoteProjectPermission {
    Account,
}

#[derive(Debug, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    tag = "operation",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RemoteProjectCommand {
    Run {
        operation_id: String,
        command: String,
        directory: Option<String>,
        username: Option<String>,
        group: Option<String>,
        permission: Option<RemoteProjectPermission>,
        timeout_ms: Option<u32>,
        background: bool,
    },
    Status {
        operation_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    rename_all = "camelCase",
    tag = "status",
    rename_all_fields = "camelCase"
)]
pub enum RemoteProjectCommandResult {
    Running {
        operation_id: String,
    },
    Completed {
        operation_id: String,
        exit_code: i32,
        stdout: String,
        stderr: String,
        output_truncated: bool,
    },
    ExecutionUnknown {
        operation_id: String,
        reason: RemoteExecutionUnknownReason,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RemoteExecutionUnknownReason {
    ConnectionLost,
    TimedOut,
    Cancelled,
}

struct RemoteProjectJob {
    owner: String,
    scope: RemoteProjectBinding,
    operation_id: String,
    result: watch::Receiver<AppResult<RemoteProjectCommandResult>>,
}

#[derive(Default)]
pub(super) struct RemoteProjectJobs(Mutex<VecDeque<RemoteProjectJob>>);

impl RemoteProjectJobs {
    fn find(
        jobs: &VecDeque<RemoteProjectJob>,
        owner: &str,
        scope: &RemoteProjectBinding,
        id: &str,
    ) -> Option<watch::Receiver<AppResult<RemoteProjectCommandResult>>> {
        jobs.iter()
            .find(|job| job.owner == owner && job.scope == *scope && job.operation_id == id)
            .map(|job| job.result.clone())
    }
}

fn remote_error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(format!("ssh.{code}"), message)
}

fn invalid_directory() -> AppErrorDto {
    remote_error("remote_directory_invalid", "远程目录无效或不可访问")
}

impl TerminalConnectionService {
    pub fn remote_project_connections(&self) -> Vec<RemoteProjectConnection> {
        let mut connections: Vec<_> = self
            .0
            .sessions
            .lock()
            .values()
            .filter(|session| {
                !session.cancellation.is_cancelled() && session.verified_host_key.is_some()
            })
            .map(|session| RemoteProjectConnection {
                asset_id: session.asset_id.clone(),
                label: format!("{}@{}", session.username, session.host),
                host: session.host.clone(),
                port: session.port,
                username: session.username.clone(),
                current_directory: session.cwd.read().clone(),
            })
            .collect();
        connections.sort_by(|left, right| {
            (
                &left.label,
                left.port,
                &left.asset_id,
                &left.current_directory,
            )
                .cmp(&(
                    &right.label,
                    right.port,
                    &right.asset_id,
                    &right.current_directory,
                ))
        });
        connections.dedup_by(|left, right| left.asset_id == right.asset_id);
        connections
    }

    fn remote_project_source(
        &self,
        asset_id: &str,
    ) -> AppResult<(RemoteProjectBinding, Option<String>)> {
        let sessions = self.0.sessions.lock();
        let session = sessions
            .values()
            .filter(|session| session.asset_id == asset_id && !session.cancellation.is_cancelled())
            .min_by(|left, right| left.id.cmp(&right.id))
            .ok_or_else(|| {
                remote_error(
                    "remote_source_missing",
                    "该终端 SSH 连接已关闭，请重新连接后选择",
                )
            })?;
        let host_public_key = session
            .verified_host_key
            .clone()
            .ok_or_else(|| remote_error("host_key_untrusted", "SSH 终端未提供已核验的主机公钥"))?;
        Ok((
            RemoteProjectBinding {
                asset_id: session.asset_id.clone(),
                host: session.host.clone(),
                port: session.port,
                username: session.username.clone(),
                directory: String::new(),
                host_key_fingerprint: session.host_key_fingerprint.clone(),
                host_public_key,
            },
            session.cwd.read().clone(),
        ))
    }

    async fn verify_remote_asset(&self, binding: &RemoteProjectBinding) -> AppResult<()> {
        let repository = self.0.repository.clone();
        let binding = binding.clone();
        self.blocking(move || {
            let selected = repository
                .list()?
                .assets
                .into_iter()
                .find(|asset| asset.id == binding.asset_id);
            let Some(selected) = selected else {
                return Err(remote_error(
                    "remote_source_missing",
                    "SSH 连接配置已删除，请重新绑定项目",
                ));
            };
            if selected
                .input
                .expires_at
                .as_deref()
                .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
                .is_some_and(|expires| expires <= chrono::Utc::now())
            {
                return Err(remote_error(
                    "remote_source_expired",
                    "SSH 连接配置已过期，请更新后重试",
                ));
            }
            let TerminalAssetTarget::Ssh {
                host,
                port,
                username,
                host_key_fingerprint,
                ..
            } = selected.input.target
            else {
                return Err(remote_error(
                    "remote_source_changed",
                    "SSH 连接类型已改变，请重新绑定项目",
                ));
            };
            if (
                host.as_str(),
                port,
                username.as_str(),
                host_key_fingerprint.as_deref(),
            ) != (
                binding.host.as_str(),
                binding.port,
                binding.username.as_str(),
                Some(binding.host_key_fingerprint.as_str()),
            ) {
                return Err(remote_error(
                    "remote_source_changed",
                    "SSH 主机、用户或指纹已改变，请重新绑定项目",
                ));
            }
            let public = PublicKey::from_openssh(&binding.host_public_key)
                .map_err(|_| remote_error("host_key_untrusted", "远程项目主机公钥无效"))?;
            if public.fingerprint(HashAlg::Sha256).to_string() != binding.host_key_fingerprint {
                return Err(remote_error(
                    "host_key_untrusted",
                    "远程项目主机公钥与已确认指纹不符",
                ));
            }
            Ok(())
        })
        .await
    }

    pub async fn remote_project_directories(
        &self,
        request: RemoteProjectDirectoriesRequest,
    ) -> AppResult<RemoteProjectDirectoryListing> {
        let (source, current) = self.remote_project_source(&request.asset_id)?;
        let directory = request.directory.or(current).unwrap_or_else(|| ".".into());
        self.browse_remote_source(source, directory).await
    }

    async fn browse_remote_source(
        &self,
        source: RemoteProjectBinding,
        directory: String,
    ) -> AppResult<RemoteProjectDirectoryListing> {
        let permit = self.remote_project_permit()?;
        let task = self
            .0
            .tasks
            .register(&source.asset_id, "ssh-project-browse");
        let cancel = task.cancellation.clone();
        self.0.tasks.set_state(&task.id, TaskState::Running);
        let service = self.clone();
        self.0
            .remote_project_tasks
            .spawn(async move {
                let _permit = permit;
                let result = service
                    .list_remote_directories(&source, &directory, &cancel)
                    .await;
                service.finish_remote_project_task(&task.id, result.is_ok(), cancel.is_cancelled());
                result
            })
            .await
            .map_err(|_| remote_error("remote_worker_failed", "SSH 项目任务异常结束"))?
    }

    async fn list_remote_directories(
        &self,
        source: &RemoteProjectBinding,
        directory: &str,
        cancel: &CancellationToken,
    ) -> AppResult<RemoteProjectDirectoryListing> {
        if directory.is_empty() || directory.contains('\0') {
            return Err(invalid_directory());
        }
        self.verify_remote_asset(source).await?;
        let known_hosts = self.known_hosts(source).await?;
        let shell = shell_invocation(
            r#"CDPATH= cd -P -- "$1" || exit 71
[ -r "$PWD" ] && [ -x "$PWD" ] || exit 71
printf '%s\000' "$PWD"
for directory in "$PWD"/* "$PWD"/.[!.]* "$PWD"/..?*; do
    if [ -d "$directory" ]; then
        printf '%s\000' "${directory##*/}"
    fi
done"#,
            &[directory],
        );
        let output = capture(
            openssh(source, &known_hosts.path().join("hosts"))?.arg("sh -s"),
            Some(&shell),
            cancel,
            &self.0.stopped,
            None,
            CONNECT_TIMEOUT,
            DIRECTORY_OUTPUT_BYTES,
        )
        .await
        .map_err(CaptureError::connection_error)?;
        match output.code {
            Some(71) => return Err(invalid_directory()),
            Some(0) => {}
            _ => return Err(connection_failure(&output.stderr.head)),
        }
        parse_directory_listing(output.stdout)
    }

    pub async fn bind_remote_project(
        &self,
        asset_id: &str,
        directory: &str,
    ) -> AppResult<RemoteProjectBinding> {
        let (mut source, _) = self.remote_project_source(asset_id)?;
        if !directory.starts_with('/') {
            return Err(invalid_directory());
        }
        let listing = self
            .browse_remote_source(source.clone(), directory.into())
            .await?;
        source.directory = listing.directory;
        Ok(source)
    }

    pub async fn run_remote_project(
        &self,
        owner: &str,
        binding: &RemoteProjectBinding,
        request: RemoteProjectCommand,
        cancellation: CancellationToken,
    ) -> AppResult<RemoteProjectCommandResult> {
        let operation_id = match &request {
            RemoteProjectCommand::Run { operation_id, .. }
            | RemoteProjectCommand::Status { operation_id } => operation_id,
        };
        let id = Uuid::parse_str(operation_id)
            .map_err(|_| remote_error("remote_operation_invalid", "远程操作标识无效"))?
            .to_string();
        let observe_only = matches!(
            &request,
            RemoteProjectCommand::Status { .. }
                | RemoteProjectCommand::Run {
                    background: true,
                    ..
                }
        );
        let mut receipt = {
            let mut jobs = self.0.remote_project_jobs.0.lock();
            if let Some(receipt) = RemoteProjectJobs::find(&jobs, owner, binding, &id) {
                receipt
            } else {
                let RemoteProjectCommand::Run {
                    command,
                    directory,
                    username,
                    group,
                    permission,
                    timeout_ms,
                    background,
                    ..
                } = request
                else {
                    return Err(remote_error(
                        "remote_operation_unknown",
                        "无法确认这项远程操作的状态，请勿自动重新执行",
                    ));
                };
                let invocation = RemoteInvocation::new(
                    binding, command, directory, username, group, permission, timeout_ms,
                )?;
                let permit = self.remote_project_permit()?;
                if cancellation.is_cancelled() {
                    return Err(CaptureError::Cancelled.connection_error());
                }
                if jobs.len() == RECEIPT_CAPACITY {
                    if let Some(index) = jobs.iter().position(|job| {
                        !matches!(
                            *job.result.borrow(),
                            Ok(RemoteProjectCommandResult::Running { .. })
                        )
                    }) {
                        jobs.remove(index);
                    } else {
                        return Err(
                            remote_error("remote_busy", "远程操作繁忙，请稍后重试").retryable()
                        );
                    }
                }
                let (sender, receiver) = watch::channel(Ok(RemoteProjectCommandResult::Running {
                    operation_id: id.clone(),
                }));
                jobs.push_back(RemoteProjectJob {
                    owner: owner.into(),
                    scope: binding.clone(),
                    operation_id: id.clone(),
                    result: receiver.clone(),
                });
                let task = self.0.tasks.register(owner, "ssh-project-command");
                self.0.tasks.set_state(&task.id, TaskState::Running);
                let service = self.clone();
                let binding = binding.clone();
                let task_cancel = task.cancellation.clone();
                self.0.remote_project_tasks.spawn(async move {
                    let _permit = permit;
                    let result = service
                        .execute_remote_project(
                            &binding,
                            invocation,
                            id,
                            &task_cancel,
                            &cancellation,
                        )
                        .await;
                    let completed = matches!(
                        result,
                        Ok(RemoteProjectCommandResult::Completed { exit_code: 0, .. })
                    );
                    service.finish_remote_project_task(
                        &task.id,
                        completed,
                        task_cancel.is_cancelled() || cancellation.is_cancelled(),
                    );
                    let _ = sender.send_replace(result);
                });
                if background {
                    return receiver.borrow().clone();
                }
                receiver
            }
        };
        if observe_only {
            return receipt.borrow().clone();
        }
        loop {
            let state = receipt.borrow_and_update().clone();
            if !matches!(state, Ok(RemoteProjectCommandResult::Running { .. })) {
                return state;
            }
            if receipt.changed().await.is_err() {
                return Err(remote_error(
                    "remote_operation_unknown",
                    "远程操作回执丢失，请勿自动重新执行",
                ));
            }
        }
    }

    fn remote_project_permit(&self) -> AppResult<tokio::sync::OwnedSemaphorePermit> {
        if self.0.stopped.is_cancelled() {
            return Err(CaptureError::Cancelled.connection_error());
        }
        self.0
            .remote_command_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| remote_error("remote_busy", "远程操作繁忙，请稍后重试").retryable())
    }

    fn finish_remote_project_task(&self, id: &str, success: bool, cancelled: bool) {
        let state = if success {
            TaskState::Completed
        } else if cancelled {
            TaskState::Cancelled
        } else {
            TaskState::Failed
        };
        self.0.tasks.set_state(id, state);
        self.0.tasks.remove(id);
    }

    async fn known_hosts(&self, binding: &RemoteProjectBinding) -> AppResult<tempfile::TempDir> {
        let root = self.0.repository.remote_project_runtime_directory();
        // Use the exact public key that the terminal verified. Strip any key comment.
        let public = PublicKey::from_openssh(&binding.host_public_key)
            .map_err(|_| remote_error("host_key_untrusted", "远程项目主机公钥无效"))?;
        let encoded = public
            .to_openssh()
            .map_err(|_| remote_error("host_key_untrusted", "无法编码远程主机公钥"))?;
        let key = encoded
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        self.blocking(move || {
            let storage_error =
                |_| remote_error("known_hosts_failed", "无法写入远程项目的主机公钥文件");
            std::fs::create_dir_all(&root).map_err(storage_error)?;
            let known_hosts = tempfile::tempdir_in(root).map_err(storage_error)?;
            std::fs::write(
                known_hosts.path().join("hosts"),
                format!("{HOST_KEY_ALIAS} {key}\n"),
            )
            .map_err(storage_error)?;
            Ok(known_hosts)
        })
        .await
    }

    pub async fn list_remote_reference(
        &self,
        binding: &RemoteProjectBinding,
        path: &str,
        after: Option<&str>,
        cancel: &CancellationToken,
    ) -> AppResult<RemoteReferenceDirectoryPage> {
        const PAGE_ENTRIES: usize = 64;
        validate_reference_path(path, true)?;
        if after.is_some_and(|name| name.is_empty() || name.contains(['/', '\0'])) {
            return Err(invalid_directory());
        }
        let script = r#"command -v bash >/dev/null && command -v find >/dev/null && command -v sort >/dev/null || exit 73
unset BASH_ENV ENV
export LC_ALL=C
bash --noprofile --norc -c '
    set -o pipefail
    left=$2
    while IFS= read -r -d "" name; do
        [ -n "$name" ] || exit 0
        [[ "$name" > "$1" && ! -L "./$name" ]] || continue
        if [ -d "./$name" ]; then
            kind=d
        elif [ -f "./$name" ]; then
            kind=f
        else
            continue
        fi
        printf "%s\000%s\000" "$name" "$kind"
        (( --left != 0 )) || exit 0
    done < <(find -P . -mindepth 1 -maxdepth 1 \( -type f -o -type d \) -printf "%f\000" | sort -z && printf "\000")
    exit 74
' aier-list "$3" "$4""#;
        let path = if path.is_empty() { "." } else { path };
        let captured = self
            .capture_reference(
                binding,
                path,
                script,
                &[after.unwrap_or_default(), &(PAGE_ENTRIES + 1).to_string()],
                cancel,
                DIRECTORY_OUTPUT_BYTES,
            )
            .await?;
        decode_reference_directory_page(captured, PAGE_ENTRIES)
    }

    pub async fn read_remote_reference(
        &self,
        binding: &RemoteProjectBinding,
        path: &str,
        offset: u64,
        cancel: &CancellationToken,
    ) -> AppResult<RemoteReferenceTextPage> {
        const PAGE_BYTES: usize = 4096;
        validate_reference_path(path, false)?;
        let (parent, name) = path.rsplit_once('/').unwrap_or((".", path));
        let script = r#"[ ! -L "./$3" ] && [ -f "./$3" ] || exit 71
command -v dd >/dev/null || exit 73
dd if="./$3" iflag=nofollow,nonblock,skip_bytes,count_bytes skip="$4" count="$5" status=none"#;
        let page = self
            .capture_reference(
                binding,
                parent,
                script,
                &[name, &offset.to_string(), &(PAGE_BYTES + 4).to_string()],
                cancel,
                PAGE_BYTES + 4,
            )
            .await?;
        if page.head.contains(&0) {
            return Err(remote_error(
                "remote_reference_not_text",
                "远程引用仅支持读取 UTF-8 文本",
            ));
        }
        let available = match std::str::from_utf8(&page.head) {
            Ok(text) => text,
            Err(error) if error.error_len().is_none() && page.head.len() == PAGE_BYTES + 4 => {
                std::str::from_utf8(&page.head[..error.valid_up_to()])
                    .map_err(|_| invalid_directory())?
            }
            Err(_) => {
                return Err(remote_error(
                    "remote_reference_not_text",
                    "远程引用仅支持读取 UTF-8 文本",
                ));
            }
        };
        let end = available.floor_char_boundary(PAGE_BYTES.min(available.len()));
        let next_offset = (end < page.head.len()).then_some(offset.saturating_add(end as u64));
        Ok(RemoteReferenceTextPage {
            text: available[..end].to_owned(),
            next_offset,
        })
    }

    async fn capture_reference(
        &self,
        binding: &RemoteProjectBinding,
        directory: &str,
        script: &str,
        extra: &[&str],
        cancel: &CancellationToken,
        capacity: usize,
    ) -> AppResult<Captured> {
        let _permit = self.remote_project_permit()?;
        self.verify_remote_asset(binding).await?;
        let known_hosts = self.known_hosts(binding).await?;
        let arguments = [&[binding.directory.as_str(), directory], extra].concat();
        let invocation = shell_invocation(&format!("{SCOPED_DIRECTORY}\n{script}"), &arguments);
        let output = capture(
            openssh(binding, &known_hosts.path().join("hosts"))?.arg("sh -s"),
            Some(&invocation),
            cancel,
            &self.0.stopped,
            None,
            CONNECT_TIMEOUT,
            capacity,
        )
        .await
        .map_err(CaptureError::connection_error)?;
        match output.code {
            Some(0) => Ok(output.stdout),
            Some(1 | 71) => Err(remote_error(
                "remote_reference_scope_denied",
                "远程路径不可读取、是符号链接或超出项目范围",
            )),
            Some(73) => Err(remote_error(
                "remote_shell_unavailable",
                "远程服务器缺少所需的 Bash/GNU 文件读取工具",
            )),
            Some(74) => Err(invalid_directory()),
            _ => Err(connection_failure(&output.stderr.head)),
        }
    }

    async fn execute_remote_project(
        &self,
        binding: &RemoteProjectBinding,
        invocation: RemoteInvocation,
        operation_id: String,
        cancel: &CancellationToken,
        turn_cancel: &CancellationToken,
    ) -> AppResult<RemoteProjectCommandResult> {
        self.verify_remote_asset(binding).await?;
        let known_hosts = self.known_hosts(binding).await?;
        let host_file = known_hosts.path().join("hosts");
        let connected = capture(
            openssh(binding, &host_file)?.arg("true"),
            None,
            cancel,
            &self.0.stopped,
            Some(turn_cancel),
            CONNECT_TIMEOUT,
            COMMAND_PREVIEW_BYTES,
        )
        .await
        .map_err(CaptureError::connection_error)?;
        if connected.code != Some(0) {
            return Err(connection_failure(&connected.stderr.head));
        }
        if cancel.is_cancelled() || turn_cancel.is_cancelled() || self.0.stopped.is_cancelled() {
            return Err(CaptureError::Cancelled.connection_error());
        }
        let marker = loop {
            let marker = format!("__aier_{}_exit__", Uuid::new_v4().simple());
            if !invocation.command.contains(&marker) {
                break marker;
            }
        };
        let script = invocation.script(binding, &marker);
        let remote_deadline = CONNECT_TIMEOUT
            + Duration::from_millis(invocation.timeout_ms.into())
            + Duration::from_secs(2);
        let mut command = openssh(binding, &known_hosts.path().join("hosts"))?;
        let output = capture(
            command.arg("sh -s"),
            Some(&script),
            cancel,
            &self.0.stopped,
            Some(turn_cancel),
            remote_deadline,
            COMMAND_PREVIEW_BYTES,
        )
        .await;
        match output {
            Ok(output) => interpret_receipt(output, operation_id, &marker),
            Err(error) => match error {
                CaptureError::Unavailable => Err(error.connection_error()),
                CaptureError::TimedOut | CaptureError::Cancelled | CaptureError::Io => {
                    Ok(RemoteProjectCommandResult::ExecutionUnknown {
                        operation_id,
                        reason: error.unknown_reason(),
                    })
                }
            },
        }
    }
}

#[derive(Debug)]
pub struct RemoteReferenceTextPage {
    pub text: String,
    pub next_offset: Option<u64>,
}

#[derive(Debug)]
pub struct RemoteReferenceDirectoryEntry {
    pub name: String,
    pub is_directory: bool,
}

#[derive(Debug)]
pub struct RemoteReferenceDirectoryPage {
    pub entries: Vec<RemoteReferenceDirectoryEntry>,
    pub next_after: Option<String>,
}

fn decode_reference_directory_page(
    captured: Captured,
    entries_per_page: usize,
) -> AppResult<RemoteReferenceDirectoryPage> {
    if captured.truncated {
        return Err(remote_error(
            "remote_directory_output_limit",
            "远程目录分页回执超过读取容量",
        ));
    }
    let mut entries = Vec::new();
    if !captured.head.is_empty() {
        let bytes = captured
            .head
            .strip_suffix(&[0])
            .ok_or_else(invalid_directory)?;
        let mut records = bytes.split(|byte| *byte == 0);
        while let Some(record) = records.next() {
            let name = std::str::from_utf8(record).map_err(|_| invalid_directory())?;
            let is_directory = match records.next() {
                Some(b"d") => true,
                Some(b"f") => false,
                _ => return Err(invalid_directory()),
            };
            entries.push(RemoteReferenceDirectoryEntry {
                name: name.into(),
                is_directory,
            });
        }
    }
    let has_next = entries.len() > entries_per_page;
    entries.truncate(entries_per_page);
    let next_after = if has_next {
        entries.last().map(|entry| entry.name.clone())
    } else {
        None
    };
    Ok(RemoteReferenceDirectoryPage {
        entries,
        next_after,
    })
}

const SCOPED_DIRECTORY: &str = r#"CDPATH= cd -P -- "$1" || exit 71
[ "$PWD" = "$1" ] || exit 71
root=$PWD
CDPATH= cd -P -- "$2" || exit 71
case "$PWD/" in "${root%/}/"*) ;; *) exit 71 ;; esac"#;

fn validate_reference_path(path: &str, root_allowed: bool) -> AppResult<()> {
    if !path.contains('\0')
        && ((root_allowed && matches!(path, "" | "."))
            || path
                .split('/')
                .all(|component| !matches!(component, "" | "." | "..")))
    {
        return Ok(());
    }
    Err(invalid_directory())
}

fn parse_directory_listing(stdout: Captured) -> AppResult<RemoteProjectDirectoryListing> {
    if stdout.truncated {
        return Err(remote_error(
            "remote_directory_output_limit",
            "远程目录列表超过读取容量，请直接填写更具体的目录",
        ));
    }
    let bytes = stdout
        .head
        .strip_suffix(&[0])
        .ok_or_else(invalid_directory)?;
    let mut records = bytes.split(|byte| *byte == 0);
    let directory = records
        .next()
        .and_then(|value| std::str::from_utf8(value).ok())
        .filter(|value| value.starts_with('/'))
        .ok_or_else(invalid_directory)?;
    let mut entries = records
        .map(|value| String::from_utf8(value.to_vec()).map_err(|_| invalid_directory()))
        .collect::<AppResult<Vec<_>>>()?;
    entries.sort_unstable();
    Ok(RemoteProjectDirectoryListing {
        directory: directory.into(),
        entries,
    })
}

struct RemoteInvocation {
    command: String,
    directory: String,
    group: String,
    timeout_ms: u32,
}

impl RemoteInvocation {
    fn new(
        binding: &RemoteProjectBinding,
        command: String,
        directory: Option<String>,
        username: Option<String>,
        group: Option<String>,
        permission: Option<RemoteProjectPermission>,
        timeout_ms: Option<u32>,
    ) -> AppResult<Self> {
        let _permission = permission.unwrap_or(RemoteProjectPermission::Account);
        if username.is_some_and(|name| name != binding.username) {
            return Err(remote_error(
                "remote_user_denied",
                "仅可使用所选 SSH 项目绑定的用户",
            ));
        }
        if command.trim().is_empty() || command.contains('\0') {
            return Err(remote_error(
                "remote_command_invalid",
                "远程命令不能为空或包含空字符",
            ));
        }
        let directory = directory.unwrap_or_else(|| ".".into());
        if directory.is_empty() || directory.contains('\0') || !binding.directory.starts_with('/') {
            return Err(invalid_directory());
        }
        let group = group.unwrap_or_default();
        if group.contains('\0') {
            return Err(remote_error("remote_group_denied", "远程用户组无效"));
        }
        let timeout_ms = timeout_ms.filter(|timeout| *timeout > 0).ok_or_else(|| {
            remote_error("remote_timeout_invalid", "远程命令未提供有效的执行时限")
        })?;
        Ok(Self {
            command,
            directory,
            group,
            timeout_ms,
        })
    }

    fn script(&self, binding: &RemoteProjectBinding, marker: &str) -> String {
        let timeout = format!("{}.{:03}s", self.timeout_ms / 1000, self.timeout_ms % 1000);
        let body_boundary = format!("{marker}_command");
        let invocation = shell_invocation(
            &format!(
                r#"{SCOPED_DIRECTORY}
[ -z "$3" ] || [ "$(id -gn)" = "$3" ] || exit 72
command -v bash >/dev/null && command -v timeout >/dev/null && [ -d /dev/fd ] || exit 73
unset BASH_ENV ENV
timeout --kill-after=1s -- "$4" bash --noprofile --norc /dev/fd/3 3<&0 </dev/null
printf '\n%s%s\n' "$5" "$?" >&2"#
            ),
            &[
                &binding.directory,
                &self.directory,
                &self.group,
                &timeout,
                marker,
            ],
        );
        // Feed the script separately from Bash stdin and exec arguments.
        format!(
            "{invocation} <<'{body_boundary}'\n{}\n{body_boundary}",
            self.command
        )
    }
}

fn shell_invocation(script: &str, args: &[&str]) -> String {
    let words = std::iter::once(script)
        .chain(std::iter::once("aier-ssh"))
        .chain(args.iter().copied());
    let args = words
        .map(|arg| format!("'{}'", arg.replace('\'', "'\\''")))
        .collect::<Vec<_>>();
    format!("sh -c {}", args.join(" "))
}

fn openssh(binding: &RemoteProjectBinding, known_hosts: &std::path::Path) -> AppResult<Command> {
    let mut process = Command::new(openssh_executable()?);
    let path = known_hosts
        .to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%%");
    let known_hosts = format!("UserKnownHostsFile=\"{}\"", path.replace('"', "\\\""));
    let key_type = binding
        .host_public_key
        .split_whitespace()
        .next()
        .ok_or_else(|| remote_error("host_key_untrusted", "远程项目主机公钥无效"))?;
    let algorithms = match key_type {
        "ssh-rsa" => "rsa-sha2-512,rsa-sha2-256",
        "ssh-ed25519" | "ecdsa-sha2-nistp256" | "ecdsa-sha2-nistp384" | "ecdsa-sha2-nistp521" => {
            key_type
        }
        _ => {
            return Err(remote_error(
                "host_key_untrusted",
                "远程项目主机公钥算法不受支持",
            ));
        }
    };
    process.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "LogLevel=ERROR",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "GlobalKnownHostsFile=none",
        "-o",
        "UpdateHostKeys=no",
        "-o",
        "KnownHostsCommand=none",
        "-o",
        "ControlPath=none",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ForwardAgent=no",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "RemoteCommand=none",
        "-o",
        "ProxyCommand=none",
        "-o",
        "CanonicalizeHostname=no",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
        "-o",
        &format!("HostKeyAlias={HOST_KEY_ALIAS}"),
        "-o",
        &format!("HostKeyAlgorithms={algorithms}"),
        "-o",
        &known_hosts,
        "-o",
        &format!("HostName={}", binding.host.trim_matches(['[', ']'])),
        "-p",
        &binding.port.to_string(),
        "-l",
        &binding.username,
        "--",
        binding.host.trim_matches(['[', ']']),
    ]);
    #[cfg(windows)]
    process.creation_flags(0x08000000);
    Ok(process)
}

#[cfg(windows)]
fn openssh_executable() -> AppResult<PathBuf> {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .map(|root| root.join("System32").join("OpenSSH").join("ssh.exe"))
        .ok_or_else(|| CaptureError::Unavailable.connection_error())
}

#[cfg(not(windows))]
fn openssh_executable() -> AppResult<PathBuf> {
    Ok(PathBuf::from("/usr/bin/ssh"))
}

fn connection_failure(stderr: &[u8]) -> AppErrorDto {
    let stderr = String::from_utf8_lossy(stderr);
    if stderr.contains("Permission denied") {
        remote_error(
            "authentication_rejected",
            "OpenSSH 认证失败，请检查系统 OpenSSH 配置和 SSH agent",
        )
    } else if stderr.contains("Host key verification failed")
        || stderr.contains("HOST IDENTIFICATION HAS CHANGED")
    {
        remote_error("host_key_changed", "OpenSSH 未能验证终端已确认的主机公钥")
    } else {
        remote_error(
            "connect_failed",
            "OpenSSH 无法连接所选服务器，请检查地址、端口和 OpenSSH 配置",
        )
    }
}

#[derive(Debug)]
enum CaptureError {
    Unavailable,
    TimedOut,
    Cancelled,
    Io,
}

impl CaptureError {
    fn connection_error(self) -> AppErrorDto {
        match self {
            Self::Unavailable => remote_error("openssh_unavailable", "未能启动系统 OpenSSH 客户端"),
            Self::TimedOut => remote_error("remote_timeout", "SSH 连接或目录读取超时"),
            Self::Cancelled => remote_error("cancelled", "SSH 操作已取消"),
            Self::Io => remote_error("remote_io_failed", "无法读取 OpenSSH 连接结果"),
        }
    }

    fn unknown_reason(&self) -> RemoteExecutionUnknownReason {
        match self {
            Self::TimedOut => RemoteExecutionUnknownReason::TimedOut,
            Self::Cancelled => RemoteExecutionUnknownReason::Cancelled,
            Self::Unavailable | Self::Io => RemoteExecutionUnknownReason::ConnectionLost,
        }
    }
}

struct Captured {
    head: Vec<u8>,
    tail: Vec<u8>,
    truncated: bool,
}

struct SshOutput {
    code: Option<i32>,
    stdout: Captured,
    stderr: Captured,
}

async fn drain(mut stream: impl AsyncRead + Unpin, capacity: usize) -> std::io::Result<Captured> {
    const TAIL_BYTES: usize = 128;
    let mut captured = Captured {
        head: Vec::new(),
        tail: Vec::new(),
        truncated: false,
    };
    let mut bytes = [0; 8192];
    loop {
        let size = stream.read(&mut bytes).await?;
        if size == 0 {
            break;
        }
        let room = capacity.saturating_sub(captured.head.len()).min(size);
        captured.head.extend_from_slice(&bytes[..room]);
        captured.truncated |= room < size;
        if size >= TAIL_BYTES {
            captured.tail.clear();
            captured
                .tail
                .extend_from_slice(&bytes[size - TAIL_BYTES..size]);
        } else {
            let overflow = (captured.tail.len() + size).saturating_sub(TAIL_BYTES);
            captured.tail.drain(..overflow);
            captured.tail.extend_from_slice(&bytes[..size]);
        }
    }
    Ok(captured)
}

async fn capture(
    command: &mut Command,
    script: Option<&str>,
    cancel: &CancellationToken,
    stop: &CancellationToken,
    caller: Option<&CancellationToken>,
    timeout: Duration,
    capacity: usize,
) -> Result<SshOutput, CaptureError> {
    if cancel.is_cancelled()
        || stop.is_cancelled()
        || caller.is_some_and(CancellationToken::is_cancelled)
    {
        return Err(CaptureError::Cancelled);
    }
    let mut child = command
        .stdin(if script.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| CaptureError::Unavailable)?;
    let pipe = child.stdin.take();
    let stdout = child.stdout.take().ok_or(CaptureError::Io)?;
    let stderr = child.stderr.take().ok_or(CaptureError::Io)?;
    let collected = async {
        let write_input = async {
            if let (Some(mut pipe), Some(script)) = (pipe, script) {
                let sent = async {
                    pipe.write_all(script.as_bytes()).await?;
                    pipe.write_all(b"\n").await?;
                    pipe.shutdown().await
                }
                .await;
                if let Err(error) = sent
                    && error.kind() != std::io::ErrorKind::BrokenPipe
                {
                    return Err(error);
                }
            }
            Ok(())
        };
        let (status, stdout, stderr, ()) = tokio::try_join!(
            child.wait(),
            drain(stdout, capacity),
            drain(stderr, capacity),
            write_input,
        )
        .map_err(|_| CaptureError::Io)?;
        Ok(SshOutput {
            code: status.code(),
            stdout,
            stderr,
        })
    };
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(CaptureError::Cancelled),
        _ = stop.cancelled() => Err(CaptureError::Cancelled),
        _ = cancelled_if_present(caller) => Err(CaptureError::Cancelled),
        result = tokio::time::timeout(timeout, collected) => result.unwrap_or(Err(CaptureError::TimedOut)),
    };
    if result.is_err() {
        let _ = child.kill().await;
    }
    result
}

async fn cancelled_if_present(cancellation: Option<&CancellationToken>) {
    if let Some(cancellation) = cancellation {
        cancellation.cancelled().await;
    } else {
        std::future::pending::<()>().await;
    }
}

fn interpret_receipt(
    output: SshOutput,
    operation_id: String,
    marker: &str,
) -> AppResult<RemoteProjectCommandResult> {
    let tail = String::from_utf8_lossy(&output.stderr.tail);
    if let Some(exit_code) = tail
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix(marker)?.parse::<i32>().ok())
    {
        let mut stderr = String::from_utf8_lossy(&output.stderr.head).into_owned();
        if let Some(index) = stderr.rfind(&format!("\n{marker}")) {
            stderr.truncate(index);
        }
        return Ok(RemoteProjectCommandResult::Completed {
            operation_id,
            exit_code,
            stdout: String::from_utf8_lossy(&output.stdout.head).into_owned(),
            stderr,
            output_truncated: output.stdout.truncated || output.stderr.truncated,
        });
    }
    match output.code {
        Some(71) => Err(remote_error(
            "remote_scope_denied",
            "远程工作目录已变更、不可访问或超出项目目录",
        )),
        Some(72) => Err(remote_error(
            "remote_group_denied",
            "所选 SSH 用户的主用户组与请求不一致",
        )),
        Some(73) => Err(remote_error(
            "remote_shell_unavailable",
            "远程服务器需要 bash、/dev/fd 和支持 --kill-after 的 timeout",
        )),
        _ => Ok(RemoteProjectCommandResult::ExecutionUnknown {
            operation_id,
            reason: RemoteExecutionUnknownReason::ConnectionLost,
        }),
    }
}
