use super::*;
use crate::contracts::{FileIndexPhase, FileIndexVolumeProgress};
use std::{collections::BTreeSet, path::PathBuf, sync::atomic::Ordering, thread, time::Duration};
use toolbox_file_index::{Cursor, Journal, Readers, SaveBatch, Walk, Watch, volume};

const POLL: Duration = Duration::from_millis(250);
const CHECKPOINT: Duration = Duration::from_secs(90);
// Estimated working set of the active generation. A staged replacement is
// bounded separately by the same per-volume allocation ceiling.
const INDEX_BYTES: usize = 1024 * 1024 * 1024;
const QUEUE_BYTES: usize = 64 * 1024 * 1024;

impl FileSearchService {
    pub async fn authorize_index(&self) -> AppResult<FileIndexStatus> {
        let busy = || AppErrorDto::new("file.index_busy", "正在处理管理员索引请求");
        let shared = self.shared.clone();
        let request = shared
            .authorizing
            .clone()
            .try_lock_owned()
            .map_err(|_| busy())?;
        {
            let state = shared.state.lock();
            if state.administrator {
                return Err(busy());
            }
            if state.skipped == 0
                && !state
                    .volumes
                    .iter()
                    .any(|v| v.phase == FileIndexPhase::Scanning)
            {
                return Err(AppErrorDto::new(
                    "file.index_idle",
                    "当前没有需要授权的目录读取任务",
                ));
            }
        }
        let permit = self
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| cancel_error())?;
        let tasks = self.tasks.clone();
        let task = tasks.register_hosted("main", "file-index-authorization");
        let id = task.id.clone();
        tasks.set_state(&id, TaskState::Running);
        let result = tokio::task::spawn_blocking(move || {
            let (_permit, _request) = (permit, request);
            if shared.stop.is_cancelled() || task.cancellation.is_cancelled() {
                return Err(cancel_error());
            }
            let reader = toolbox_file_index::AdminReader::launch(uuid::Uuid::new_v4().as_u128()).map_err(|e| {
                tracing::warn!(target:"file_browser::performance", os_code=e.raw_os_error(), "file_index_authorization_failed");
                if e.raw_os_error() == Some(1223) {
                    AppErrorDto::new("file.index_cancelled", "已取消授权，本地索引继续使用普通权限")
                } else {
                    AppErrorDto::new("file.index_authorization", "未能启动管理员索引，请使用当前 Windows 账户确认授权")
                }
            })?;
            let mut pending = shared.admin.lock();
            let mut state = shared.state.lock();
            if shared.stop.is_cancelled() || task.cancellation.is_cancelled() {
                return Err(cancel_error());
            }
            if !state.building && state.skipped == 0 {
                return Err(AppErrorDto::new("file.index_idle", "目录读取已完成，无需管理员授权"));
            }
            *pending = Some(reader);
            state.administrator = true;
            tracing::info!(target:"file_browser::performance", "file_index_authorized");
            Ok(state.clone())
        }).await.unwrap_or_else(|_| Err(AppErrorDto::new("file.index_worker", "管理员索引启动失败")));
        tasks.set_state(
            &id,
            match &result {
                Ok(_) => TaskState::Completed,
                Err(error)
                    if error.code == "file.index_cancelled"
                        || error.code == "file.operation_cancelled" =>
                {
                    TaskState::Cancelled
                }
                Err(_) => TaskState::Failed,
            },
        );
        tasks.remove(&id);
        if let Some(worker) = self.worker.lock().as_ref() {
            worker.thread().unpark();
        }
        result
    }

    pub(super) fn start(&self, rebuild: bool) -> AppResult<()> {
        let mut handle = self.worker.lock();
        if self.shared.stop.is_cancelled() {
            return Err(cancel_error());
        }
        if let Some(worker) = handle.as_ref()
            && !worker.is_finished()
        {
            if rebuild {
                let mut status = self.shared.state.lock();
                if !status.building && !status.administrator {
                    self.shared.rebuild.store(true, Ordering::Release);
                    status.building = true;
                    status.warning = None;
                    status.volumes.iter_mut().for_each(|volume| {
                        volume.phase = FileIndexPhase::Queued;
                        volume.rebuilding = true;
                        volume.scanned_directories = 0;
                    });
                    worker.thread().unpark();
                }
            }
            return Ok(());
        }
        let shared = self.shared.clone();
        let tasks = self.tasks.clone();
        let task = tasks.register_background_service("application", "native-file-index");
        let failed = task.id.clone();
        let slots = self.slots.clone();
        let cache = self.cache.clone();
        shared.state.lock().building = true;
        *handle = Some(
            thread::Builder::new()
                .name("native-file-index".into())
                .spawn(move || {
                    toolbox_file_index::background();
                    tasks.set_state(&task.id, TaskState::Running);
                    let reader_slots = slots.clone();
                    let mut owner = Owner {
                        readers: Readers::new(move || {
                            reader_slots.clone().try_acquire_owned().ok()
                        }),
                        shared: shared.clone(),
                        cache,
                        disks: Vec::new(),
                        next: 0,
                        budget: 0,
                    };
                    let mut discover = Instant::now();
                    let mut admin: Option<Arc<toolbox_file_index::AdminReader>> = None;
                    while !shared.stop.is_cancelled()
                        && !task.cancellation.is_cancelled()
                        && !slots.is_closed()
                    {
                        let Ok(permit) = slots.try_acquire() else {
                            thread::park_timeout(POLL);
                            continue;
                        };
                        if Instant::now() >= discover || shared.rebuild.load(Ordering::Acquire) {
                            let force = shared.rebuild.swap(false, Ordering::AcqRel);
                            owner.discover(force);
                            discover = Instant::now() + Duration::from_secs(10);
                        }
                        if let Some(reader) = shared.admin.lock().take() {
                            // Resume the current generation. Retry earlier misses without
                            // discarding progress or replacing the searchable catalogue.
                            for disk in &mut owner.disks {
                                let target = disk.staging.as_ref().unwrap_or(&disk.index).clone();
                                target.write().use_admin_reader(&reader);
                                for path in target.read().missed_paths() {
                                    disk.enqueue(path.clone());
                                }
                            }
                            admin = Some(reader);
                        }
                        let active = owner.step();
                        if let Some(reader) = &admin && (!active || !reader.connected()) {
                            let disconnected = !reader.connected();
                            drop(admin.take());
                            let mut status = shared.state.lock();
                            status.administrator = false;
                            if disconnected {
                                for disk in &mut owner.disks {
                                    disk.warning.get_or_insert("管理员索引已断开，将继续使用普通权限");
                                }
                            }
                            tracing::info!(target:"file_browser::performance", disconnected, "file_index_authorization_ended");
                        }
                        drop(permit);
                        thread::park_timeout(if active {
                            Duration::from_millis(2)
                        } else {
                            POLL
                        });
                    }
                    drop(admin);
                    shared.admin.lock().take();
                    drop(owner);
                    shared.volumes.write().clear();
                    tasks.remove(&task.id);
                })
                .map_err(|_| {
                    self.tasks.remove(&failed);
                    self.shared.state.lock().building = false;
                    AppErrorDto::new("file.index_start", "无法启动本地索引任务")
                })?,
        );
        Ok(())
    }
}

