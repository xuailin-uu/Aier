use super::*;
use tokio::sync::{OwnedSemaphorePermit, watch};

pub(crate) struct TransferProgress {
    slot: Mutex<Option<OwnedSemaphorePermit>>,
    paused: watch::Receiver<bool>,
    report: Box<dyn Fn(u64, Option<u64>) + Send + Sync>,
}

impl TransferProgress {
    pub(crate) fn new(
        paused: watch::Receiver<bool>,
        report: impl Fn(u64, Option<u64>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            slot: Mutex::new(None),
            paused,
            report: Box::new(report),
        }
    }

    pub(crate) fn with_slot(mut self, permit: OwnedSemaphorePermit) -> Self {
        *self.slot.get_mut() = Some(permit);
        self
    }
}

pub(super) struct TransferRun<'a> {
    pub(super) cancellation: &'a CancellationToken,
    observer: Option<&'a TransferProgress>,
    total: Option<u64>,
    pub(super) done: u64,
    last_report: Instant,
}

impl<'a> TransferRun<'a> {
    pub(super) fn new(
        cancellation: &'a CancellationToken,
        observer: Option<&'a TransferProgress>,
    ) -> Self {
        Self {
            cancellation,
            observer,
            total: None,
            done: 0,
            last_report: Instant::now(),
        }
    }

    pub(super) async fn checkpoint(&self) -> AppResult<()> {
        check_transfer_cancelled(self.cancellation)?;
        if let Some(progress) = self.observer
            && *progress.paused.borrow()
        {
            let slots = progress
                .slot
                .lock()
                .take()
                .map(|permit| permit.semaphore().clone());
            let mut paused = progress.paused.clone();
            tokio::select! {
                _ = self.cancellation.cancelled() => return Err(cancelled_transfer()),
                result = paused.wait_for(|value| !*value) => {
                    result.map_err(|_| cancelled_transfer())?;
                }
            }
            if let Some(slots) = slots {
                let permit = tokio::select! {
                    _ = self.cancellation.cancelled() => return Err(cancelled_transfer()),
                    permit = slots.acquire_owned() => permit.map_err(|_| cancelled_transfer())?,
                };
                *progress.slot.lock() = Some(permit);
            }
        }
        check_transfer_cancelled(self.cancellation)
    }

