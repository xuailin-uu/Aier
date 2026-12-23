//! Native filename catalogue. The owner supplies trusted local roots and drives
//! the scan in batches. No shell, database, WebView or Everything dependency.
use pinyin::ToPinyin;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

#[cfg(windows)]
mod ntfs;
#[cfg(windows)]
pub use ntfs::{Cursor, Journal};
mod query;
mod snapshot;
pub use query::{Hit, Page, Query};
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

struct Name {
    raw: Arc<str>,
    folded: Option<Box<str>>,
    spell: Option<Box<str>>,
    bits: u64,
}
impl Name {
    fn new(raw: Arc<str>) -> Self {
        let lower = raw.to_lowercase();
        let mut bits = mask(&lower);
        let spell = if lower.chars().any(|c| c.to_pinyin().is_some()) {
            let mut full = String::new();
            let mut initials = String::new();
            for c in lower.chars() {
                if let Some(py) = c.to_pinyin() {
                    full.push_str(py.plain());
                    initials.push_str(&py.plain()[..1]);
                } else {
                    full.push(c);
                    initials.push(c);
                }
            }
            full.push('\0');
            full.push_str(&initials);
            bits |= mask(&full);
            Some(full.into_boxed_str())
        } else {
            None
        };
        let folded = (lower != raw.as_ref()).then(|| lower.into_boxed_str());
        Self {
            raw,
            folded,
            spell,
            bits,
        }
    }
    fn lower(&self) -> &str {
        self.folded.as_deref().unwrap_or(&self.raw)
    }
}

// The name table is already bounded by the catalogue budget. Store only the
// name and kind here, resolving metadata on visible hits as for NTFS records.
#[derive(Clone, Copy)]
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
const FOLDER_OVERHEAD: usize = 96;
const ROW_BYTES: usize = size_of::<Row>();

pub struct Index {
    root: PathBuf,
    excluded: PathBuf,
    folders: BTreeMap<Box<[u32]>, Box<[Row]>>,
    names: Vec<Name>,
    ids: HashMap<Arc<str>, u32>,
    count: usize,
    used: usize,
    budget: usize,
    missed: HashSet<PathBuf>,
    revision: u64,
    pub checkpoint: Option<(u64, i64)>,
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
            names: Vec::new(),
            ids: HashMap::new(),
            count: 0,
            used: 0,
            budget,
            missed: HashSet::new(),
            revision: 0,
            checkpoint: None,
        }
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn missed(&self) -> usize {
        self.missed.len()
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
        if let Some(id) = self.ids.get(raw) {
            return Ok(*id);
        }
        if !safe_name(raw) {
            return Err(invalid());
        }
        let id = u32::try_from(self.names.len()).map_err(|_| invalid())?;
        if id >= Row::DIRECTORY {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        let name = Name::new(Arc::from(raw));
        // Include hash table buckets, string allocations and vector slack.
        self.charge(
            160 + raw.len()
                + name.folded.as_ref().map_or(0, |s| s.len())
                + name.spell.as_ref().map_or(0, |s| s.len()),
        )?;
        self.ids.insert(name.raw.clone(), id);
        self.names.push(name);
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
            .map(|s| self.ids.get(s.to_str()?).copied())
            .collect()
    }

    fn folder(&self, path: &Path) -> Option<&[Row]> {
        self.folders
            .get(self.key(path)?.as_slice())
            .map(AsRef::as_ref)
    }

    fn folder_path(&self, key: &[u32]) -> PathBuf {
        let mut path = self.root.clone();
        for &id in key {
            path.push(&*self.names[id as usize].raw);
        }
        path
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
                if let Some(rows) = self.folders.remove(&key) {
                    self.count -= rows.len();
                    self.used -= FOLDER_OVERHEAD + size_of_val(&*key) + size_of_val(&*rows);
                }
            }
        }
        self.missed.retain(|dir| !dir.starts_with(path));
    }

    fn replace(&mut self, folder: PathBuf, mut rows: Vec<Row>) -> io::Result<()> {
        rows.sort_unstable_by(|a, b| {
            self.names[a.name() as usize]
                .raw
                .cmp(&self.names[b.name() as usize].raw)
        });
        if rows.windows(2).any(|w| w[0].name() == w[1].name()) {
            return Err(invalid());
        }
        // A watcher or journal replay can report a folder before its parent.
        let mut key = Vec::new();
        for part in folder.strip_prefix(&self.root).map_err(|_| invalid())? {
            key.push(self.intern(part.to_str().ok_or_else(invalid)?)?);
        }
        let old = self.folders.get(key.as_slice());
        let previous = old.map_or(0, |rows| rows.len());
        let overhead = if old.is_none() {
            FOLDER_OVERHEAD + size_of_val(key.as_slice())
        } else {
            0
        };
        self.charge(overhead + rows.len().saturating_sub(previous) * ROW_BYTES)?;
        self.used -= previous.saturating_sub(rows.len()) * ROW_BYTES;
        self.count = self.count - previous + rows.len();
        self.folders
            .insert(key.into_boxed_slice(), rows.into_boxed_slice());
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
            .map(|row| folder.join(&*self.names[row.name() as usize].raw))
            .filter(|child| self.folder(child).is_none())
            .collect())
    }

    fn refresh_rows(&mut self, folder: &Path, stop: &dyn Fn() -> bool) -> io::Result<()> {
        if !self.allowed(folder) {
            return Err(invalid());
        }
        let listing = self.check_folder(folder).and_then(|_| fs::read_dir(folder));
        let entries = match listing {
            Ok(it) => it,
            Err(e) => {
                self.forget(folder);
                self.revision += 1;
                if e.kind() != io::ErrorKind::NotFound {
                    self.missed.insert(folder.to_owned());
                }
                if folder == self.root {
                    return Err(e);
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
        let gone = if let Some(old) = self.folder(folder) {
            let current: HashSet<_> = rows
                .iter()
                .filter(|r| r.directory())
                .map(|r| r.name())
                .collect();
            old.iter()
                .filter(|r| r.directory() && !current.contains(&r.name()))
                .map(|r| folder.join(&*self.names[r.name() as usize].raw))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        for path in gone {
            self.forget(&path);
        }
        self.replace(folder.to_owned(), rows)?;
        if missing {
            self.missed.insert(folder.to_owned());
        } else {
            self.missed.remove(folder);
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
}

impl Walk {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offsets: Vec::new(),
        }
    }

    /// Refresh one folder. Returns true if another folder is ready.
    pub fn step(&mut self, index: &mut Index, stop: &dyn Fn() -> bool) -> io::Result<bool> {
        if stop() {
            return Err(cancelled());
        }
        index.refresh_rows(&self.path, stop)?;
        self.offsets.push(0);
        while let Some(offset) = self.offsets.last_mut() {
            if let Some(rows) = index.folder(&self.path) {
                for row in rows.get(*offset..).ok_or_else(invalid)? {
                    if *offset % 2048 == 0 && stop() {
                        return Err(cancelled());
                    }
                    *offset += 1;
                    if row.directory() {
                        self.path.push(&*index.names[row.name() as usize].raw);
                        if index.folder(&self.path).is_none() {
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