struct Disk {
    id: String,
    root: PathBuf,
    serial: u32,
    path: PathBuf,
    identity: String,
    index: Catalog,
    staging: Option<Catalog>,
    watch: Option<Watch>,
    walk: Option<Walk>,
    // Only roots and changes go here. A walk never queues its children.
    pending: BTreeSet<PathBuf>,
    bytes: usize,
    warning: Option<&'static str>,
    dirty: bool,
    save_at: Instant,
    batch: SaveBatch,
    retry_missed_at: Instant,
    retry: Option<Instant>,
    phase: FileIndexPhase,
    use_snapshot: bool,
    save_failed: bool,
    saved_directories: u64,
    estimate: Option<u64>,
    scanned: u64,
    scan_time: Duration,
    build_started: Instant,
}
impl Disk {
    fn enqueue(&mut self, path: PathBuf) {
        if self.phase == FileIndexPhase::Failed || self.pending.contains(&path) {
            return;
        }
        let charge = 128 + path.as_os_str().len();
        if charge > QUEUE_BYTES - self.bytes {
            // Treat lost notifications like a watcher overflow. Finish the
            // current walk, invalidate the checkpoint and reconcile again.
            self.watch = None;
            self.warning = Some("待处理变更过多，结果暂不完整，等待重新核对磁盘");
            self.retry = Some(Instant::now() + Duration::from_secs(30));
            return;
        }
        self.bytes += charge;
        self.pending.insert(path);
    }
    fn start_walk(&mut self, mut walk: Walk, readers: &mut Readers) {
        let parallel = walk.accelerate(readers).unwrap_or(false);
        tracing::info!(target: "file_browser::performance", drive = %self.id, parallel, "file_index_walk");
        self.walk = Some(walk);
    }
    fn busy(&self) -> bool {
        self.walk.is_some() || !self.pending.is_empty()
    }

    fn refresh_next(&mut self, stop: &dyn Fn() -> bool) -> std::io::Result<()> {
        if self.walk.is_none()
            && let Some(path) = self.pending.pop_first()
        {
            self.bytes -= 128 + path.as_os_str().len();
            self.walk = Some(Walk::new(path));
        }
        if let Some(walk) = &mut self.walk {
            let target = self.staging.as_ref().unwrap_or(&self.index);
            let mut index = target.write();
            let revision = index.revision();
            let more = walk.step_recorded(&mut index, &mut self.batch, stop)?;
            if !more {
                self.walk = None;
            }
            self.dirty |= index.revision() != revision;
            if self.phase == FileIndexPhase::Scanning {
                self.scanned += 1;
            }
        }
        Ok(())
    }

