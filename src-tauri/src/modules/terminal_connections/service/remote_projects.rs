use super::TerminalConnectionService;
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ssh::{self, SharedSshSession, SshTransport},
    modules::terminal_assets::TerminalAssetTarget,
    tasks::TaskState,
};
use parking_lot::Mutex;
use russh::{
    ChannelMsg,
    keys::{HashAlg, PublicKey},
};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DIRECTORY_OUTPUT_BYTES: usize = 1024 * 1024;
const COMMAND_PREVIEW_BYTES: usize = 32 * 1024;
const RECEIPT_CAPACITY: usize = 64;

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
    pub async fn remote_project_connections(&self) -> AppResult<Vec<RemoteProjectConnection>> {
        let repository = self.0.repository.clone();
        self.blocking(move || {
            let mut connections = Vec::new();
            for asset in repository.list()?.assets {
                if let TerminalAssetTarget::Ssh {
                    host,
                    port,
                    username,
                    ..
                } = asset.input.target
                {
                    connections.push(RemoteProjectConnection {
                        asset_id: asset.id,
                        label: asset.input.name,
                        host,
                        port,
                        username,
                        current_directory: None,
                    });
                }
            }
            connections.sort_by(|a, b| (&a.label, &a.asset_id).cmp(&(&b.label, &b.asset_id)));
            Ok(connections)
        })
        .await
    }

    // Test and bind with the asset's own authentication, without opening a PTY.
    // For an existing project, recheck the exact prepared snapshot before dialing.
    async fn asset_channel(
        &self,
        asset_id: &str,
        expected: Option<&RemoteProjectBinding>,
        cancel: &CancellationToken,
        caller: &CancellationToken,
    ) -> AppResult<(RemoteProjectBinding, ProjectChannel)> {
        let repository = self.0.repository.clone();
        let id = asset_id.to_owned();
        let prepared = self
            .blocking(move || repository.prepare_ssh_asset(&id))
            .await?;
        if let Some(previous) = expected
            && (previous.host != prepared.host
                || previous.port != prepared.port
                || previous.username != prepared.username
                || previous.host_key_fingerprint != prepared.host_key_fingerprint)
        {
            return Err(remote_error(
                "remote_source_changed",
                "SSH 主机、用户或指纹已改变，请重新绑定项目",
            ));
        }
        let mut source = RemoteProjectBinding {
            asset_id: asset_id.to_owned(),
            host: prepared.host.clone(),
            port: prepared.port,
            username: prepared.username.clone(),
            directory: String::new(),
            host_key_fingerprint: prepared.host_key_fingerprint.clone(),
            host_public_key: String::new(),
        };
        let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
        let token = cancel.child_token();
        let connect = ssh::open_ssh_transport(prepared, deadline, &token);
        tokio::pin!(connect);
        let transport = tokio::select! {
            biased;
            _ = self.0.stopped.cancelled() => { token.cancel(); connect.await }
            _ = caller.cancelled() => { token.cancel(); connect.await }
            result = &mut connect => result,
        }?;
        let opened = async {
            source.host_public_key = transport.verified_host_key.clone().ok_or_else(|| {
                remote_error("host_key_untrusted", "SSH 未提供已核验的主机公钥")
            })?;
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(ssh::cancelled()),
                _ = caller.cancelled() => Err(ssh::cancelled()),
                _ = self.0.stopped.cancelled() => Err(ssh::cancelled()),
                result = tokio::time::timeout_at(deadline, transport.session.channel_open_session()) =>
                    result.map_err(|_| ssh::timed_out())?.map_err(|_| remote_error("session_rejected", "服务器拒绝创建 SSH 项目通道")),
            }
        }.await;
        match opened {
            Ok(channel) => Ok((
                source,
                ProjectChannel {
                    channel,
                    owned: Some(transport),
                },
            )),
            Err(error) => {
                transport.close().await?;
                Err(error)
            }
        }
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
        let directory = request.directory.unwrap_or_else(|| ".".into());
        self.browse_remote_source(request.asset_id, directory)
            .await
            .map(|(_, listing)| listing)
    }

    async fn browse_remote_source(
        &self,
        asset_id: String,
        directory: String,
    ) -> AppResult<(RemoteProjectBinding, RemoteProjectDirectoryListing)> {
        if directory.is_empty() || directory.contains('\0') {
            return Err(invalid_directory());
        }
        let permit = self.remote_project_permit()?;
        let task = self.0.tasks.register(&asset_id, "ssh-project-browse");
        let cancel = task.cancellation.clone();
        self.0.tasks.set_state(&task.id, TaskState::Running);
        let service = self.clone();
        self.0
            .remote_project_tasks
            .spawn(async move {
                let _permit = permit;
                let result = service
                    .list_remote_directories(&asset_id, &directory, &cancel)
                    .await;
                service.finish_remote_project_task(&task.id, result.is_ok(), cancel.is_cancelled());
                result
            })
            .await
            .map_err(|_| remote_error("remote_worker_failed", "SSH 项目任务异常结束"))?
    }

    async fn list_remote_directories(
        &self,
        asset_id: &str,
        directory: &str,
        cancel: &CancellationToken,
    ) -> AppResult<(RemoteProjectBinding, RemoteProjectDirectoryListing)> {
        let (mut source, channel) = self.asset_channel(asset_id, None, cancel, cancel).await?;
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
        let output = channel
            .capture(
                shell,
                cancel,
                &self.0.stopped,
                cancel,
                CONNECT_TIMEOUT,
                DIRECTORY_OUTPUT_BYTES,
            )
            .await
            .map_err(CaptureError::connection_error)?;
        match output.code {
            Some(71) => return Err(invalid_directory()),
            Some(0) => {}
            _ => return Err(connection_failure()),
        }
        let listing = parse_directory_listing(output.stdout)?;
        source.directory = listing.directory.clone();
        Ok((source, listing))
    }

    pub async fn bind_remote_project(
        &self,
        asset_id: &str,
        directory: &str,
    ) -> AppResult<RemoteProjectBinding> {
        if !directory.starts_with('/') {
            return Err(invalid_directory());
        }
        let (source, _) = self
            .browse_remote_source(asset_id.to_owned(), directory.into())
            .await?;
        if source.directory != directory {
            return Err(remote_error(
                "remote_directory_changed",
                "远程目录已改变，请重新选择",
            ));
        }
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
        let channel = self.bound_channel(binding, cancel, cancel).await?;
        let arguments = [&[binding.directory.as_str(), directory], extra].concat();
        let invocation = shell_invocation(&format!("{SCOPED_DIRECTORY}\n{script}"), &arguments);
        let output = channel
            .capture(
                invocation,
                cancel,
                &self.0.stopped,
                cancel,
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
            _ => Err(connection_failure()),
        }
    }

    // A new exec channel never shares the terminal's PTY, cwd or stdin.
    fn project_session(&self, binding: &RemoteProjectBinding) -> Option<SharedSshSession> {
        self.0
            .sessions
            .lock()
            .values()
            .find(|s| {
                s.asset_id == binding.asset_id
                    && s.host == binding.host
                    && s.port == binding.port
                    && s.username == binding.username
                    && s.host_key_fingerprint == binding.host_key_fingerprint
                    && s.verified_host_key.as_deref() == Some(&binding.host_public_key)
                    && !s.cancellation.is_cancelled()
                    && !s.ssh_session.is_closed()
            })
            .map(|s| s.ssh_session.clone())
    }

    async fn bound_channel(
        &self,
        binding: &RemoteProjectBinding,
        cancel: &CancellationToken,
        turn_cancel: &CancellationToken,
    ) -> AppResult<ProjectChannel> {
        // A stale handle may still look open. Only opening a channel can fall back:
        // no exec request or command bytes have been sent at this point.
        let channel = if let Some(session) = self.project_session(binding) {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(CaptureError::Cancelled.connection_error()),
                _ = turn_cancel.cancelled() => return Err(CaptureError::Cancelled.connection_error()),
                _ = self.0.stopped.cancelled() => return Err(CaptureError::Cancelled.connection_error()),
                opened = tokio::time::timeout(CONNECT_TIMEOUT, session.channel_open_session()) =>
                    opened.map_err(|_| CaptureError::TimedOut.connection_error())?.ok(),
            }
        } else {
            None
        };
        if let Some(channel) = channel {
            return Ok(ProjectChannel {
                channel,
                owned: None,
            });
        }
        self.asset_channel(&binding.asset_id, Some(binding), cancel, turn_cancel)
            .await
            .map(|(_, channel)| channel)
    }

    async fn execute_remote_project(
        &self,
        binding: &RemoteProjectBinding,
        invocation: RemoteInvocation,
        operation_id: String,
        cancel: &CancellationToken,
        turn_cancel: &CancellationToken,
    ) -> AppResult<RemoteProjectCommandResult> {
        let started = Instant::now();
        self.verify_remote_asset(binding).await?;
        let channel = self.bound_channel(binding, cancel, turn_cancel).await?;
        let reused = channel.owned.is_none();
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
        let output = channel
            .capture(
                script,
                cancel,
                &self.0.stopped,
                turn_cancel,
                remote_deadline,
                COMMAND_PREVIEW_BYTES,
            )
            .await;
        let first_output_ms = output
            .as_ref()
            .ok()
            .and_then(|out| {
                [out.stdout.first, out.stderr.first]
                    .into_iter()
                    .flatten()
                    .min()
            })
            .map(|first| first.duration_since(started).as_millis() as u64);
        tracing::info!(target: "ai_agent::diagnostics", %operation_id, reused, first_output_ms,
            elapsed_ms = started.elapsed().as_millis() as u64, "SSH project command");
        match output {
            Ok(output) => interpret_receipt(output, operation_id, &marker),
            // Once an exec request may have been sent, transport errors never authorize replay.
            Err(error) => Ok(RemoteProjectCommandResult::ExecutionUnknown {
                operation_id,
                reason: error.unknown_reason(),
            }),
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

fn connection_failure() -> AppErrorDto {
    remote_error(
        "remote_io_failed",
        "SSH 远程目录读取失败，请检查目录权限和远端 Shell",
    )
}

#[derive(Debug)]
enum CaptureError {
    Cleanup,
    TimedOut,
    Cancelled,
    Io,
}

impl CaptureError {
    fn connection_error(self) -> AppErrorDto {
        match self {
            Self::Cleanup => remote_error("cleanup_failed", "SSH 项目连接未能及时释放"),
            Self::TimedOut => remote_error("remote_timeout", "SSH 连接或目录读取超时"),
            Self::Cancelled => remote_error("cancelled", "SSH 操作已取消"),
            Self::Io => remote_error("remote_io_failed", "无法读取 SSH 连接结果"),
        }
    }

    fn unknown_reason(&self) -> RemoteExecutionUnknownReason {
        match self {
            Self::TimedOut => RemoteExecutionUnknownReason::TimedOut,
            Self::Cancelled => RemoteExecutionUnknownReason::Cancelled,
            Self::Cleanup | Self::Io => RemoteExecutionUnknownReason::ConnectionLost,
        }
    }
}

#[derive(Default)]
struct Captured {
    head: Vec<u8>,
    tail: Vec<u8>,
    truncated: bool,
    first: Option<Instant>,
}

impl Captured {
    fn push(&mut self, bytes: &[u8], capacity: usize) {
        const TAIL_BYTES: usize = 128;
        if bytes.is_empty() {
            return;
        }
        self.first.get_or_insert_with(Instant::now);
        let room = capacity.saturating_sub(self.head.len()).min(bytes.len());
        self.head.extend_from_slice(&bytes[..room]);
        self.truncated |= room < bytes.len();
        // Keep the exit marker even when the displayed stderr prefix is full.
        let tail = &bytes[bytes.len().saturating_sub(TAIL_BYTES)..];
        self.tail
            .drain(..(self.tail.len() + tail.len()).saturating_sub(TAIL_BYTES));
        self.tail.extend_from_slice(tail);
    }
}

#[derive(Default)]
struct SshOutput {
    code: Option<i32>,
    stdout: Captured,
    stderr: Captured,
}

struct ProjectChannel {
    channel: russh::Channel<russh::client::Msg>,
    owned: Option<SshTransport>,
}

impl ProjectChannel {
    async fn capture(
        self,
        mut script: String,
        cancel: &CancellationToken,
        stop: &CancellationToken,
        caller: &CancellationToken,
        timeout: Duration,
        capacity: usize,
    ) -> Result<SshOutput, CaptureError> {
        let (mut reader, writer) = self.channel.split();
        let collect = async {
            writer
                .exec(true, "sh -s")
                .await
                .map_err(|_| CaptureError::Io)?;
            loop {
                match reader.wait().await {
                    Some(ChannelMsg::Success) => break,
                    Some(ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::Eof) | None => {
                        return Err(CaptureError::Io);
                    }
                    _ => {}
                }
            }
            script.push('\n');
            let send = async {
                writer.data_bytes(script.into_bytes()).await?;
                writer.eof().await
            };
            tokio::pin!(send);
            let mut sent = false;
            let mut output = SshOutput::default();
            loop {
                // Drain output while sending, including early exits that stop reading stdin.
                let msg = tokio::select! {
                    result = &mut send, if !sent => {
                        result.map_err(|_| CaptureError::Io)?;
                        sent = true;
                        continue;
                    }
                    msg = reader.wait() => msg,
                };
                match msg {
                    Some(ChannelMsg::Data { data }) => output.stdout.push(&data, capacity),
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        output.stderr.push(&data, capacity)
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        output.code = i32::try_from(exit_status).ok()
                    }
                    Some(ChannelMsg::Close) | None => return Ok(output),
                    Some(ChannelMsg::Failure) => return Err(CaptureError::Io),
                    _ => {}
                }
            }
        };
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(CaptureError::Cancelled),
            _ = stop.cancelled() => Err(CaptureError::Cancelled),
            _ = caller.cancelled() => Err(CaptureError::Cancelled),
            result = tokio::time::timeout(timeout, collect) => result.unwrap_or(Err(CaptureError::TimedOut)),
        };
        if result.is_err() {
            drop(reader);
            let _ = tokio::time::timeout(CONNECT_TIMEOUT, writer.close()).await;
        }
        if let Some(transport) = self.owned
            && transport.close().await.is_err()
        {
            // A completed command must retain its receipt even on cleanup failure.
            if result.as_ref().is_ok_and(|output| output.code.is_some()) {
                tracing::warn!("SSH project connection cleanup timed out after command completion");
            } else {
                return Err(CaptureError::Cleanup);
            }
        }
        result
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
