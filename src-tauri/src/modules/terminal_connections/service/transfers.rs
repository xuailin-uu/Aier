use super::super::TerminalTransferProtocol;
use super::*;
use serde::Serialize;
use specta::Type;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TerminalTransferStatus {
    Picking,
    Running,
    Stopping,
    Completed { location: String },
    Cancelled,
    Failed { error: AppErrorDto },
}

impl TerminalTransferStatus {
    fn active(&self) -> bool {
        matches!(self, Self::Picking | Self::Running | Self::Stopping)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalTransferSnapshot {
    pub session_id: String,
    pub transfer_id: String,
    pub sequence: u32,
    pub protocol: TerminalTransferProtocol,
    pub receive: bool,
    // Preserve the protocol's u64 byte count through JavaScript.
    pub bytes: String,
    pub status: TerminalTransferStatus,
}

struct Subscriber {
    id: uuid::Uuid,
    channel: Channel<TerminalTransferSnapshot>,
}

struct Progress {
    snapshot: TerminalTransferSnapshot,
    subscriber: Option<Subscriber>,
}

// One record per live SSH session. A completed result is retained until the
// next explicit start or session close. No transfer is inferred from a path.
pub(super) struct Transfer {
    protocol: TaskTracker,
    cancel: CancellationToken,
    progress: Mutex<Progress>,
}

fn stale() -> AppErrorDto {
    AppErrorDto::new("ssh.transfer_stale", "该文件传输已结束或被替换")
}

impl Transfer {
    fn start(
        session_id: &str,
        protocol: TerminalTransferProtocol,
        receive: bool,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            cancel,
            protocol: TaskTracker::new(),
            progress: Mutex::new(Progress {
                snapshot: TerminalTransferSnapshot {
                    session_id: session_id.to_owned(),
                    transfer_id: uuid::Uuid::new_v4().to_string(),
                    sequence: 1,
                    protocol,
                    receive,
                    bytes: "0".into(),
                    status: TerminalTransferStatus::Picking,
                },
                subscriber: None,
            }),
        }
    }

    // A picker still awaiting consent belongs to the native dialog. A
    // selected protocol belongs to this SSH session until its result and
    // registry cleanup have settled, including cancellation and disconnect.
    pub(super) async fn drain(&self) {
        self.protocol.close();
        self.protocol.wait().await;
    }

    pub(super) fn active(&self) -> bool {
        self.progress.lock().snapshot.status.active()
    }

    fn snapshot(&self) -> TerminalTransferSnapshot {
        self.progress.lock().snapshot.clone()
    }

    fn subscribe(
        &self,
        id: uuid::Uuid,
        channel: Channel<TerminalTransferSnapshot>,
    ) -> TerminalTransferSnapshot {
        let mut progress = self.progress.lock();
        // Install and read at the same watermark. One notification per arm
        // coalesces intermediate counts while the client is slow or sleeping.
        if progress.snapshot.status.active() {
            progress.subscriber = Some(Subscriber { id, channel });
        }
        progress.snapshot.clone()
    }

    fn unsubscribe(&self, id: uuid::Uuid) {
        let mut progress = self.progress.lock();
        if progress.subscriber.as_ref().is_some_and(|s| s.id == id) {
            progress.subscriber = None;
        }
    }

    fn update(&self, apply: impl FnOnce(&mut TerminalTransferSnapshot)) {
        let mut progress = self.progress.lock();
        if !progress.snapshot.status.active() {
            return;
        }
        let previous = progress.snapshot.status.clone();
        let bytes = progress.snapshot.bytes.clone();
        apply(&mut progress.snapshot);
        if progress.snapshot.status == previous && bytes == progress.snapshot.bytes {
            return;
        }
        progress.snapshot.sequence += 1;
        if let Some(subscriber) = progress.subscriber.take() {
            let snapshot = progress.snapshot.clone();
            drop(progress);
            // The session channel owns the PTY. Failure of this passive view
            // cannot send CAN to the peer or terminate a file operation.
            let _ = subscriber.channel.send(snapshot);
        }
    }

    fn request_stop(&self) {
        self.cancel.cancel();
        self.update(|snapshot| snapshot.status = TerminalTransferStatus::Stopping);
    }

    fn progress(&self, bytes: u64) {
        self.update(|snapshot| {
            if snapshot.status != TerminalTransferStatus::Stopping {
                snapshot.status = TerminalTransferStatus::Running;
            }
            snapshot.bytes = bytes.to_string();
        });
    }

    fn finish(&self, result: AppResult<Option<String>>) -> TaskState {
        let (status, state) = match result {
            Ok(Some(location)) => (
                TerminalTransferStatus::Completed { location },
                TaskState::Completed,
            ),
            Ok(None) => (TerminalTransferStatus::Cancelled, TaskState::Cancelled),
            Err(error) if error.code == "ssh.transfer_cancelled" => {
                (TerminalTransferStatus::Cancelled, TaskState::Cancelled)
            }
            Err(error) => (TerminalTransferStatus::Failed { error }, TaskState::Failed),
        };
        self.update(|snapshot| snapshot.status = status);
        state
    }
}

impl TerminalConnectionService {
    fn transfer(&self, session_id: &str, transfer_id: &str) -> AppResult<Arc<Transfer>> {
        let session = self.remote_session(session_id)?;
        session
            .transfer
            .lock()
            .as_ref()
            .filter(|job| job.progress.lock().snapshot.transfer_id == transfer_id)
            .cloned()
            .ok_or_else(stale)
    }

