use super::*;
use crate::contracts::{FileIndexPhase, FileIndexVolumeProgress};
use std::{collections::BTreeSet, path::PathBuf, sync::atomic::Ordering, thread, time::Duration};
use toolbox_file_index::{Cursor, Journal, Walk, Watch, volume};

const POLL: Duration = Duration::from_millis(250);
const CHECKPOINT: Duration = Duration::from_secs(90);
// Estimated working set of the active generation. A staged replacement is
// bounded separately by the same per-volume allocation ceiling.
const INDEX_BYTES: usize = 1024 * 1024 * 1024;
const QUEUE_BYTES: usize = 64 * 1024 * 1024;

impl FileSearchService {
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
                if !status.building {
                    self.shared.rebuild.store(true, Ordering::Release);
                    status.building = true;
                    status.warning = None;
                    status.volumes.iter_mut().for_each(|volume| {
                        volume.phase = FileIndexPhase::Queued;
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
                    let mut owner = Owner {
                        shared: shared.clone(),
                        cache,
                        disks: Vec::new(),
                        next: 0,
                        budget: 0,
                    };
                    let mut discover = Instant::now();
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
                        let active = owner.step();
                        drop(permit);
                        thread::park_timeout(if active {
                            Duration::from_millis(2)
                        } else {
                            POLL
                        });
                    }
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
    retry: Option<Instant>,
    phase: FileIndexPhase,
    use_snapshot: bool,
    save_failed: bool,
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
            if !walk.step(&mut target.write(), stop)? {
                self.walk = None;
            }
            if self.phase == FileIndexPhase::Scanning {
                self.scanned += 1;
            }
            self.dirty = true;
        }
        Ok(())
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
                retry,
                phase: FileIndexPhase::Queued,
                use_snapshot: !force,
                save_failed: false,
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
        let journal = Journal::open(&root);
        if let Err(error) = &journal {
            tracing::info!(
                target: "file_browser::performance",
                drive = %self.disks[self.next].id,
                os_code = error.raw_os_error(),
                "file_index_journal_unavailable"
            );
        }
        let journal = journal.ok();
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
            if let Ok(mut cache) = loaded {
                if let (Some(journal), Some((id, next))) = (&journal, cache.checkpoint) {
                    self.set_phase(FileIndexPhase::ReplayingJournal);
                    let start = Instant::now();
                    let changes = journal.replay(Cursor { id, next }, stop);
                    let disk = &mut self.disks[self.next];
                    disk.trace_phase(
                        "replay_journal",
                        start.elapsed(),
                        if changes.is_ok() { "ok" } else { "fallback" },
                    );
                    if let Ok(changes) = changes {
                        disk.pending.clear();
                        disk.bytes = 0;
                        for dir in changes {
                            if !dir.starts_with(&excluded) {
                                disk.enqueue(dir);
                            }
                        }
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
        if self.disks[self.next].index.read().directory_count() == 0
            && let Some(journal) = journal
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
        self.set_phase(FileIndexPhase::Scanning);
    }

    fn finish(&mut self, stop: &dyn Fn() -> bool) {
        let disk = &mut self.disks[self.next];
        let building = disk.building();
        if let Some(index) = disk.staging.take() {
            disk.index = index;
            self.shared
                .volumes
                .write()
                .insert(disk.id.clone(), (disk.serial, disk.index.clone()));
        }
        if disk.dirty && Instant::now() >= disk.save_at {
            if building {
                self.set_phase(FileIndexPhase::Saving);
            }
            let disk = &mut self.disks[self.next];
            if disk.watch.is_none() {
                disk.index.write().checkpoint = None;
            }
            let start = Instant::now();
            let result = disk.index.read().save(&disk.path, &disk.identity, stop);
            disk.save_failed = result.is_err();
            if !disk.save_failed {
                disk.dirty = false;
            }
            disk.save_at = Instant::now() + CHECKPOINT;
            disk.trace_phase(
                "save_snapshot",
                start.elapsed(),
                if disk.save_failed { "failed" } else { "ok" },
            );
        }
        let disk = &mut self.disks[self.next];
        if !stop() {
            disk.phase = if disk.warning().is_some() || disk.index.read().missed() > 0 {
                FileIndexPhase::Partial
            } else {
                FileIndexPhase::Ready
            };
            if building {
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
            let scanning = disk.phase == FileIndexPhase::Scanning;
            let tick = Instant::now();
            while !stop() && tick.elapsed() < Duration::from_millis(35) && disk.busy() {
                match disk.refresh_next(&stop) {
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
            status.skipped += index.missed() as u64;
            status.building |= disk.building();
            status.volumes.push(FileIndexVolumeProgress {
                drive_id: disk.id.clone(),
                phase: disk.phase,
                scanned_directories: disk.scanned,
                estimated_directories: disk.estimate,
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
        status.revision = state.revision
            + u64::from(state.building != status.building || state.warning != status.warning);
        *state = status;
    }
}

fn directory_estimate(index: &Index) -> Option<u64> {
    (index.directory_count() != 0 && index.missed() == 0).then_some(index.directory_count() as u64)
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