    fn retry_missed(&mut self, cache: &Path, stop: &dyn Fn() -> bool) {
        if self.phase != FileIndexPhase::Partial
            || self.busy()
            || self.watch.is_none()
            || Instant::now() < self.retry_missed_at
        {
            return;
        }
        self.retry_missed_at = Instant::now() + CHECKPOINT;
        // Sharing violations may resolve without a file-name notification.
        // Feed only missing paths into the same bounded and deduplicated queue.
        let index = self.index.clone();
        let recovered = index.write().retry_deferred(stop);
        if let Ok(dirs) = recovered {
            self.dirty |= !dirs.is_empty();
            for dir in dirs {
                if !dir.starts_with(cache) {
                    self.enqueue(dir)
                }
            }
        }
        for path in index.read().missed_paths() {
            self.enqueue(path.clone());
            if self.watch.is_none() {
                break;
            }
        }
    }

    fn save_progress(&mut self, stop: &dyn Fn() -> bool) {
        if !self.batch.pending() || Instant::now() < self.save_at {
            return;
        }
        // A replacement has its own log until it is sealed. The previous
        // snapshot remains searchable even if the process exits mid-rebuild.
        let (catalog, path) = match &self.staging {
            Some(stage) => (stage, self.path.with_extension("building")),
            None => (&self.index, self.path.clone()),
        };
        let index = catalog.read();
        if self
            .batch
            .flush(&index, &path, &self.identity, stop)
            .is_ok()
        {
            self.saved_directories = index.directory_count() as u64;
            self.save_failed = false;
        } else {
            self.save_failed = true;
            self.save_at = Instant::now() + CHECKPOINT;
            tracing::warn!(target:"file_browser::performance",drive=%self.id,"file_index_progress_write_failed");
        }
    }

    fn fail(&mut self, message: &'static str) {
        self.phase = FileIndexPhase::Failed;
        self.retry = None;
        self.staging = None;
        self.watch = None;
        self.walk = None;
        self.pending.clear();
        self.bytes = 0;
        self.warning = Some(message);
    }

    fn building(&self) -> bool {
        !matches!(
            self.phase,
            FileIndexPhase::Ready | FileIndexPhase::Partial | FileIndexPhase::Failed
        )
    }

    fn warning(&self) -> Option<&'static str> {
        self.warning
            .or(self.save_failed.then_some("索引快照未保存，请检查存储空间"))
    }

    fn trace_phase(&self, phase: &'static str, elapsed: Duration, outcome: &'static str) {
        tracing::info!(
            target: "file_browser::performance",
            drive = %self.id,
            phase,
            elapsed_ms = elapsed.as_secs_f64() * 1000.,
            outcome,
            "file_index_phase"
        );
    }

    fn trace_build(&self) {
        let index = self.index.read();
        tracing::info!(
            target: "file_browser::performance",
            drive = %self.id,
            outcome = ?self.phase,
            directories_scanned = self.scanned,
            indexed = index.len(),
            skipped = index.missed(),
            scan_ms = self.scan_time.as_secs_f64() * 1000.,
            elapsed_ms = self.build_started.elapsed().as_secs_f64() * 1000.,
            "file_index_build"
        );
    }

    fn watch(&mut self, cache: &Path) {
        let Some(watch) = &mut self.watch else { return };
        match watch.poll(cache) {
            Ok(dirs) => {
                for dir in dirs {
                    self.enqueue(dir);
                }
            }
            Err(_) => {
                self.watch = None;
                self.warning = Some("监听中断，等待重新核对磁盘");
                self.retry = Some(Instant::now() + Duration::from_secs(30));
            }
        }
    }
}
struct Owner {
    readers: Readers,
    shared: Arc<Shared>,
    cache: PathBuf,
    disks: Vec<Disk>,
    next: usize,
    budget: usize,
}

impl Owner {
    fn discover(&mut self, force: bool) {
        let drives = super::super::file_browser::available_computer_drives();
        self.budget = INDEX_BYTES / drives.len().max(1);
        let connected = drives
            .into_iter()
            .filter_map(|d| volume(&d.root).ok().map(|s| (d, s)))
            .collect::<Vec<_>>();
        self.reconcile(connected, force);
    }

    fn reconcile(
        &mut self,
        connected: Vec<(crate::modules::file_browser::ComputerDrive, u32)>,
        force: bool,
    ) {
        self.disks.retain(|d| {
            connected
                .iter()
                .any(|(drive, s)| d.id == drive.id && d.serial == *s)
        });
        self.shared
            .volumes
            .write()
            .retain(|id, _| self.disks.iter().any(|d| d.id == *id));
        for (drive, serial) in connected {
            let old = self.disks.iter().position(|d| d.id == drive.id);
            if let Some(i) = old
                && !force
                && (self.disks[i].busy()
                    || !self.disks[i].retry.is_some_and(|at| Instant::now() >= at))
            {
                continue;
            }
            let root = drive.root;
            let id = drive.id;
            let identity = format!("{id}-{serial:08x}");
            let path = self.cache.join(format!("{identity}.idx"));
            let index = old.map(|i| self.disks.remove(i).index).unwrap_or_else(|| {
                Arc::new(RwLock::new(Index::new(
                    root.clone(),
                    self.cache.clone(),
                    self.budget,
                )))
            });
            let estimate = directory_estimate(&index.read());
            let watch = Watch::new(&root).ok();
            let warning = watch.is_none().then_some("目录监听不可用，等待后台复核");
            let retry = warning.map(|_| Instant::now() + Duration::from_secs(300));
            self.shared
                .volumes
                .write()
                .insert(id.clone(), (serial, index.clone()));
            let mut disk = Disk {
                id,
                root: root.clone(),
                serial,
                path,
                identity,
                index,
                staging: None,
                watch,
                walk: None,
                pending: BTreeSet::new(),
                bytes: 0,
                warning,
                dirty: false,
                save_at: Instant::now(),
                batch: SaveBatch::default(),
                retry_missed_at: Instant::now() + CHECKPOINT,
                retry,
                phase: FileIndexPhase::Queued,
                use_snapshot: !force,
                save_failed: false,
                saved_directories: 0,
                estimate,
                scanned: 0,
                scan_time: Duration::ZERO,
                build_started: Instant::now(),
            };
            disk.enqueue(root);
            self.disks.push(disk);
        }
        self.publish_status();
    }