    pub(super) async fn open_scp(
        &self,
        session: &SharedSshSession,
        command: &str,
    ) -> AppResult<ChannelStream<client::Msg>> {
        self.checkpoint().await?;
        tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(cancelled_transfer()),
            result = open_exec_stream(session, command, self.cancellation) => {
                self.checkpoint().await?;
                result
            }
        }
    }

    pub(super) fn start(&mut self, total: Option<u64>) {
        self.total = total;
        if let Some(progress) = self.observer {
            (progress.report)(0, total);
        }
        self.last_report = Instant::now();
    }

    pub(super) fn advance(&mut self, bytes: u64) {
        self.done += bytes;
        if let Some(progress) = self.observer
            && self.last_report.elapsed() >= Duration::from_millis(100)
        {
            (progress.report)(self.done, self.total);
            self.last_report = Instant::now();
        }
    }

    pub(super) fn file_size(&mut self, size: u64) -> AppResult<()> {
        match self.total {
            None => self.start(Some(size)),
            Some(expected) if expected != size => return Err(size_changed()),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn cleanup_error<T>(&self, result: &AppResult<T>, upload: bool) -> AppErrorDto {
        if self.observer.is_some()
            && result
                .as_ref()
                .is_err_and(|error| error.code == "ssh.transfer_cancelled")
        {
            return AppErrorDto::new(
                "ssh.transfer_cancelled_cleanup_pending",
                if upload {
                    "上传已取消，远程暂存目录可能仍需清理"
                } else {
                    "下载已取消，本地暂存目录可能仍需清理"
                },
            );
        }
        AppErrorDto::new(
            "ssh.transfer_partial",
            match (upload, result.is_ok()) {
                (true, true) => "文件已上传，但无法确认暂存目录是否删除，请刷新后检查",
                (true, false) => "上传中断，未能确认远程暂存目录已清理，请刷新后检查",
                (false, true) => "文件已下载，但无法确认暂存目录是否删除，请刷新后检查",
                (false, false) => "下载中断，未能确认本地暂存目录已清理，请刷新后检查",
            },
        )
    }

    pub(super) fn verify_size(&self) -> AppResult<()> {
        if self.total.is_some_and(|total| total != self.done) {
            return Err(size_changed());
        }
        Ok(())
    }
}

pub(super) fn cancelled_transfer() -> AppErrorDto {
    AppErrorDto::new("ssh.transfer_cancelled", "文件传输已取消")
}

pub(super) fn size_changed() -> AppErrorDto {
    AppErrorDto::new(
        "ssh.transfer_size_changed",
        "传输过程中文件大小发生变化，请刷新后重试",
    )
}

pub(super) fn linked(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x0400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

pub(crate) async fn transfer_between(
    session: &SharedSshSession,
    local: &Path,
    remote: &str,
    upload: bool,
    is_directory: bool,
    cancellation: &CancellationToken,
    progress: &TransferProgress,
) -> AppResult<String> {
    let mut run = TransferRun::new(cancellation, Some(progress));
    run.checkpoint().await?;
    validate_canonical_remote_directory_path(remote)?;
    let mut files = tokio::select! {
        _ = cancellation.cancelled() => return Err(cancelled_transfer()),
        result = SshRemoteFiles::connect(session) => result?,
    };
    let target = if upload {
        staged_upload(session, &mut files, local, remote, is_directory, &mut run).await?
    } else {
        let total = tokio::select! {
            _ = cancellation.cancelled() => return Err(cancelled_transfer()),
            result = files.download_size(remote, is_directory, &run) => result?,
        };
        run.start(total);
        let path = download_scp(session, remote, is_directory, local, &mut run).await?;
        path.to_string_lossy().into_owned()
    };
    (progress.report)(run.done, Some(run.done));
    Ok(target)
}

async fn staged_upload(
    session: &SharedSshSession,
    files: &mut SshRemoteFiles,
    local: &Path,
    remote: &str,
    is_directory: bool,
    run: &mut TransferRun<'_>,
) -> AppResult<String> {
    let name = local_file_name(local)?;
    let cancellation = run.cancellation;
    let (parent, target) = tokio::select! {
        _ = cancellation.cancelled() => return Err(cancelled_transfer()),
        result = async {
            let parent = files.canonical_directory(remote).await?;
            let target = files.available_remote_path(&parent, name).await?;
            Ok::<_, AppErrorDto>((parent, target))
        } => result?,
    };
    let staging = join_remote_path(
        &parent,
        &format!(".tools-desktop-{}", uuid::Uuid::new_v4().simple()),
    );
    let source = join_remote_path(&staging, name);
    run.checkpoint().await?;
    files.create_remote_directory(&staging).await?;
    let transfer = async {
        if is_directory {
            files
                .upload_tree(
                    local,
                    &source,
                    Some(true),
                    &mut RemoteTransferBudget {
                        entries: 0,
                        bytes: 0,
                    },
                    run,
                )
                .await?;
        } else {
            send_scp(session, local, &source, run).await?;
        }
        run.checkpoint().await?;
        run.verify_size()?;
        files.ensure_path_missing(&target).await?;
        run.checkpoint().await
    };
    let result = tokio::select! {
        _ = cancellation.cancelled() => Err(cancelled_transfer()),
        result = transfer => result,
    };
    let result = match result {
        Ok(()) => files
            .client
            .rename(&source, &target)
            .await
            .map_err(|error| error.app_error("无法完成远程上传")),
        Err(error) => Err(error),
    };
    let cleanup = async {
        if result.is_err() && is_directory {
            // Interrupting a tree upload can leave a partial SFTP frame.
            let mut cleanup = SshRemoteFiles::connect(session).await?;
            cleanup
                .delete_entry(&staging, true, &CancellationToken::new())
                .await?;
            return Ok::<_, AppErrorDto>(());
        }
        // SCP writes on its own channel. Reuse SFTP unless the last request was interrupted.
        let mut fresh;
        let client = if files.client.awaiting_response {
            fresh = SshRemoteFiles::connect(session).await?;
            &mut fresh.client
        } else {
            &mut files.client
        };
        if result.is_err() {
            let attributes = client
                .lstat(&staging)
                .await
                .map_err(|error| error.app_error("无法检查上传暂存目录"))?;
            if !attributes.is_directory() {
                return Err(AppErrorDto::new(
                    "ssh.remote_entry_changed",
                    "上传暂存目录已变化",
                ));
            }
            // A single upload owns exactly one file. Listing may be forbidden.
            match client.remove_file(&source).await {
                Ok(()) | Err(SftpError::Status(SFTP_STATUS_NO_SUCH_FILE)) => {}
                Err(error) => return Err(error.app_error("无法删除上传暂存文件")),
            }
        }
        client
            .remove_directory(&staging)
            .await
            .map_err(|error| error.app_error("无法移除上传暂存目录"))
    };
    if !matches!(
        tokio::time::timeout(CLEANUP_TIMEOUT, cleanup).await,
        Ok(Ok(()))
    ) {
        return Err(run.cleanup_error(&result, true));
    }
    result.map(|()| target)
}

pub(super) async fn publish_local(staged: PathBuf, target: PathBuf) -> AppResult<PathBuf> {
    tokio::task::spawn_blocking(move || {
        tempfile::TempPath::from_path(staged)
            .persist_noclobber(&target)
            .map_err(|_| {
                AppErrorDto::new(
                    "ssh.local_write_failed",
                    "无法保存下载项目，请检查重名或目录权限",
                )
            })?;
        Ok(target)
    })
    .await
    .map_err(|_| AppErrorDto::new("ssh.local_write_failed", "无法保存下载项目"))?
}

impl SshRemoteFiles {
    pub(super) async fn upload_tree(
        &mut self,
        local: &Path,
        remote: &str,
        expected_directory: Option<bool>,
        budget: &mut RemoteTransferBudget,
        run: &mut TransferRun<'_>,
    ) -> AppResult<()> {
        let root = tokio::fs::canonicalize(local)
            .await
            .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "无法解析本地上传路径"))?;
        let mut pending = vec![(local.to_owned(), remote.to_owned(), 0)];
        budget.record_entry()?;
        let mut plan = Vec::new();
        while let Some((path, target, depth)) = pending.pop() {
            run.checkpoint().await?;
            let metadata = tokio::fs::symlink_metadata(&path)
                .await
                .map_err(|_| AppErrorDto::new("ssh.local_read_failed", "无法读取本地项目属性"))?;
            if linked(&metadata)
                || (!metadata.is_dir() && !metadata.is_file())
                || (depth == 0
                    && expected_directory.is_some_and(|expected| expected != metadata.is_dir()))
            {
                return Err(AppErrorDto::new(
                    "ssh.local_entry_unsupported",
                    "上传项目已变化或含有链接、特殊文件",
                ));
            }
            if metadata.is_file() {
                budget.record_bytes(metadata.len())?;
                plan.push((path, target, Some(metadata.len())));
                continue;
            }
            if depth >= MAX_REMOTE_TRANSFER_DEPTH {
                return Err(AppErrorDto::new(
                    "ssh.transfer_depth_limit",
                    "本地目录层级过深",
                ));
            }
            let read_failed = |_| AppErrorDto::new("ssh.local_read_failed", "无法读取所选本地目录");
            let mut entries = tokio::fs::read_dir(&path).await.map_err(read_failed)?;
            while let Some(entry) = entries.next_entry().await.map_err(read_failed)? {
                run.checkpoint().await?;
                budget.record_entry()?;
                let child = entry.path();
                let destination = join_remote_path(&target, local_file_name(&child)?);
                pending.push((child, destination, depth + 1));
            }
            plan.push((path, target, None));
        }
        run.start(Some(budget.bytes));
        for (path, target, size) in plan {
            run.checkpoint().await?;
            if let Some(size) = size {
                if path != local
                    && !tokio::fs::canonicalize(&path)
                        .await
                        .is_ok_and(|canonical| canonical.starts_with(&root))
                {
                    return Err(AppErrorDto::new(
                        "ssh.local_entry_unsupported",
                        "文件已移出上传目录，请刷新后重试",
                    ));
                }
                self.upload_file(&path, &target, size, run).await?;
            } else {
                self.create_remote_directory(&target).await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn paused_transfer_resumes_and_can_be_cancelled_without_resuming() {
        let (pause, paused) = watch::channel(true);
        let cancellation = CancellationToken::new();
        let slots = Arc::new(tokio::sync::Semaphore::new(1));
        let progress = TransferProgress::new(paused, |_, _| {})
            .with_slot(slots.clone().try_acquire_owned().unwrap());
        let run = TransferRun::new(&cancellation, Some(&progress));
        let mut checkpoint = std::pin::pin!(run.checkpoint());
        assert!(futures::poll!(&mut checkpoint).is_pending());
        let listing = slots.clone().try_acquire_owned().unwrap();
        pause.send(false).unwrap();
        assert!(futures::poll!(&mut checkpoint).is_pending());
        drop(listing);
        checkpoint.await.unwrap();
        assert_eq!(slots.available_permits(), 0);
        pause.send(true).unwrap();
        let mut checkpoint = std::pin::pin!(run.checkpoint());
        assert!(futures::poll!(&mut checkpoint).is_pending());
        cancellation.cancel();
        assert_eq!(checkpoint.await.unwrap_err().code, "ssh.transfer_cancelled");
        assert_eq!(slots.available_permits(), 1);
    }

    #[tokio::test]
    async fn publishing_a_download_cannot_overwrite_a_competing_create() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("data");
        let staging = directory.path().join("staged");
        tokio::fs::write(&target, b"keep").await.unwrap();
        tokio::fs::write(&staging, b"new").await.unwrap();
        assert!(publish_local(staging, target.clone()).await.is_err());
        assert_eq!(tokio::fs::read(&target).await.unwrap(), b"keep");
    }

    #[tokio::test]
    async fn publishing_directory_download_is_atomic_and_preserves_existing_folder() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("folder");
        let staging = directory.path().join("staged");
        tokio::fs::create_dir(&staging).await.unwrap();
        tokio::fs::write(staging.join("文本.txt"), b"keep")
            .await
            .unwrap();
        publish_local(staging.clone(), target.clone())
            .await
            .unwrap();
        tokio::fs::create_dir(&staging).await.unwrap();
        assert!(publish_local(staging, target.clone()).await.is_err());
        assert_eq!(
            tokio::fs::read(target.join("文本.txt")).await.unwrap(),
            b"keep"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires python3 with asyncssh"]
    async fn transfer_between_isolated_ssh_peer() {
        use std::process::Stdio;
        use tokio::io::{AsyncBufReadExt, BufReader};

        let root = tempfile::tempdir().unwrap();
        let mut peer = tokio::process::Command::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/infrastructure/ssh/loopback.py"
            ))
            .arg(root.path())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let line = BufReader::new(peer.stdout.take().unwrap())
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        let (port, key) = line.split_once(' ').unwrap();
        let cancellation = CancellationToken::new();
        let transport = open_ssh_transport(
            PreparedSshAsset {
                host: "127.0.0.1".into(),
                port: port.parse().unwrap(),
                username: "tester".into(),
                host_key_fingerprint: key.into(),
                authentication: PreparedAuthentication::None,
            },
            tokio::time::Instant::now() + TEST_TIMEOUT,
            &cancellation,
        )
        .await
        .unwrap();
        let session = Arc::new(transport.session);
        let local = tempfile::tempdir().unwrap();
        let payload = vec![0x19; 3 * 1024 * 1024 + 19];
        let sample = local.path().join("传输 ' sample.bin");
        tokio::fs::write(&sample, &payload).await.unwrap();
        let folder = local.path().join("folder");
        tokio::fs::create_dir_all(folder.join("nested"))
            .await
            .unwrap();
        tokio::fs::write(folder.join("nested/test.bin"), &payload)
            .await
            .unwrap();
        tokio::fs::write(folder.join("empty"), b"").await.unwrap();
        let empty = local.path().join("zero");
        tokio::fs::write(&empty, b"").await.unwrap();
        let (pause, paused) = watch::channel(false);
        let reports = Arc::new(Mutex::new(Vec::new()));
        let observe = reports.clone();
        let progress = TransferProgress::new(paused, move |done, total| {
            observe.lock().push((done, total))
        });
        for (source, directory, size) in [
            (&sample, false, payload.len()),
            (&folder, true, payload.len()),
            (&empty, false, 0),
        ] {
            reports.lock().clear();
            let remote = transfer_between(
                &session,
                source,
                "/",
                true,
                directory,
                &cancellation,
                &progress,
            )
            .await
            .unwrap();
            let expected = Some(size as u64);
            assert_eq!(reports.lock().first(), Some(&(0, expected)));
            assert_eq!(reports.lock().last(), Some(&(size as u64, expected)));
            reports.lock().clear();
            let target = PathBuf::from(
                transfer_between(
                    &session,
                    local.path(),
                    &remote,
                    false,
                    directory,
                    &cancellation,
                    &progress,
                )
                .await
                .unwrap(),
            );
            assert_ne!(&target, source);
            assert_eq!(reports.lock().first(), Some(&(0, expected)));
            assert_eq!(reports.lock().last(), Some(&(size as u64, expected)));
            if directory {
                assert_eq!(
                    tokio::fs::read(target.join("nested/test.bin"))
                        .await
                        .unwrap(),
                    payload
                );
                assert_eq!(tokio::fs::read(target.join("empty")).await.unwrap(), b"");
            } else {
                assert_eq!(tokio::fs::read(target).await.unwrap(), payload[..size]);
            }
        }
        tokio::fs::symlink(&sample, folder.join("unsafe"))
            .await
            .unwrap();
        let err = transfer_between(&session, &folder, "/", true, true, &cancellation, &progress)
            .await
            .unwrap_err();
        assert_eq!(err.code, "ssh.local_entry_unsupported");
        let interrupted = CancellationToken::new();
        let cancel = interrupted.clone();
        let cancel_progress = TransferProgress::new(pause.subscribe(), move |_, _| cancel.cancel());
        let err = transfer_between(
            &session,
            &sample,
            "/",
            true,
            false,
            &interrupted,
            &cancel_progress,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "ssh.transfer_cancelled");
        let interrupted = CancellationToken::new();
        let cancel = interrupted.clone();
        let cancel_progress = TransferProgress::new(pause.subscribe(), move |_, _| cancel.cancel());
        let err = transfer_between(
            &session,
            local.path(),
            "/folder",
            false,
            true,
            &interrupted,
            &cancel_progress,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "ssh.transfer_cancelled");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 3);
        assert_eq!(std::fs::read_dir(local.path()).unwrap().count(), 6);
        for (directory, expected, remaining) in [
            ("/no-list", "ssh.transfer_cancelled", 0),
            ("/no-cleanup", "ssh.transfer_cancelled_cleanup_pending", 1),
        ] {
            let parent = root.path().join(&directory[1..]);
            std::fs::create_dir(&parent).unwrap();
            let interrupted = CancellationToken::new();
            let cancel = interrupted.clone();
            let progress = TransferProgress::new(pause.subscribe(), move |done, total| {
                if done > 0 && total.is_some_and(|total| done < total) {
                    cancel.cancel();
                }
            });
            let err = transfer_between(
                &session,
                &sample,
                directory,
                true,
                false,
                &interrupted,
                &progress,
            )
            .await
            .unwrap_err();
            assert!(interrupted.is_cancelled());
            assert_eq!(err.code, expected, "{directory}: {err}");
            assert!(!parent.join(sample.file_name().unwrap()).exists());
            assert_eq!(std::fs::read_dir(parent).unwrap().count(), remaining);
        }
        let err = transfer_between(
            &session,
            &empty,
            "/no-cleanup",
            true,
            false,
            &cancellation,
            &progress,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "ssh.transfer_partial");
        assert!(root.path().join("no-cleanup/zero").is_file());
        drop(session);
        drop(transport.guard);
        wait_for_ssh_release(transport.released).await.unwrap();
        peer.kill().await.unwrap();
        assert!(
            TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap()))
                .await
                .is_err()
        );
    }
}
