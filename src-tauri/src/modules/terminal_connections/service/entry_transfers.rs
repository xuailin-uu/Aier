use super::*;
use crate::modules::file_browser::FileBrowserService;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalEntryTransferRequest {
    pub session_id: String,
    pub transfer_id: String,
    pub local_ref: String,
    pub remote_path: String,
    pub upload: bool,
    pub is_directory: bool,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalEntryControlRequest {
    pub session_id: String,
    pub transfer_id: String,
    pub action: TerminalEntryAction,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TerminalEntryAction {
    Pause,
    Resume,
    Cancel,
    Ack,
}

#[derive(Default, Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalEntryProgress {
    pub done_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalEntryTransferResult {
    pub done_bytes: u64,
    pub output_path: String,
}

#[derive(Default)]
struct ProgressWindow {
    latest: TerminalEntryProgress,
    in_flight: bool,
    pending: bool,
}

pub(super) struct EntryTransfer {
    id: Uuid,
    cancel: CancellationToken,
    paused: watch::Sender<bool>,
    channel: Channel<TerminalEntryProgress>,
    progress: Mutex<ProgressWindow>,
    worker: TaskTracker,
}

fn stale() -> AppErrorDto {
    AppErrorDto::new("ssh.transfer_stale", "文件传输已结束或不存在")
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::new("ssh.transfer_cancelled", "文件传输已取消")
}

fn is_cancelled(error: &AppErrorDto) -> bool {
    matches!(
        error.code.as_str(),
        "ssh.transfer_cancelled" | "ssh.transfer_cancelled_cleanup_pending"
    )
}

impl EntryTransfer {
    fn new(id: Uuid, cancel: CancellationToken, channel: Channel<TerminalEntryProgress>) -> Self {
        Self {
            id,
            cancel,
            paused: watch::channel(false).0,
            channel,
            progress: Mutex::default(),
            worker: TaskTracker::new(),
        }
    }

    fn publish(&self, update: Option<TerminalEntryProgress>) {
        let mut window = self.progress.lock();
        if let Some(update) = update {
            window.latest = update;
            window.pending = true;
        } else {
            window.in_flight = false;
        }
        if !window.in_flight && window.pending {
            window.in_flight = true;
            window.pending = false;
            let latest = window.latest;
            drop(window);
            let _ = self.channel.send(latest);
        }
    }

    fn control(&self, request: TerminalEntryControlRequest) -> AppResult<()> {
        if Uuid::try_parse(&request.transfer_id).ok() != Some(self.id) {
            return Err(stale());
        }
        match request.action {
            TerminalEntryAction::Pause => {
                self.paused.send_replace(true);
            }
            TerminalEntryAction::Resume => {
                self.paused.send_replace(false);
            }
            TerminalEntryAction::Cancel => self.cancel.cancel(),
            TerminalEntryAction::Ack => self.publish(None),
        }
        Ok(())
    }

    pub(super) async fn stop_and_drain(&self) {
        self.cancel.cancel();
        self.worker.close();
        self.worker.wait().await;
    }
}

impl TerminalConnectionService {
    pub fn control_terminal_entry(&self, request: TerminalEntryControlRequest) -> AppResult<()> {
        let session = self.remote_session(&request.session_id)?;
        let transfer = session.entry_transfer.lock().clone().ok_or_else(stale)?;
        transfer.control(request)
    }

    pub async fn transfer_terminal_entry(
        &self,
        files: FileBrowserService,
        request: TerminalEntryTransferRequest,
        channel: Channel<TerminalEntryProgress>,
    ) -> AppResult<TerminalEntryTransferResult> {
        let owner = self.0.transfer_tasks.token();
        let session = self.remote_session(&request.session_id)?;
        let id = Uuid::try_parse(&request.transfer_id).map_err(|_| stale())?;
        let job = Arc::new(EntryTransfer::new(
            id,
            session.cancellation.child_token(),
            channel,
        ));
        let worker = job.worker.token();
        {
            let mut slot = session.entry_transfer.lock();
            if self.0.stopped.is_cancelled()
                || session.commands.is_closed()
                || job.cancel.is_cancelled()
            {
                return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
            }
            if slot.is_some() {
                return Err(AppErrorDto::new(
                    "ssh.transfer_busy",
                    "当前连接已有文件传输任务",
                ));
            }
            *slot = Some(job.clone());
        }
        let service = self.clone();
        tokio::spawn(async move {
            let (_owner, _worker) = (owner, worker);
            let task = service.0.tasks.register(&session.id, "terminal-entry-transfer");
            service.0.tasks.set_state(&task.id, TaskState::Running);
            job.publish(Some(TerminalEntryProgress::default()));
            let operation = service.run_entry_transfer(&session, &job, files, request);
            tokio::pin!(operation);
            let outcome = tokio::select! {
                biased;
                result = &mut operation => result,
                timed_out = async {
                    tokio::select! {
                        _ = task.cancellation.cancelled() => false,
                        _ = service.0.stopped.cancelled() => false,
                        _ = job.cancel.cancelled() => false,
                        _ = tokio::time::sleep(REMOTE_TRANSFER_TIMEOUT) => true,
                    }
                } => {
                    job.cancel.cancel();
                    match tokio::time::timeout(Duration::from_secs(3), operation).await {
                        Ok(Err(error)) if timed_out && is_cancelled(&error) => {
                            let message = if error.code == "ssh.transfer_cancelled_cleanup_pending" {
                                "远程文件操作超时，暂存目录可能仍需清理"
                            } else {
                                "远程文件操作超时"
                            };
                            Err(AppErrorDto::new("ssh.transfer_timeout", message))
                        }
                        Ok(result) => result,
                        Err(_) => Err(AppErrorDto::new("ssh.transfer_partial", "未能确认传输清理结果，请检查目标目录")),
                    }
                }
            };
            let state = match &outcome {
                Ok(_) => TaskState::Completed,
                Err(error) if is_cancelled(error) => TaskState::Cancelled,
                Err(_) => TaskState::Failed,
            };
            service.0.tasks.set_state(&task.id, state);
            service.0.tasks.remove(&task.id);
            session.entry_transfer.lock().take();
            outcome.map(|output_path| TerminalEntryTransferResult {
                done_bytes: job.progress.lock().latest.done_bytes,
                output_path,
            })
        }).await.map_err(|_| AppErrorDto::new("ssh.transfer_failed", "文件传输任务中断"))?
    }

    async fn run_entry_transfer(
        &self,
        session: &SshTerminalSession,
        job: &Arc<EntryTransfer>,
        files: FileBrowserService,
        request: TerminalEntryTransferRequest,
    ) -> AppResult<String> {
        let permit = tokio::select! {
            biased;
            _ = job.cancel.cancelled() => return Err(cancelled()),
            permit = self.0.remote_file_slots.clone().acquire_owned() => permit.map_err(|_| cancelled())?,
        };
        let path = self
            .blocking(move || {
                files.terminal_transfer_path(
                    &request.local_ref,
                    request.upload,
                    request.is_directory,
                )
            })
            .await?;
        let observer = job.clone();
        let progress =
            ssh::TransferProgress::new(job.paused.subscribe(), move |done_bytes, total_bytes| {
                observer.publish(Some(TerminalEntryProgress {
                    done_bytes,
                    total_bytes,
                }));
            })
            .with_slot(permit);
        ssh::transfer_between(
            &session.ssh_session,
            &path,
            &request.remote_path,
            request.upload,
            request.is_directory,
            &job.cancel,
            &progress,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(id: Uuid, action: TerminalEntryAction) -> TerminalEntryControlRequest {
        TerminalEntryControlRequest {
            session_id: "ssh-session".into(),
            transfer_id: id.to_string(),
            action,
        }
    }

    #[test]
    fn entry_transfer_coalesces_pending_progress_until_ack() {
        let id = Uuid::new_v4();
        let received = Arc::new(Mutex::new(Vec::new()));
        let events = received.clone();
        let channel = Channel::new(move |message| {
            events
                .lock()
                .push(message.deserialize::<serde_json::Value>().unwrap());
            Ok(())
        });
        let job = EntryTransfer::new(id, CancellationToken::new(), channel);
        for done_bytes in 0..=1000 {
            job.publish(Some(TerminalEntryProgress {
                done_bytes,
                total_bytes: Some(1000),
            }));
        }
        assert_eq!(received.lock().len(), 1);
        job.control(control(id, TerminalEntryAction::Ack)).unwrap();
        job.control(control(id, TerminalEntryAction::Ack)).unwrap();
        assert_eq!(
            *received.lock(),
            vec![
                serde_json::json!({"doneBytes":0,"totalBytes":1000}),
                serde_json::json!({"doneBytes":1000,"totalBytes":1000}),
            ]
        );
    }

    #[tokio::test]
    async fn entry_transfer_remembers_early_pause_and_ignores_stale_controls() {
        let id = Uuid::new_v4();
        let job = EntryTransfer::new(id, CancellationToken::new(), Channel::new(|_| Ok(())));
        job.control(control(id, TerminalEntryAction::Pause))
            .unwrap();
        let pause = job.paused.subscribe();
        assert!(*pause.borrow());
        assert_eq!(
            job.control(control(Uuid::new_v4(), TerminalEntryAction::Cancel))
                .unwrap_err()
                .code,
            "ssh.transfer_stale"
        );
        assert!(!job.cancel.is_cancelled());
        job.control(control(id, TerminalEntryAction::Resume))
            .unwrap();
        assert!(!*pause.borrow());
        job.control(control(id, TerminalEntryAction::Cancel))
            .unwrap();
        assert!(job.cancel.is_cancelled());
        job.stop_and_drain().await;
    }

    #[tokio::test]
    async fn entry_transfer_close_waits_for_cleanup_even_without_progress_consumer() {
        let job = EntryTransfer::new(
            Uuid::new_v4(),
            CancellationToken::new(),
            Channel::new(|_| Err(tauri::Error::Io(std::io::Error::other("closed view")))),
        );
        let worker = job.worker.token();
        job.publish(Some(TerminalEntryProgress::default()));
        assert!(!job.cancel.is_cancelled());
        let drain = job.stop_and_drain();
        tokio::pin!(drain);
        tokio::select! {
            biased;
            _ = &mut drain => panic!("worker still active"),
            _ = tokio::task::yield_now() => {}
        }
        assert!(job.cancel.is_cancelled());
        drop(worker);
        drain.await;
    }
}
