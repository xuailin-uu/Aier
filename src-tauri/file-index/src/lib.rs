//! Native filename catalogue. The owner supplies trusted local roots and drives
//! the scan in batches. No shell, database, WebView or Everything dependency.
mod names;
use names::Names;
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

#[cfg(windows)]
mod administrator;
#[cfg(windows)]
mod broker;
#[cfg(windows)]
pub use administrator::{AdminReader, run_admin_reader};
#[cfg(windows)]
mod ntfs;
#[cfg(windows)]
pub use broker::run_service;
#[cfg(windows)]
mod ssd;
#[cfg(windows)]
pub use ntfs::{Cursor, Journal};
#[cfg(windows)]
pub use ssd::{Readers, solid_state};
mod query;
mod snapshot;
pub use query::{Hit, Page, Query};
pub use snapshot::SaveBatch;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Watch, background, volume};

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
pub fn cancelled() -> io::Error {
    io::ErrorKind::Interrupted.into()
}

fn mask(text: &str) -> u64 {
    text.bytes()
        .fold(0, |bits, b| bits | (1 << (b.to_ascii_lowercase() & 63)))
}

// The name table is already bounded by the catalogue budget. Store only the
// name and kind here, resolving metadata on visible hits as for NTFS records.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Row(u32);

impl Row {
    const DIRECTORY: u32 = 1 << 31;
    fn new(name: u32, directory: bool) -> Self {
        Self(name | if directory { Self::DIRECTORY } else { 0 })
    }
    fn name(self) -> u32 {
        self.0 & !Self::DIRECTORY
    }
    fn directory(self) -> bool {
        self.0 & Self::DIRECTORY != 0
    }
}

// Two boxed slices per B-tree entry, including node slack and allocation headers.
struct Folder {
    rows: Box<[Row]>,
    // A zero stamp always requires enumeration, including legacy and partial listings.
    stamp: u64,
}

#[cfg(not(windows))]
fn directory_stamp(path: &Path) -> u64 {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_dir() && !is_link(m))
        .and_then(|m| m.modified().ok()?.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos() as u64)
}
#[cfg(windows)]
use windows::directory_stamp;

const FOLDER_OVERHEAD: usize = 96 + size_of::<u64>();
const ROW_BYTES: usize = size_of::<Row>();

pub struct Index {
    root: PathBuf,
    excluded: PathBuf,
    folders: BTreeMap<Box<[u32]>, Folder>,
    names: Names,
    count: usize,
    used: usize,
    budget: usize,
    missed: HashSet<PathBuf>,
    deferred: Box<[u64]>,
    revision: u64,
    pub checkpoint: Option<(u64, i64)>,
    // A start cursor covers changes during a walk, never its completeness.
    pub resume_from: Option<(u64, i64)>,
    torn_tail: bool,
    #[cfg(windows)]
    admin: std::sync::Weak<AdminReader>,
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':', '\0']) && name != "." && name != ".."
}