    fn set_phase(&mut self, phase: FileIndexPhase) {
        self.disks[self.next].phase = phase;
        self.publish_status();
    }

    fn prepare(&mut self, stop: &dyn Fn() -> bool) {
        let root = self.disks[self.next].root.clone();
        let budget = self.budget;
        let excluded = self.cache.clone();
        let fresh = || Index::new(root.clone(), excluded.clone(), budget);
        let journal = Journal::connect(&root, stop);
        if let Err(error) = &journal {
            tracing::info!(
                target: "file_browser::performance",
                drive = %self.disks[self.next].id,
                os_code = error.raw_os_error(),
                "file_index_journal_unavailable"
            );
        }
        let journal = journal.ok();
        if let Some(journal) = &journal {
            tracing::info!(target:"file_browser::performance",drive=%self.disks[self.next].id,service=!journal.direct(),"file_index_journal_connected");
        }
        let before = journal
            .as_ref()
            .and_then(|journal| journal.cursor().ok())
            .map(|cursor| (cursor.id, cursor.next));
        let cold = self.disks[self.next].index.read().directory_count() == 0;
        if self.disks[self.next].use_snapshot && cold {
            self.set_phase(FileIndexPhase::LoadingSnapshot);
            let start = Instant::now();
            let disk = &self.disks[self.next];
            let loaded = fresh().load(&disk.path, &disk.identity, stop);
            disk.trace_phase(
                "load_snapshot",
                start.elapsed(),
                if loaded.is_ok() { "ok" } else { "fallback" },
            );
            // Resume a user-requested rebuild without exposing its partial
            // contents or overwriting the previously published generation.
            let replacement = disk.path.with_extension("building");
            if replacement.is_file()
                && !stop()
                && let Ok(mut stage) = fresh().load(&replacement, &disk.identity, stop)
            {
                let disk = &mut self.disks[self.next];
                if let Ok(previous) = loaded {
                    disk.estimate = directory_estimate(&previous);
                    *disk.index.write() = previous;
                }
                disk.use_snapshot = false;
                disk.saved_directories = stage.directory_count() as u64;
                disk.batch = SaveBatch::loaded(&stage);
                disk.pending.remove(&root);
                disk.bytes = disk.pending.iter().map(|p| 128 + p.as_os_str().len()).sum();
                let changes = stage.resume_from.take().and_then(|(id, next)| {
                    journal
                        .as_ref()?
                        .replay(&mut stage, Cursor { id, next }, stop)
                        .ok()
                });
                let walk = if let Some(changes) = changes {
                    for path in changes.into_iter().chain(stage.missed_paths().cloned()) {
                        if !path.starts_with(&excluded) {
                            disk.enqueue(path);
                        }
                    }
                    Walk::resume(root)
                } else {
                    stage.clear_deferred();
                    Walk::reconcile(root)
                };
                stage.checkpoint = before;
                disk.staging = Some(Arc::new(RwLock::new(stage)));
                disk.dirty = true;
                disk.start_walk(walk, &mut self.readers);
                self.set_phase(FileIndexPhase::Scanning);
                return;
            }
            if let Ok(mut cache) = loaded {
                let interrupted = cache.resume_from.is_some();
                self.disks[self.next].batch = SaveBatch::loaded(&cache);
                self.disks[self.next].saved_directories = cache.directory_count() as u64;
                if let (Some(journal), Some((id, next))) =
                    (&journal, cache.checkpoint.or(cache.resume_from))
                {
                    self.set_phase(FileIndexPhase::ReplayingJournal);
                    let start = Instant::now();
                    let changes = journal.replay(&mut cache, Cursor { id, next }, stop);
                    let disk = &mut self.disks[self.next];
                    disk.trace_phase(
                        "replay_journal",
                        start.elapsed(),
                        if changes.is_ok() { "ok" } else { "fallback" },
                    );
                    if let Ok(changes) = changes {
                        disk.pending.clear();
                        disk.bytes = 0;
                        // Access may have changed without a visible name event.
                        for dir in changes.into_iter().chain(cache.missed_paths().cloned()) {
                            if !dir.starts_with(&excluded) {
                                disk.enqueue(dir);
                            }
                        }
                        if interrupted {
                            // A partial catalogue does not estimate the size of the volume.
                            disk.estimate = None;
                            disk.start_walk(Walk::resume(root.clone()), &mut self.readers);
                        }
                        cache.resume_from = None;
                        cache.checkpoint = before;
                        disk.dirty = true;
                        *disk.index.write() = cache;
                        self.set_phase(FileIndexPhase::Scanning);
                        return;
                    }
                }
                let disk = &mut self.disks[self.next];
                disk.estimate = directory_estimate(&cache);
                *disk.index.write() = cache;
            }
        }
        // No usable journal (or a watcher gap). Keep the searchable catalog
        // and check directory stamps in place, including on an interrupted build.
        let disk = &mut self.disks[self.next];
        if disk.use_snapshot && disk.index.read().directory_count() != 0 {
            disk.pending.remove(&disk.root);
            disk.bytes = disk.pending.iter().map(|p| 128 + p.as_os_str().len()).sum();
            disk.start_walk(Walk::reconcile(root), &mut self.readers);
            let mut index = disk.index.write();
            disk.dirty |= index.checkpoint != before;
            disk.dirty |= index.clear_deferred();
            index.resume_from = None;
            index.checkpoint = before;
            drop(index);
            self.set_phase(FileIndexPhase::Scanning);
            return;
        }
        if self.disks[self.next].index.read().directory_count() == 0
            && let Some(journal) = journal
            && journal.direct()
            && !stop()
        {
            self.set_phase(FileIndexPhase::EnumeratingMft);
            let start = Instant::now();
            let result = journal.enumerate(fresh(), stop);
            let disk = &mut self.disks[self.next];
            disk.trace_phase(
                "enumerate_mft",
                start.elapsed(),
                if result.is_ok() { "ok" } else { "fallback" },
            );
            if let Ok(mut table) = result {
                // A single name per MFT record cannot represent all hard links.
                table.checkpoint = None;
                disk.estimate = disk.estimate.or_else(|| directory_estimate(&table));
                *disk.index.write() = table;
            }
        }
        let disk = &mut self.disks[self.next];
        if disk.index.read().directory_count() != 0 {
            let mut staging = fresh();
            staging.checkpoint = before;
            disk.staging = Some(Arc::new(RwLock::new(staging)));
        } else {
            disk.index.write().checkpoint = before;
        }
        if disk.pending.remove(&disk.root) {
            disk.bytes -= 128 + disk.root.as_os_str().len();
            disk.start_walk(Walk::new(root), &mut self.readers);
        }
        self.set_phase(FileIndexPhase::Scanning);
    }