    pub fn get_terminal_transfer(
        &self,
        session_id: &str,
    ) -> AppResult<Option<TerminalTransferSnapshot>> {
        let session = self.remote_session(session_id)?;
        Ok(session.transfer.lock().as_ref().map(|t| t.snapshot()))
    }

    pub fn subscribe_terminal_transfer(
        &self,
        session_id: &str,
        transfer_id: &str,
        subscription_id: &str,
        channel: Channel<TerminalTransferSnapshot>,
    ) -> AppResult<TerminalTransferSnapshot> {
        let id = uuid::Uuid::parse_str(subscription_id).map_err(|_| stale())?;
        Ok(self
            .transfer(session_id, transfer_id)?
            .subscribe(id, channel))
    }

    pub fn unsubscribe_terminal_transfer(
        &self,
        session_id: &str,
        transfer_id: &str,
        subscription_id: &str,
    ) -> AppResult<()> {
        let id = uuid::Uuid::parse_str(subscription_id).map_err(|_| stale())?;
        if let Ok(transfer) = self.transfer(session_id, transfer_id) {
            transfer.unsubscribe(id);
        }
        Ok(())
    }

    pub fn cancel_terminal_transfer(&self, session_id: &str, transfer_id: &str) -> AppResult<()> {
        self.transfer(session_id, transfer_id)?.request_stop();
        Ok(())
    }

