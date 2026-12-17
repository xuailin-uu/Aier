use super::*;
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
            if rebuild && !self.shared.state.lock().building {
                self.shared.rebuild.store(true, Ordering::Release);
                worker.thread().unpark();
            }
            return Ok(());
        }
        let shared = self.shared.clone();
        let tasks = self.tasks.clone();
        let task = tasks.register("application", "native-file-index");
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
    initial: bool,
    load: bool,
    failed: bool,
}
impl Disk {
    fn enqueue(&mut self, path: PathBuf) {
        if self.failed || self.pending.contains(&path) {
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
            self.dirty = true;
        }
        Ok(())
    }

    fn fail(&mut self, message: &'static str) {
        self.failed = true;
        self.initial = false;
        self.retry = None;
        self.staging = None;
        self.watch = None;
        self.walk = None;
        self.pending.clear();
        self.bytes = 0;
        self.warning = Some(message);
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
                initial: true,
                load: true,
                failed: false,
            };
            disk.enqueue(root);
            self.disks.push(disk);
        }
    }

    fn step(&mut self) -> bool {
        let stop = || self.shared.stop.is_cancelled();
        for disk in &mut self.disks {
            disk.watch(&self.cache);
        }
        if !self.disks.is_empty() {
            // Time-slice drives so a large C: cannot starve the other volumes.
            self.next = (self.next + 1) % self.disks.len();
            let disk = &mut self.disks[self.next];
            if disk.load {
                disk.load = false;
                let root = disk.root.clone();
                let fresh = || Index::new(root.clone(), self.cache.clone(), self.budget);
                let journal = Journal::open(&root).ok();
                let before = journal
                    .as_ref()
                    .and_then(|j| j.cursor().ok())
                    .map(|c| (c.id, c.next));
                let mut resumed = false;
                let cold = disk.index.read().is_empty();
                if cold && let Ok(mut cache) = fresh().load(&disk.path, &disk.identity, &stop) {
                    // Watching starts before loading. A saved cursor is trusted
                    // only when the same journal still covers the entire gap.
                    if let (Some(j), Some((id, next))) = (&journal, cache.checkpoint)
                        && let Ok(changes) = j.replay(Cursor { id, next }, &stop)
                    {
                        disk.pending.clear();
                        disk.bytes = 0;
                        for dir in changes {
                            if !dir.starts_with(&self.cache) {
                                disk.enqueue(dir);
                            }
                        }
                        cache.checkpoint = before;
                        disk.dirty = true;
                        resumed = true;
                    }
                    *disk.index.write() = cache;
                }
                if !resumed {
                    let mut next = fresh();
                    next.checkpoint = before;
                    if cold
                        && let Some(j) = journal
                        && let Ok(mut table) = j.enumerate(fresh(), &stop)
                    {
                        // MFT enumeration reports a single name per record. Show
                        // it early, then reconcile the directory view for hard links.
                        table.checkpoint = None;
                        *disk.index.write() = table;
                    }
                    if !disk.index.read().is_empty() {
                        disk.staging = Some(Arc::new(RwLock::new(next)));
                    } else {
                        disk.index.write().checkpoint = before;
                    }
                }
            }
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
            disk.watch(&self.cache);
            if !stop() && !disk.busy() && !disk.failed {
                if let Some(index) = disk.staging.take() {
                    disk.index = index;
                    self.shared
                        .volumes
                        .write()
                        .insert(disk.id.clone(), (disk.serial, disk.index.clone()));
                }
                disk.initial = false;
                if disk.dirty && Instant::now() >= disk.save_at {
                    if disk.watch.is_none() {
                        disk.index.write().checkpoint = None;
                    }
                    let result = disk.index.read().save(&disk.path, &disk.identity, &stop);
                    if result.is_ok() {
                        disk.dirty = false;
                    } else {
                        disk.warning = Some("索引快照未保存，请检查存储空间");
                    }
                    disk.save_at = Instant::now() + CHECKPOINT;
                }
            }
        }
        let mut status = FileIndexStatus::default();
        for disk in &self.disks {
            let index = disk.index.read();
            status.indexed += index.len() as u64;
            status.skipped += index.missed() as u64;
            status.building |= disk.initial;
            if let Some(warning) = disk.warning {
                status.warning = Some(format!("{}: {warning}", disk.id));
            }
        }
        if self.disks.is_empty() {
            status.warning = Some("未找到可访问的本机磁盘".into());
        }
        let mut state = self.shared.state.lock();
        status.revision = state.revision
            + u64::from(state.building != status.building || state.warning != status.warning);
        *state = status;
        self.disks.iter().any(|d| d.busy() || d.load)
    }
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
    settle(&mut owner, 1);
    assert!(owner.disks[0].path.is_file());
    std::fs::write(root.join("two.md"), "second").unwrap();
    settle(&mut owner, 2);
    owner.reconcile(drives(), true);
    assert_eq!(shared.volumes.read()["D"].1.read().len(), 2);
    settle(&mut owner, 2);
    owner.reconcile(vec![], false);
    assert!(shared.volumes.read().is_empty());
    owner.reconcile(drives(), false);
    settle(&mut owner, 2);
    assert!(!shared.state.lock().building);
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
    disk.load = false;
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
    assert!(!owner.disks[0].failed);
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
    assert!(disk.walk.is_some() && !disk.failed);
    assert!(disk.watch.is_none() && disk.retry.is_some());
    assert!(disk.warning.is_some());
    assert!(disk.pending.is_empty());
}