    fn finish(&mut self, stop: &dyn Fn() -> bool) {
        let disk = &mut self.disks[self.next];
        let building = disk.building();
        let changed = disk.dirty;
        if let Some(index) = disk.staging.take() {
            disk.index = index;
            self.shared
                .volumes
                .write()
                .insert(disk.id.clone(), (disk.serial, disk.index.clone()));
        }
        if !building
            && disk.dirty
            && disk.watch.is_some()
            && disk.batch.pending()
            && !disk.batch.compact_due()
            && !disk.batch.needs_snapshot()
            && !disk.save_failed
        {
            disk.save_progress(stop);
            if !disk.batch.pending() {
                disk.dirty = false;
            }
        }
        if disk.dirty && Instant::now() >= disk.save_at {
            self.set_phase(FileIndexPhase::Saving);
            let disk = &mut self.disks[self.next];
            if disk.watch.is_none() {
                disk.index.write().checkpoint = None;
            }
            let start = Instant::now();
            let result = disk.index.read().save_with_progress(
                &disk.path,
                &disk.identity,
                stop,
                &|written| {
                    if let Some(vol) = self
                        .shared
                        .state
                        .lock()
                        .volumes
                        .iter_mut()
                        .find(|vol| vol.drive_id == disk.id)
                    {
                        vol.writing_directories = written;
                    }
                },
            );
            disk.save_failed = result.is_err();
            if !disk.save_failed {
                disk.dirty = false;
                disk.batch.committed();
                if !disk.use_snapshot {
                    let replacement = disk.path.with_extension("building");
                    if let Err(error) = std::fs::remove_file(replacement)
                        && error.kind() != std::io::ErrorKind::NotFound
                    {
                        tracing::warn!(target:"file_browser::performance",drive=%disk.id,"file_index_replacement_cleanup_failed");
                    }
                    disk.use_snapshot = true;
                }
                disk.saved_directories = disk.index.read().directory_count() as u64;
            } else {
                disk.save_at = Instant::now() + CHECKPOINT;
            }
            disk.trace_phase(
                "save_snapshot",
                start.elapsed(),
                if disk.save_failed { "failed" } else { "ok" },
            );
        }
        let disk = &mut self.disks[self.next];
        if !stop() {
            if changed && !disk.dirty && !building {
                self.shared.state.lock().revision += 1;
            }
            disk.phase = if disk.warning().is_some() || disk.index.read().missed() > 0 {
                FileIndexPhase::Partial
            } else {
                FileIndexPhase::Ready
            };
            if building {
                disk.retry_missed_at = Instant::now() + CHECKPOINT;
                disk.trace_build();
            }
        }
    }