    pub fn transfer_terminal_file(
        &self,
        id: &str,
        protocol: TerminalTransferProtocol,
        receive: bool,
    ) -> AppResult<TerminalTransferSnapshot> {
        let owner = self.0.transfer_tasks.token();
        let session = self.remote_session(id)?;
        let mut slot = session.transfer.lock();
        if self.0.stopped.is_cancelled()
            || session.commands.is_closed()
            || session.cancellation.is_cancelled()
            || session.finished.load(Ordering::Acquire)
        {
            return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
        }
        if slot.as_ref().is_some_and(|job| job.active()) {
            return Err(AppErrorDto::new(
                "ssh.transfer_busy",
                "当前终端正在传输文件",
            ));
        }
        let transfer = Arc::new(Transfer::start(
            id,
            protocol,
            receive,
            session.cancellation.child_token(),
        ));
        let initial = transfer.snapshot();
        *slot = Some(transfer.clone());
        drop(slot);
        let service = self.clone();
        let picker = self.0.tasks.register(id, "terminal-transfer-picker");
        tokio::spawn(async move {
            let _owner = owner;
            // Keep native selection protected. Commit to the hosted operation
            // only after the existing picker has authorized a local location.
            let selected = if receive {
                service.pick_local_folder("选择接收文件的保存目录").await
            } else {
                service.pick_local_file("选择要发送的本地文件").await
            };
            let _protocol = transfer.protocol.token();
            if picker.cancellation.is_cancelled()
                || transfer.cancel.is_cancelled()
                || transfer.protocol.is_closed()
            {
                let state = transfer.finish(Ok(None));
                service.0.tasks.set_state(&picker.id, state);
                service.0.tasks.remove(&picker.id);
                return;
            }
            let path = match selected {
                Ok(Some(path)) => path,
                result => {
                    let state = transfer.finish(result.map(|_| None));
                    service.0.tasks.set_state(&picker.id, state);
                    service.0.tasks.remove(&picker.id);
                    return;
                }
            };
            let snapshot = transfer.snapshot();
            let task = service.0.tasks.register_hosted_id(
                snapshot.transfer_id,
                &snapshot.session_id,
                "terminal-transfer",
            );
            service.0.tasks.set_state(&task.id, TaskState::Running);
            service.0.tasks.set_state(&picker.id, TaskState::Completed);
            service.0.tasks.remove(&picker.id);
            let (done, mut result) = tokio::sync::oneshot::channel();
            let progress = transfer.clone();
            let job = ssh::modem::Job {
                path,
                protocol,
                receive,
                blocking: service.0.blocking.clone(),
                progress: Box::new(move |bytes| progress.progress(bytes)),
                cancel: transfer.cancel.clone(),
                done,
            };
            let outcome = match service
                .send_terminal_command(&snapshot.session_id, SshTerminalCommand::Transfer(job))
            {
                Err(error) => Err(error),
                Ok(()) => {
                    let closed = |_| AppErrorDto::new("terminal.closed", "传输过程中 SSH 已断开");
                    tokio::select! {
                        biased;
                        response = &mut result => response.map_err(closed).and_then(|value| value),
                        _ = tokio::time::sleep(REMOTE_TRANSFER_TIMEOUT) => {
                            transfer.request_stop();
                            match result.await {
                                Ok(Ok(location)) => Ok(location),
                                Ok(Err(error)) if error.code == "ssh.transfer_partial" => Err(error),
                                _ => Err(AppErrorDto::new("ssh.transfer_timeout", "远程文件操作超时")),
                            }
                        }
                        _ = task.cancellation.cancelled() => {
                            transfer.request_stop();
                            result.await.map_err(closed).and_then(|value| value)
                        }
                        _ = service.0.stopped.cancelled() => {
                            transfer.request_stop();
                            result.await.map_err(closed).and_then(|value| value)
                        }
                    }
                }
            };
            let state = transfer.finish(outcome.map(Some));
            service.0.tasks.set_state(&task.id, state);
            service.0.tasks.remove(&task.id);
        });
        Ok(initial)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn started() -> Transfer {
        Transfer::start(
            "session",
            TerminalTransferProtocol::Ymodem,
            true,
            CancellationToken::new(),
        )
    }

    fn count_into(count: Arc<AtomicU32>) -> Channel<TerminalTransferSnapshot> {
        Channel::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
    }

    #[test]
    fn lost_progress_view_never_requests_modem_cancellation() {
        let job = started();
        let before = job.subscribe(
            uuid::Uuid::new_v4(),
            Channel::new(|_| Err(tauri::Error::Io(std::io::Error::other("closed view")))),
        );
        job.progress(1024);
        assert!(!job.cancel.is_cancelled());
        job.progress(2048);
        job.finish(Ok(Some("received.bin".into())));
        let after = job.snapshot();
        assert_eq!(after.transfer_id, before.transfer_id);
        assert_eq!(after.sequence, before.sequence + 3);
        assert_eq!(after.bytes, "2048");
        assert!(matches!(
            after.status,
            TerminalTransferStatus::Completed { .. }
        ));
        assert!(!job.active());
        job.progress(1);
        job.request_stop();
        assert_eq!(job.snapshot(), after);
    }

    #[test]
    fn reattachment_is_atomic_and_stale_detach_does_not_silence_new_view() {
        let job = started();
        let deliveries = Arc::new(AtomicU32::new(0));
        let old = uuid::Uuid::new_v4();
        let new = uuid::Uuid::new_v4();
        job.subscribe(old, count_into(deliveries.clone()));
        job.unsubscribe(old);
        job.progress(1);
        assert_eq!(deliveries.load(Ordering::Relaxed), 0);
        let snapshot = job.subscribe(new, count_into(deliveries.clone()));
        assert_eq!(snapshot.bytes, "1");
        job.unsubscribe(old);
        for i in 2..1030 {
            job.progress(i);
        }
        assert_eq!(deliveries.load(Ordering::Relaxed), 1);
        let last = job.subscribe(new, count_into(deliveries.clone()));
        assert_eq!(last.bytes, "1029");
        assert!(last.sequence > snapshot.sequence);
        job.finish(Ok(None));
        assert_eq!(deliveries.load(Ordering::Relaxed), 2);
        assert_eq!(job.snapshot().status, TerminalTransferStatus::Cancelled);
    }

    #[test]
    fn cancellation_waits_for_the_protocol_and_cannot_affect_a_new_generation() {
        let previous = started();
        previous.progress(512);
        previous.request_stop();
        assert!(previous.active());
        assert!(previous.cancel.is_cancelled());
        let stopping = previous.snapshot();
        previous.request_stop();
        assert_eq!(stopping, previous.snapshot());
        previous.progress(1024);
        assert_eq!(previous.snapshot().status, TerminalTransferStatus::Stopping);
        previous.finish(Err(AppErrorDto::new("ssh.transfer_cancelled", "已取消")));
        let next = started();
        assert_ne!(next.snapshot().transfer_id, previous.snapshot().transfer_id);
        previous.request_stop();
        assert!(!next.cancel.is_cancelled());
        assert_eq!(next.snapshot().status, TerminalTransferStatus::Picking);
    }

    #[test]
    fn real_link_failure_remains_terminal_and_retains_the_last_confirmed_position() {
        let job = started();
        job.progress(1_u64 << 54);
        let error = AppErrorDto::new("terminal.closed", "SSH 已断开");
        job.finish(Err(error.clone()));
        let late = job.subscribe(uuid::Uuid::new_v4(), Channel::new(|_| Ok(())));
        assert_eq!(late.status, TerminalTransferStatus::Failed { error });
        assert_eq!(late.bytes, (1_u64 << 54).to_string());
        assert!(!job.active());
    }

    #[tokio::test]
    async fn terminal_close_joins_the_protocol_and_rejects_late_picker_results() {
        let transfer = started();
        let owner = transfer.protocol.token();
        let close = transfer.drain();
        tokio::pin!(close);
        tokio::select! {
            biased;
            _ = &mut close => panic!("protocol still owned"),
            _ = tokio::task::yield_now() => {}
        }
        assert!(transfer.protocol.is_closed());
        drop(owner);
        close.await;
        transfer.drain().await;
        assert!(transfer.protocol.is_closed());
        assert!(transfer.protocol.is_empty());
    }
}