impl Index {
    pub fn new(root: PathBuf, excluded: PathBuf, budget: usize) -> Self {
        Self {
            root,
            excluded,
            folders: BTreeMap::new(),
            names: Names::default(),
            count: 0,
            used: 0,
            budget,
            missed: HashSet::new(),
            deferred: Box::default(),
            revision: 0,
            checkpoint: None,
            resume_from: None,
            torn_tail: false,
            #[cfg(windows)]
            admin: std::sync::Weak::new(),
        }
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn missed(&self) -> usize {
        self.missed.len() + self.deferred.len()
    }
    // IDs belong to the volume and journal of this snapshot. They never
    // confer permission to enumerate a directory or to display its name.
    fn set_deferred(&mut self, mut ids: Vec<u64>) -> io::Result<()> {
        ids.sort_unstable();
        ids.dedup();
        if ids.as_slice() == self.deferred.as_ref() {
            return Ok(());
        }
        let old = size_of_val(&*self.deferred);
        let new = size_of_val(ids.as_slice());
        self.charge(new.saturating_sub(old))?;
        self.used -= old.saturating_sub(new);
        self.deferred = ids.into_boxed_slice();
        self.revision += 1;
        Ok(())
    }
    pub fn missed_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.missed.iter()
    }
    pub fn directory_count(&self) -> usize {
        self.folders.len()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn estimated_bytes(&self) -> usize {
        self.used
    }

    fn charge(&mut self, bytes: usize) -> io::Result<()> {
        if bytes > self.budget.saturating_sub(self.used) {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        self.used += bytes;
        Ok(())
    }

    fn intern(&mut self, raw: &str) -> io::Result<u32> {
        let (id, charge) = self
            .names
            .intern(raw, self.budget.saturating_sub(self.used))?;
        self.used += charge;
        Ok(id)
    }

    fn allowed(&self, path: &Path) -> bool {
        path.strip_prefix(&self.root).is_ok_and(|tail| {
            tail.components().all(
                |part| matches!(part, Component::Normal(s) if s.to_str().is_some_and(safe_name)),
            )
        }) && !path.starts_with(&self.excluded)
    }

    // Re-check each ancestor on watcher input too. Never follow a replaced
    // subtree into a junction, symlink, device or network target.
    fn check_folder(&self, folder: &Path) -> io::Result<()> {
        if !self.allowed(folder) {
            return Err(invalid());
        }
        for path in folder.ancestors() {
            let meta = fs::symlink_metadata(path)?;
            if is_link(&meta) || !meta.is_dir() {
                return Err(invalid());
            }
            if path == self.root {
                break;
            }
        }
        Ok(())
    }

    // Keys are component IDs relative to the trusted root. Prefix ranges still
    // describe whole subtrees without storing an absolute path per directory.
    fn key(&self, path: &Path) -> Option<Vec<u32>> {
        path.strip_prefix(&self.root)
            .ok()?
            .iter()
            .map(|s| self.names.id(s.to_str()?))
            .collect()
    }

    fn folder(&self, path: &Path) -> Option<&[Row]> {
        self.folders
            .get(self.key(path)?.as_slice())
            .map(|folder| &*folder.rows)
    }

    fn folder_path(&self, key: &[u32]) -> PathBuf {
        let mut path = self.root.clone();
        for &id in key {
            path.push(self.names.raw(id));
        }
        path
    }

    fn mark_missed(&mut self, path: &Path) -> io::Result<()> {
        if !self.missed.contains(path) {
            self.charge(96 + path.as_os_str().len())?;
            self.missed.insert(path.to_owned());
            self.revision += 1;
        }
        Ok(())
    }

    fn forget(&mut self, path: &Path) {
        if let Some(prefix) = self.key(path) {
            let range = (
                std::ops::Bound::Included(prefix.as_slice()),
                std::ops::Bound::Unbounded,
            );
            while let Some((key, _)) = self.folders.range::<[u32], _>(range).next()
                && key.starts_with(&prefix)
            {
                let key = key.clone();
                if let Some(entry) = self.folders.remove(&key) {
                    self.count -= entry.rows.len();
                    self.used -= FOLDER_OVERHEAD + size_of_val(&*key) + size_of_val(&*entry.rows);
                }
            }
        }
        self.missed.retain(|dir| {
            if dir.starts_with(path) {
                self.used -= 96 + dir.as_os_str().len();
                false
            } else {
                true
            }
        });
    }

    fn replace(&mut self, folder: PathBuf, rows: Vec<Row>, stamp: u64) -> io::Result<()> {
        if rows
            .windows(2)
            .any(|w| self.names.raw(w[0].name()) >= self.names.raw(w[1].name()))
        {
            return Err(invalid());
        }
        // A watcher or journal replay can report a folder before its parent.
        let mut key = Vec::new();
        for part in folder.strip_prefix(&self.root).map_err(|_| invalid())? {
            key.push(self.intern(part.to_str().ok_or_else(invalid)?)?);
        }
        let old = self.folders.get(key.as_slice());
        if old.is_some_and(|entry| entry.rows.as_ref() == rows && entry.stamp == stamp) {
            return Ok(());
        }
        let previous = old.map_or(0, |entry| entry.rows.len());
        let overhead = if old.is_none() {
            FOLDER_OVERHEAD + size_of_val(key.as_slice())
        } else {
            0
        };
        self.charge(overhead + rows.len().saturating_sub(previous) * ROW_BYTES)?;
        self.used -= previous.saturating_sub(rows.len()) * ROW_BYTES;
        self.count = self.count - previous + rows.len();
        self.folders.insert(
            key.into_boxed_slice(),
            Folder {
                rows: rows.into_boxed_slice(),
                stamp,
            },
        );
        self.revision += 1;
        Ok(())
    }

    /// Reconcile one directory. New/moved-in subtrees are queued once. On
    /// deletion the entire old subtree disappears before publishing this batch.
    pub fn refresh(&mut self, folder: &Path, stop: &dyn Fn() -> bool) -> io::Result<Vec<PathBuf>> {
        self.refresh_rows(folder, stop)?;
        Ok(self
            .folder(folder)
            .into_iter()
            .flatten()
            .filter(|row| row.directory())
            .map(|row| folder.join(self.names.raw(row.name())))
            .filter(|child| self.folder(child).is_none())
            .collect())
    }

    fn refresh_rows(&mut self, folder: &Path, stop: &dyn Fn() -> bool) -> io::Result<()> {
        if !self.allowed(folder) {
            return Err(invalid());
        }
        // Capture the stamp before enumeration so a concurrent change cannot
        // bless an older listing with a newer timestamp.
        let mut stamp = 0;
        let listing = self.check_folder(folder).and_then(|_| {
            stamp = directory_stamp(folder);
            fs::read_dir(folder)
        });
        let entries = match listing {
            Ok(it) => it,
            Err(e) => {
                #[cfg(windows)]
                if e.kind() == io::ErrorKind::PermissionDenied
                    && let Some(reader) = self.admin.upgrade()
                    && let Some(entries) = reader.list(folder, stop)
                {
                    let mut rows = Vec::with_capacity(entries.len());
                    for (name, directory) in entries {
                        if folder.join(&name) != self.excluded {
                            rows.push(Row::new(self.intern(&name)?, directory));
                        }
                    }
                    // Never mark an elevated listing unchanged for a subsequent normal scan.
                    return self.commit_listing(folder, rows, 0, false);
                }
                // If the whole volume goes offline, retain its last usable
                // generation. A child disappearing only invalidates that branch.
                if folder == self.root {
                    return Err(e);
                }
                // Repeated access denial has no new state to persist.
                if e.kind() != io::ErrorKind::NotFound
                    && self.missed.contains(folder)
                    && self.folder(folder).is_none()
                {
                    return Ok(());
                }
                self.forget(folder);
                self.revision += 1;
                if e.kind() != io::ErrorKind::NotFound {
                    self.mark_missed(folder)?;
                }
                return Ok(());
            }
        };
        let mut rows = Vec::new();
        let mut missing = false;
        for item in entries {
            if stop() {
                return Err(cancelled());
            }
            let Ok(item) = item else {
                missing = true;
                continue;
            };
            let Ok(meta) = item.metadata() else {
                missing = true;
                continue;
            };
            if is_link(&meta) || item.path() == self.excluded {
                continue;
            }
            let os = item.file_name();
            let Some(raw) = os.to_str().filter(|s| safe_name(s)) else {
                missing = true;
                continue;
            };
            let name = self.intern(raw)?;
            if rows.len() >= self.budget / ROW_BYTES {
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            rows.push(Row::new(name, meta.is_dir()));
        }
        self.commit_listing(folder, rows, stamp, missing)
    }

    fn commit_listing(
        &mut self,
        folder: &Path,
        mut rows: Vec<Row>,
        stamp: u64,
        mut missing: bool,
    ) -> io::Result<()> {
        // A rename during enumeration can yield the same name twice.
        // Keep one row and require another listing instead of failing the drive.
        rows.sort_unstable_by(|a, b| self.names.raw(a.name()).cmp(self.names.raw(b.name())));
        let listed = rows.len();
        rows.dedup_by_key(|r| r.name());
        missing |= listed != rows.len();
        let gone = if let Some(old) = self.folder(folder) {
            let current: HashSet<_> = rows
                .iter()
                .filter(|r| r.directory())
                .map(|r| r.name())
                .collect();
            old.iter()
                .filter(|r| r.directory() && !current.contains(&r.name()))
                .map(|r| folder.join(self.names.raw(r.name())))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        for path in gone {
            self.forget(&path);
        }
        self.replace(folder.to_owned(), rows, if missing { 0 } else { stamp })?;
        if missing {
            self.mark_missed(folder)?;
        } else if self.missed.remove(folder) {
            self.used -= 96 + folder.as_os_str().len();
            self.revision += 1;
        }
        Ok(())
    }
}

/// Depth-first reconciliation. Keep one path and one row offset per ancestor.
/// The owner queues external changes until this walk finishes, so the sorted
/// rows of each open ancestor stay stable between time slices.
pub struct Walk {
    path: PathBuf,
    offsets: Vec<usize>,
    verify: bool,
    resume: bool,
    #[cfg(windows)]
    prefetched: Option<ssd::Pipeline>,
}

impl Walk {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offsets: Vec::new(),
            verify: false,
            resume: false,
            #[cfg(windows)]
            prefetched: None,
        }
    }

    /// Revisit cached parents before children. Even if the parent is unchanged,
    /// a nested directory may have changed while the application was closed.
    pub fn reconcile(path: PathBuf) -> Self {
        Self {
            verify: true,
            ..Self::new(path)
        }
    }

    /// A validated USN replay covers concurrent edits. Traverse known
    /// ancestors in memory and issue reads only for the unfinished frontier.
    pub fn resume(path: PathBuf) -> Self {
        Self {
            resume: true,
            ..Self::reconcile(path)
        }
    }

    pub fn step_recorded(
        &mut self,
        index: &mut Index,
        batch: &mut SaveBatch,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<bool> {
        let path = self.path.clone();
        let revision = index.revision();
        let more = self.step(index, stop)?;
        if index.revision() != revision {
            batch.record(index, &path)
        }
        Ok(more)
    }

    /// Refresh one folder. Returns true if another folder is ready.
    pub fn step(&mut self, index: &mut Index, stop: &dyn Fn() -> bool) -> io::Result<bool> {
        if stop() {
            return Err(cancelled());
        }
        #[cfg(windows)]
        if let Some(mut pipeline) = self.prefetched.take() {
            let result = pipeline.step(self, index, stop);
            if matches!(result, Ok(true)) {
                self.prefetched = Some(pipeline);
            }
            return result;
        }
        let unchanged = self.verify
            && index
                .key(&self.path)
                .and_then(|key| index.folders.get(key.as_slice()))
                .is_some_and(|entry| {
                    self.resume || (entry.stamp != 0 && entry.stamp == directory_stamp(&self.path))
                });
        if !unchanged {
            index.refresh_rows(&self.path, stop)?;
        }
        self.offsets.push(0);
        self.advance(index, stop)
    }

    fn advance(&mut self, index: &Index, stop: &dyn Fn() -> bool) -> io::Result<bool> {
        while let Some(offset) = self.offsets.last_mut() {
            if let Some(rows) = index.folder(&self.path) {
                for row in rows.get(*offset..).ok_or_else(invalid)? {
                    if *offset % 2048 == 0 && stop() {
                        return Err(cancelled());
                    }
                    *offset += 1;
                    if row.directory() {
                        self.path.push(index.names.raw(row.name()));
                        if self.verify || index.folder(&self.path).is_none() {
                            return Ok(true);
                        }
                        self.path.pop();
                    }
                }
            }
            self.offsets.pop();
            self.path.pop();
        }
        Ok(false)
    }
}

#[cfg(test)]
#[test]
fn compact_directory_keys_charge_exact_budget_and_release_only_removed_subtree() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for prefix in ["a", "ab"] {
        let folder = root.join(prefix).join("相同名称");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("child.txt"), "value").unwrap();
    }
    let build = |budget| -> io::Result<Index> {
        let mut index = Index::new(root.into(), root.join(".cache"), budget);
        let mut walk = Walk::new(root.into());
        while walk.step(&mut index, &|| false)? {}
        Ok(index)
    };
    let budget = build(1024 * 1024).unwrap().estimated_bytes();
    assert_eq!(
        build(budget - 1).err().unwrap().kind(),
        io::ErrorKind::OutOfMemory
    );
    let mut index = build(budget).unwrap();
    assert_eq!(index.len(), 6);
    let subtree = root.join("a");
    index.forget(&subtree);
    assert_eq!(index.len(), 4);
    assert!(index.estimated_bytes() < budget);
    let mut page = Page::default();
    Query::parse("child.txt", false, false, None)
        .unwrap()
        .append(&index, 0, 2, &mut page, &|| false)
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.hits[0].path, root.join("ab/相同名称/child.txt"));
    let mut walk = Walk::new(subtree);
    while walk.step(&mut index, &|| false).unwrap() {}
    assert_eq!(index.estimated_bytes(), budget);
    assert_eq!(index.len(), 6);
}