    fn step(&mut self) -> bool {
        let cancellation = self.shared.stop.clone();
        let stop = || cancellation.is_cancelled();
        for disk in &mut self.disks {
            disk.watch(&self.cache);
        }
        if !self.disks.is_empty() {
            // Time-slice drives so a large C: cannot starve the other volumes.
            self.next = (self.next + 1) % self.disks.len();
            if self.disks[self.next].phase == FileIndexPhase::Queued {
                self.prepare(&stop);
            }
            let disk = &mut self.disks[self.next];
            disk.retry_missed(&self.cache, &stop);
            let scanning = disk.phase == FileIndexPhase::Scanning;
            let tick = Instant::now();
            while !stop() && tick.elapsed() < Duration::from_millis(35) && disk.busy() {
                match disk.refresh_next(&stop) {
                    Ok(()) if disk.batch.full() => break,
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::OutOfMemory => {
                        disk.fail("索引达到内存预算，已保留可检索部分")
                    }
                    Err(_) if !stop() => disk.fail("磁盘索引未完成，请检查访问权限并重建"),
                    Err(_) => break,
                }
            }
            if scanning {
                disk.scan_time += tick.elapsed();
                if disk.phase == FileIndexPhase::Failed {
                    disk.trace_build();
                }
            }
            if disk.busy() && !stop() && disk.phase != FileIndexPhase::Failed {
                disk.save_progress(&stop);
            }
            disk.watch(&self.cache);
            if !stop() && !disk.busy() && disk.phase != FileIndexPhase::Failed {
                self.finish(&stop);
            }
        }
        self.publish_status();
        self.disks.iter().any(|d| d.busy() || d.building())
    }

    fn publish_status(&self) {
        let mut status = FileIndexStatus::default();
        for disk in &self.disks {
            let index = disk.index.read();
            status.indexed += index.len() as u64;
            status.skipped += disk
                .staging
                .as_ref()
                .map_or_else(|| index.missed(), |stage| stage.read().missed())
                as u64;
            status.building |= disk.building() || disk.busy();
            status.volumes.push(FileIndexVolumeProgress {
                drive_id: disk.id.clone(),
                phase: if disk.busy() && !disk.building() {
                    FileIndexPhase::Scanning
                } else {
                    disk.phase
                },
                scanned_directories: disk.scanned,
                estimated_directories: disk.estimate,
                rebuilding: !disk.use_snapshot && disk.building(),
                pending_directories: disk.pending.len() as u64 + u64::from(disk.walk.is_some()),
                catalog_directories: disk.staging.as_ref().map_or_else(
                    || index.directory_count(),
                    |stage| stage.read().directory_count(),
                ) as u64,
                saved_directories: disk.saved_directories,
                writing_directories: 0,
                save_failed: disk.save_failed,
            });
            if let Some(warning) = disk.warning() {
                let text = status.warning.get_or_insert_with(String::new);
                if !text.is_empty() {
                    text.push_str("；");
                }
                text.push_str(&format!("{}: {warning}", disk.id));
            }
        }
        if self.disks.is_empty() {
            status.warning = Some("未找到可访问的本机磁盘".into());
        }
        let mut state = self.shared.state.lock();
        if self.shared.rebuild.load(Ordering::Acquire) {
            return;
        }
        status.administrator = state.administrator;
        status.revision = state.revision
            + u64::from(
                state.building != status.building
                    || state.warning != status.warning
                    || (!status.building && state.skipped != status.skipped),
            );
        *state = status;
    }
}

fn directory_estimate(index: &Index) -> Option<u64> {
    (index.directory_count() != 0).then_some(index.directory_count() as u64)
}

#[cfg(test)]
#[test]
fn staged_rebuild_watch_and_detach() {
    use crate::modules::file_browser::ComputerDrive;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("report.md"), "first").unwrap();
    let drives = || {
        vec![(
            ComputerDrive {
                id: "D".into(),
                label: String::new(),
                root: root.clone(),
            },
            42,
        )]
    };
    let shared = Arc::<Shared>::default();
    let mut owner = Owner {
        shared: shared.clone(),
        cache: dir.path().join("cache"),
        disks: vec![],
        next: 0,
        budget: INDEX_BYTES,
        readers: Readers::new(|| Some(())),
    };
    let settle = |owner: &mut Owner, want| {
        let start = Instant::now();
        loop {
            if !owner.step() && shared.state.lock().indexed == want {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
            thread::sleep(Duration::from_millis(20));
        }
    };
    owner.reconcile(drives(), false);
    assert!(shared.state.lock().building);
    assert_eq!(shared.state.lock().volumes[0].phase, FileIndexPhase::Queued);
    settle(&mut owner, 1);
    assert!(owner.disks[0].path.is_file());
    assert_eq!(shared.state.lock().volumes[0].phase, FileIndexPhase::Ready);
    assert_eq!(shared.state.lock().volumes[0].scanned_directories, 1);
    std::fs::write(root.join("two.md"), "second").unwrap();
    settle(&mut owner, 2);
    owner.reconcile(drives(), true);
    assert_eq!(shared.volumes.read()["D"].1.read().len(), 2);
    assert_eq!(
        shared.state.lock().volumes[0].estimated_directories,
        Some(1)
    );
    settle(&mut owner, 2);
    owner.reconcile(vec![], false);
    assert!(shared.volumes.read().is_empty());
    owner.reconcile(drives(), false);
    settle(&mut owner, 2);
    assert!(!shared.state.lock().building);

    owner.reconcile(drives(), true);
    let blocked = dir.path().join("blocked.idx");
    std::fs::create_dir(&blocked).unwrap();
    owner.disks[0].path = blocked;
    settle(&mut owner, 2);
    let status = shared.state.lock();
    assert!(!status.building);
    assert_eq!(status.volumes[0].phase, FileIndexPhase::Partial);
    assert!(
        status
            .warning
            .as_deref()
            .unwrap()
            .contains("索引快照未保存")
    );
}

#[cfg(test)]
#[test]
fn wide_rebuild_keeps_siblings_out_of_queue_and_drains_changes_before_publish() {
    use crate::modules::file_browser::ComputerDrive;
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    for i in 0..256 {
        let child = root.join(format!("branch-{i:03}")).join("子目录");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("leaf.txt"), "").unwrap();
    }
    let shared = Arc::<Shared>::default();
    let cache = dir.path().join("cache");
    let mut owner = Owner {
        shared: shared.clone(),
        cache: cache.clone(),
        disks: vec![],
        next: 0,
        budget: INDEX_BYTES,
        readers: Readers::new(|| Some(())),
    };
    owner.reconcile(
        vec![(
            ComputerDrive {
                id: "D".into(),
                label: String::new(),
                root: root.clone(),
            },
            42,
        )],
        false,
    );
    let disk = &mut owner.disks[0];
    disk.phase = FileIndexPhase::Scanning;
    disk.staging = Some(Arc::new(RwLock::new(Index::new(
        root.clone(),
        cache.clone(),
        INDEX_BYTES,
    ))));
    disk.refresh_next(&|| false).unwrap();
    assert!(disk.busy());
    assert!(disk.pending.is_empty());
    assert_eq!(disk.bytes, 0);
    assert!(disk.refresh_next(&|| true).is_err());
    assert_eq!(disk.staging.as_ref().unwrap().read().len(), 256);
    assert_eq!(shared.volumes.read()["D"].1.read().len(), 0);

    // An ancestor changes after its listing was read. Defer the new listing
    // until its row offsets are no longer in use.
    fs::create_dir(root.join("000-new")).unwrap();
    fs::write(root.join("000-new/late.txt"), "").unwrap();
    disk.enqueue(root.clone());
    disk.enqueue(root.clone());
    assert_eq!(disk.pending.len(), 1);
    let path = disk.path.clone();
    let identity = disk.identity.clone();
    let start = Instant::now();
    while owner.step() {
        assert!(start.elapsed() < Duration::from_secs(15));
        assert_eq!(shared.volumes.read()["D"].1.read().len(), 0);
        assert!(!path.exists());
    }
    assert_eq!(owner.disks[0].bytes, 0);
    assert!(owner.disks[0].phase != FileIndexPhase::Failed);
    assert!(!shared.state.lock().building);
    let restored = Index::new(root, cache, INDEX_BYTES)
        .load(&path, &identity, &|| false)
        .unwrap();
    for index in [&*shared.volumes.read()["D"].1.read(), &restored] {
        assert_eq!(index.len(), 256 * 3 + 2);
        let mut page = Page::default();
        Query::parse("ext:txt", false, false, None)
            .unwrap()
            .append(index, 0, 1, &mut page, &|| false)
            .unwrap();
        assert_eq!(page.total, 257);
    }

    // A genuine burst of independent change notifications must not discard
    // the in-progress generation or leave a trusted journal cursor behind.
    let disk = &mut owner.disks[0];
    disk.walk = Some(Walk::new(disk.root.clone()));
    disk.bytes = QUEUE_BYTES;
    disk.enqueue(disk.root.clone());
    assert!(disk.walk.is_some() && disk.phase != FileIndexPhase::Failed);
    assert!(disk.watch.is_none() && disk.retry.is_some());
    assert!(disk.warning.is_some());
    assert!(disk.pending.is_empty());
}

#[cfg(test)]
#[test]
fn interrupted_first_build_publishes_progress_and_resumes_in_place() {
    use crate::modules::file_browser::ComputerDrive;
    use std::fs;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("root");
    for name in ["a", "b", "c"] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("item.txt"), "").unwrap();
    }
    let create = || {
        let mut owner = Owner {
            shared: Arc::<Shared>::default(),
            cache: fixture.path().join("cache"),
            disks: vec![],
            next: 0,
            budget: INDEX_BYTES,
            readers: Readers::new(|| Some(())),
        };
        owner.reconcile(
            vec![(
                ComputerDrive {
                    id: "D".into(),
                    label: String::new(),
                    root: root.clone(),
                },
                42,
            )],
            false,
        );
        owner.prepare(&|| false);
        owner
    };
    {
        let mut owner = create();
        let disk = &mut owner.disks[0];
        disk.refresh_next(&|| false).unwrap();
        disk.refresh_next(&|| false).unwrap();
        assert!(disk.busy());
        disk.save_progress(&|| false);
        assert!(disk.path.is_file() && !disk.save_failed);
    }
    fs::write(root.join("a/late.txt"), "").unwrap();
    let mut owner = create();
    assert_eq!(owner.shared.volumes.read()["D"].1.read().len(), 4);
    assert!(owner.disks[0].staging.is_none());
    let start = Instant::now();
    while owner.step() {
        assert!(start.elapsed() < Duration::from_secs(8));
    }
    assert_eq!(owner.shared.state.lock().indexed, 7);
    assert_eq!(owner.disks[0].phase, FileIndexPhase::Ready);
    drop(owner);
    assert_eq!(create().shared.volumes.read()["D"].1.read().len(), 7);
}

#[cfg(test)]
#[test]
fn staged_rebuild_resumes_separately_and_retires_log_after_commit() {
    use crate::modules::file_browser::ComputerDrive;
    use std::fs;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("volume");
    for branch in ["a", "b", "c"] {
        fs::create_dir_all(root.join(branch)).unwrap();
    }
    let drives = || {
        vec![(
            ComputerDrive {
                id: "D".into(),
                label: String::new(),
                root: root.clone(),
            },
            42,
        )]
    };
    let create = || {
        let mut owner = Owner {
            shared: Arc::default(),
            cache: fixture.path().join("cache"),
            disks: vec![],
            next: 0,
            budget: INDEX_BYTES,
            readers: Readers::new(|| Some(())),
        };
        owner.reconcile(drives(), false);
        owner
    };
    let mut owner = create();
    while owner.step() {}
    let path = owner.disks[0].path.clone();
    let prior = fs::read(&path).unwrap();
    owner.reconcile(drives(), true);
    owner.prepare(&|| false);
    let disk = &mut owner.disks[0];
    disk.refresh_next(&|| false).unwrap();
    disk.refresh_next(&|| false).unwrap();
    disk.save_progress(&|| false);
    assert_eq!(disk.saved_directories, 2);
    assert_eq!(fs::read(&path).unwrap(), prior);
    drop(owner);
    fs::write(root.join("a/late.txt"), "").unwrap();
    let mut resumed = create();
    resumed.prepare(&|| false);
    assert_eq!(
        resumed.disks[0]
            .staging
            .as_ref()
            .unwrap()
            .read()
            .directory_count(),
        2
    );
    assert_eq!(
        resumed.shared.volumes.read()["D"]
            .1
            .read()
            .directory_count(),
        4
    );
    assert!(resumed.shared.state.lock().volumes[0].rebuilding);
    let start = Instant::now();
    while resumed.step() {
        assert!(start.elapsed() < Duration::from_secs(8));
    }
    assert_eq!(resumed.shared.state.lock().indexed, 4);
    assert!(!path.with_extension("building").exists());
    assert_eq!(
        Index::new(root, resumed.cache, INDEX_BYTES)
            .load(&path, "D-0000002a", &|| false)
            .unwrap()
            .len(),
        4
    );
}

#[cfg(test)]
#[test]
fn sharing_violation_is_retried_without_rebuilding_the_drive() {
    use crate::modules::file_browser::ComputerDrive;
    use std::{fs, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY};
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("root");
    let child = root.join("busy");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("later.txt"), "").unwrap();
    fs::write(root.join("ready.txt"), "").unwrap();
    let lock = fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(&child)
        .unwrap();
    let mut owner = Owner {
        shared: Arc::<Shared>::default(),
        cache: fixture.path().join("cache"),
        disks: vec![],
        next: 0,
        budget: INDEX_BYTES,
        readers: Readers::new(|| Some(())),
    };
    owner.reconcile(
        vec![(
            ComputerDrive {
                id: "D".into(),
                label: String::new(),
                root,
            },
            42,
        )],
        false,
    );
    let start = Instant::now();
    let drain = |o: &mut Owner| {
        while o.step() {
            assert!(start.elapsed() < Duration::from_secs(8));
        }
    };
    drain(&mut owner);
    let initial = owner.shared.state.lock().clone();
    assert_eq!((initial.indexed, initial.skipped), (2, 1));
    assert_eq!(initial.volumes[0].phase, FileIndexPhase::Partial);
    owner.disks[0].retry_missed_at = Instant::now();
    drain(&mut owner);
    assert!(!owner.disks[0].dirty);
    drop(lock);
    owner.disks[0].retry_missed_at = Instant::now();
    drain(&mut owner);
    let status = owner.shared.state.lock();
    assert_eq!((status.indexed, status.skipped), (3, 0));
    assert_eq!(status.volumes[0].phase, FileIndexPhase::Ready);
    assert!(status.revision > initial.revision);
    assert_eq!(
        status.volumes[0].scanned_directories,
        initial.volumes[0].scanned_directories
    );
}
