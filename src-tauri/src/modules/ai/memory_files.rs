use super::{memory::*, projects};
use crate::error::{AppErrorDto, AppResult};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

pub(crate) const INDEX_BYTES: usize = 25_000;
const INDEX_ENTRIES: usize = 200;
// Retain the desktop memory repository's existing hard storage budgets.
const STORAGE_ENTRIES: usize = 8192;
const STORAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct MemoryFiles {
    root: PathBuf,
    slots: Arc<Semaphore>,
    published: Arc<RwLock<Option<Arc<Catalog>>>>,
    preloaded: Arc<RwLock<Option<Preloaded>>>,
    writer: Arc<tokio::sync::Mutex<()>>,
    loading: Arc<AtomicBool>,
    loaded: Arc<Notify>,
}

struct Preloaded {
    scope: String,
    revision: u64,
    text: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Catalog {
    entries: Vec<Entry>,
    evidence: Vec<Evidence>,
    barriers: BTreeMap<String, i64>,
    receipts: BTreeMap<String, Vec<String>>,
    revision: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub scope: String,
    pub topic: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rule: String,
    pub category: MemoryCategory,
    pub revision: u32,
    keywords: Vec<String>,
    updated: i64,
    sequence: i64,
    explicit: bool,
    sources: BTreeSet<String>,
    expires: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Evidence {
    entry: Entry,
    opposite: bool,
}

#[derive(Default, Serialize)]
pub(crate) struct MemorySnapshot {
    pub text: String,
    pub revision: String,
}

fn storage_error(_: impl std::fmt::Display) -> AppErrorDto {
    AppErrorDto::new("ai.agent_memory_unavailable", "无法读写本机记忆文件").retryable()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn key(scope: &str, topic: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{scope}\0{}", normalized(topic)).as_bytes())
    )
}

fn is_redirect(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn checked_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_redirect(&metadata) {
        return Err(io::Error::other("redirected memory directory"));
    }
    Ok(())
}

fn regular_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !is_redirect(&metadata) => Ok(true),
        Ok(_) => Err(io::Error::other("redirected memory file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    regular_file(path)?;
    let mut file = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| io::Error::other("missing memory directory"))?,
    )?;
    file.write_all(contents)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    fs::File::open(
        path.parent()
            .ok_or_else(|| io::Error::other("missing memory directory"))?,
    )?
    .sync_all()?;
    Ok(())
}

fn words(text: &str) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    for word in text.split(|c: char| !(c.is_alphanumeric() || "_./-".contains(c))) {
        if word.chars().count() > 1 {
            terms.insert(word.to_lowercase());
        }
    }
    let mut previous = None;
    for ch in text.chars() {
        if ('\u{3400}'..='\u{9fff}').contains(&ch) {
            if let Some(prior) = previous {
                terms.insert(format!("{prior}{ch}"));
            }
            previous = Some(ch);
        } else {
            previous = None;
        }
    }
    terms
}

impl Entry {
    fn active(&self) -> bool {
        self.expires.is_none_or(|end| end > chrono::Utc::now())
    }

    fn score(&self, phrase: &str, query: &BTreeSet<String>) -> usize {
        let data = format!("{} {} {}", self.topic, self.keywords.join(" "), self.rule);
        if query.is_empty() {
            return usize::from(!phrase.is_empty() && data.to_lowercase().contains(phrase));
        }
        let overlap = words(&data).intersection(query).count();
        overlap + usize::from(data.to_lowercase().contains(phrase)) * query.len()
    }

    fn row(&self) -> String {
        let scope = if self.scope.is_empty() {
            "global"
        } else {
            "project"
        };
        format!(
            "- [{scope}/{}] {} — {} ({}) [detail](/memory/{}.md)\n",
            self.category.name(),
            self.topic,
            self.rule,
            self.keywords.join(", "),
            self.id
        )
    }

    fn detail(&self) -> String {
        format!(
            "# {}\n\nType: {}\n\n{}\n",
            self.topic,
            self.category.name(),
            self.rule
        )
    }

    fn visible_in(&self, scope: &str) -> bool {
        self.scope.is_empty() || self.scope == scope
    }

    fn candidate(&self, active: bool) -> Candidate {
        Candidate {
            id: self.id.clone(),
            topic: self.topic.clone(),
            rule: self.rule.clone(),
            personal: self.scope.is_empty(),
            revision: self.revision.into(),
            state: if active { "active" } else { "candidate" }.into(),
        }
    }
}

impl MemoryFiles {
    pub fn new(root: PathBuf, slots: Arc<Semaphore>) -> Self {
        Self {
            root,
            slots,
            published: Arc::default(),
            preloaded: Arc::default(),
            writer: Arc::default(),
            loading: Arc::default(),
            loaded: Arc::default(),
        }
    }

    fn scope_dir(&self, scope: &str) -> io::Result<PathBuf> {
        let path = if scope.is_empty() {
            self.root.join("global")
        } else {
            let projects = self.root.join("projects");
            checked_directory(&projects)?;
            projects.join(format!("{:x}", Sha256::digest(scope.as_bytes())))
        };
        checked_directory(&path)?;
        Ok(path)
    }

    fn detail_path(&self, entry: &Entry) -> io::Result<PathBuf> {
        let id = Uuid::parse_str(&entry.id).map_err(io::Error::other)?;
        let entries = self.scope_dir(&entry.scope)?.join("entries");
        checked_directory(&entries)?;
        Ok(entries.join(format!("{id}-{}.md", entry.revision)))
    }

    fn write_indexes(
        &self,
        catalog: &Catalog,
        scopes: impl IntoIterator<Item = String>,
    ) -> AppResult<()> {
        for scope in scopes {
            let path = self
                .scope_dir(&scope)
                .map_err(storage_error)?
                .join("MEMORY.md");
            let mut entries: Vec<_> = catalog
                .entries
                .iter()
                .filter(|entry| entry.scope == scope)
                .collect();
            entries.sort_by_key(|entry| (std::cmp::Reverse(entry.updated), &entry.id));
            let mut index = String::from("# MEMORY\n\n");
            for entry in entries {
                index.push_str(&entry.row().replace("/memory/", "entries/").replace(
                    &format!("{}.md)", entry.id),
                    &format!("{}-{}.md)", entry.id, entry.revision),
                ));
            }
            if !regular_file(&path).map_err(storage_error)?
                || fs::read(&path).map_err(storage_error)? != index.as_bytes()
            {
                replace(&path, index.as_bytes()).map_err(storage_error)?;
            }
        }
        Ok(())
    }

    fn load(&self) -> AppResult<Catalog> {
        let path = self.root.join("catalog.json");
        if !regular_file(&path).map_err(storage_error)? {
            return Ok(Catalog::default());
        }
        let mut catalog: Catalog = serde_json::from_slice(&fs::read(path).map_err(storage_error)?)
            .map_err(storage_error)?;
        if let Some(cached) = self
            .catalog()
            .filter(|cached| cached.revision == catalog.revision)
        {
            return Ok((*cached).clone());
        }
        for entry in &mut catalog.entries {
            let path = self.detail_path(entry).map_err(storage_error)?;
            if !regular_file(&path).map_err(storage_error)? {
                return Err(storage_error("published memory detail is missing"));
            }
            let body = fs::read_to_string(path).map_err(storage_error)?;
            entry.rule = body
                .splitn(3, "\n\n")
                .nth(2)
                .map(str::trim)
                .filter(|body| valid_rule(body))
                .ok_or_else(invalid)?
                .to_owned();
        }
        Ok(catalog)
    }

    fn collect_details(&self, catalog: &Catalog) -> io::Result<()> {
        let mut directories = vec![self.scope_dir("")?];
        let projects = self.root.join("projects");
        checked_directory(&projects)?;
        for project in fs::read_dir(projects)? {
            let project = project?;
            if project.file_name().to_str().is_some_and(|name| {
                name.len() == 64 && name.bytes().all(|ch| ch.is_ascii_hexdigit())
            }) && project.file_type()?.is_dir()
                && !is_redirect(&fs::symlink_metadata(project.path())?)
            {
                directories.push(project.path());
            }
        }
        let live: BTreeSet<_> = catalog
            .entries
            .iter()
            .map(|entry| self.detail_path(entry))
            .collect::<io::Result<_>>()?;
        for directory in directories {
            let details = directory.join("entries");
            checked_directory(&details)?;
            for detail in fs::read_dir(details)? {
                let path = detail?.path();
                let managed = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| stem.rsplit_once('-'))
                    .is_some_and(|(id, revision)| {
                        Uuid::parse_str(id).is_ok() && revision.parse::<u32>().is_ok()
                    });
                if managed
                    && path.extension().and_then(|ext| ext.to_str()) == Some("md")
                    && !live.contains(&path)
                    && regular_file(&path)?
                {
                    fs::remove_file(path)?;
                }
            }
            let index = directory.join("MEMORY.md");
            if !live.iter().any(|file| file.starts_with(&directory)) && regular_file(&index)? {
                replace(&index, b"# MEMORY\n\n")?;
            }
        }
        Ok(())
    }

    // The catalogue replacement is the commit point. Restore derived indexes
    // from it before publishing a snapshot after interruption.
    async fn transaction<T: Send + 'static>(
        &self,
        apply: impl FnOnce(&mut Catalog) -> AppResult<(T, bool)> + Send + 'static,
    ) -> AppResult<T> {
        let files = self.clone();
        let _writer = self.writer.lock().await;
        projects::blocking(self.slots.clone(), move || {
            if let Some(parent) = files.root.parent() {
                fs::create_dir_all(parent).map_err(storage_error)?;
            }
            checked_directory(&files.root).map_err(storage_error)?;
            let path = files.root.join("write.lock");
            regular_file(&path).map_err(storage_error)?;
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .read(true)
                .open(path)
                .map_err(storage_error)?;
            lock.try_lock().map_err(storage_error)?;
            let opening = files.catalog().is_none();
            let mut current = files.load()?;
            let previous = current.entries.clone();
            let previous_count = previous.len() + current.evidence.len();
            let (result, changed) = apply(&mut current)?;
            let count = current.entries.len() + current.evidence.len();
            if changed && count > STORAGE_ENTRIES && count > previous_count {
                return Err(AppErrorDto::new("ai.memory_full", "本地记忆已满，请先清理"));
            }
            let published_manifest = if changed {
                current.revision += 1;
                let mut manifest = current.clone();
                for entry in &mut manifest.entries {
                    entry.rule.clear();
                }
                let bytes = serde_json::to_vec(&manifest).map_err(storage_error)?;
                let size = bytes.len().saturating_add(
                    current
                        .entries
                        .iter()
                        .map(|entry| entry.rule.len() + entry.row().len())
                        .sum::<usize>(),
                );
                if size >= STORAGE_BYTES && count >= previous_count {
                    let prior = fs::metadata(files.root.join("catalog.json"))
                        .map_or(0, |meta| meta.len() as usize)
                        .saturating_add(
                            previous
                                .iter()
                                .map(|entry| entry.rule.len() + entry.row().len())
                                .sum::<usize>(),
                        );
                    if size > prior {
                        return Err(AppErrorDto::new("ai.memory_full", "本地记忆已满，请先清理"));
                    }
                }
                Some(bytes)
            } else {
                None
            };
            let old: BTreeMap<_, _> = previous
                .iter()
                .map(|entry| (&entry.id, entry.revision))
                .collect();
            let new: BTreeMap<_, _> = current
                .entries
                .iter()
                .map(|entry| (&entry.id, entry.revision))
                .collect();
            let scopes: BTreeSet<_> = if opening {
                current
                    .entries
                    .iter()
                    .map(|entry| entry.scope.clone())
                    .chain([String::new()])
                    .collect()
            } else {
                previous
                    .iter()
                    .chain(&current.entries)
                    .filter(|entry| old.get(&entry.id) != new.get(&entry.id))
                    .map(|entry| entry.scope.clone())
                    .collect()
            };
            if changed {
                for entry in &current.entries {
                    if old.get(&entry.id) != Some(&entry.revision) {
                        let path = files.detail_path(entry).map_err(storage_error)?;
                        replace(&path, entry.detail().as_bytes()).map_err(storage_error)?;
                    }
                }
            }
            files.write_indexes(&current, scopes)?;
            if let Some(body) = published_manifest {
                replace(&files.root.join("catalog.json"), &body).map_err(storage_error)?;
            }
            if opening && let Err(error) = files.collect_details(&current) {
                tracing::warn!(kind=?error.kind(), "memory file recovery cleanup deferred");
            }
            for entry in &previous {
                if new.get(&entry.id) != Some(&entry.revision) {
                    if let Err(error) =
                        fs::remove_file(files.detail_path(entry).map_err(storage_error)?)
                        && error.kind() != io::ErrorKind::NotFound
                    {
                        tracing::warn!(kind=?error.kind(), "memory detail cleanup deferred");
                    }
                }
            }
            *files.published.write() = Some(Arc::new(current));
            if changed {
                let prior_scope = files
                    .preloaded
                    .read()
                    .as_ref()
                    .map(|state| state.scope.clone());
                if let Some(scope) = prior_scope {
                    files.preload(&scope);
                }
            }
            Ok(result)
        })
        .await
    }

    pub async fn prepare(&self) -> AppResult<()> {
        if self.catalog().is_some() {
            return Ok(());
        }
        self.transaction(|_| Ok(((), false))).await
    }

    pub fn begin_loading(&self) {
        self.loading.store(true, Ordering::Release);
    }

    pub fn end_loading(&self) {
        self.loading.store(false, Ordering::Release);
        self.loaded.notify_waiters();
    }

    pub async fn wait_for_initial_load(&self) {
        loop {
            let loaded = self.loaded.notified();
            if !self.loading.load(Ordering::Acquire) {
                return;
            }
            loaded.await;
        }
    }

    pub async fn refresh(&self) -> AppResult<()> {
        self.transaction(|_| Ok(((), false))).await
    }

    pub fn revision(&self) -> Option<i64> {
        self.catalog()
            .and_then(|catalog| i64::try_from(catalog.revision).ok())
    }

    fn catalog(&self) -> Option<Arc<Catalog>> {
        self.published.read().clone()
    }

    fn index(catalog: &Catalog, scope: &str) -> String {
        let mut text = String::new();
        let mut rows: Vec<_> = catalog
            .entries
            .iter()
            .filter(|row| row.visible_in(scope) && row.active())
            .collect();
        rows.sort_by_key(|row| (std::cmp::Reverse(row.updated), &row.id));
        for row in rows.into_iter().take(INDEX_ENTRIES) {
            let line = row.row();
            if text.len() + line.len() > INDEX_BYTES {
                break;
            }
            text.push_str(&line);
        }
        text
    }

    pub fn preload(&self, scope: &str) {
        if let Some(catalog) = self.catalog() {
            *self.preloaded.write() = Some(Preloaded {
                scope: scope.into(),
                revision: catalog.revision,
                text: Self::index(&catalog, scope),
            });
        }
    }

    pub fn snapshot(&self, scope: &str, enabled: bool) -> MemorySnapshot {
        let Some(catalog) = self.catalog() else {
            return MemorySnapshot::default();
        };
        let text = if !enabled {
            String::new()
        } else {
            self.preloaded
                .read()
                .as_ref()
                .filter(|value| {
                    value.scope == scope
                        && value.revision == catalog.revision
                        && !catalog
                            .entries
                            .iter()
                            .any(|entry| entry.visible_in(scope) && !entry.active())
                })
                .map(|value| value.text.clone())
                .unwrap_or_else(|| Self::index(&catalog, scope))
        };
        MemorySnapshot {
            text,
            revision: format!("{}:{enabled}", catalog.revision),
        }
    }

    pub fn search(&self, scope: &str, query: &str) -> Vec<Entry> {
        let Some(catalog) = self.catalog() else {
            return Vec::new();
        };
        let needle = normalized(query);
        let query = words(&needle);
        let mut entries: Vec<_> = catalog
            .entries
            .iter()
            .filter(|row| row.visible_in(scope) && row.active())
            .filter_map(|row| {
                let score = row.score(&needle, &query);
                (needle.is_empty() || score > 0).then_some((score, row))
            })
            .collect();
        entries.sort_by_key(|(score, row)| {
            (
                std::cmp::Reverse((*score, !row.scope.is_empty(), row.updated)),
                &row.id,
            )
        });
        entries.into_iter().map(|(_, row)| row.clone()).collect()
    }

    pub fn detail(&self, scope: &str, id: &str) -> Option<String> {
        self.catalog()?
            .entries
            .iter()
            .find(|entry| entry.id == id && entry.visible_in(scope) && entry.active())
            .map(Entry::detail)
    }

    pub fn list(&self) -> Vec<Entry> {
        let Some(catalog) = self.catalog() else {
            return Vec::new();
        };
        let mut entries = catalog.entries.clone();
        entries.sort_by_key(|entry| (std::cmp::Reverse(entry.updated), entry.id.clone()));
        entries
    }

    pub fn peers(&self, scope: &str, query: &str) -> Vec<Candidate> {
        let Some(catalog) = self.catalog() else {
            return Vec::new();
        };
        let phrase = normalized(query);
        let tokens = words(&phrase);
        let mut candidates: Vec<_> = catalog
            .entries
            .iter()
            .map(|entry| (entry, true))
            .chain(catalog.evidence.iter().map(|ev| (&ev.entry, false)))
            .filter(|(row, _)| row.visible_in(scope) && row.active())
            .collect();
        candidates.sort_by_key(|(row, active)| {
            std::cmp::Reverse((row.score(&phrase, &tokens), *active, row.updated))
        });
        candidates
            .into_iter()
            .take(12)
            .map(|(entry, active)| entry.candidate(active))
            .collect()
    }

    pub async fn change(&self, action: AiMemoryChange, through: i64) -> AppResult<()> {
        self.transaction(move |catalog| {
            let (id, revision, edit) = match action {
                AiMemoryChange::Edit { id, revision, rule } if valid_rule(&rule) => {
                    (id, revision, Some(rule))
                }
                AiMemoryChange::Forget { id, revision } => (id, revision, None),
                _ => return Err(invalid()),
            };
            let Some(index) = catalog.entries.iter().position(|entry| entry.id == id) else {
                return if edit.is_none() {
                    Ok(((), false))
                } else {
                    Err(conflict())
                };
            };
            let entry = &mut catalog.entries[index];
            if entry.revision != revision {
                return Err(conflict());
            }
            let subject = key(&entry.scope, &entry.topic);
            catalog
                .evidence
                .retain(|ev| key(&ev.entry.scope, &ev.entry.topic) != subject);
            if let Some(rule) = edit {
                entry.rule = rule.trim().into();
                entry.revision += 1;
                entry.updated = now();
                entry.sequence = through;
                entry.explicit = true;
            } else {
                catalog.barriers.insert(subject, through);
                catalog.entries.remove(index);
            }
            Ok(((), true))
        })
        .await
    }

    pub async fn withdraw(&self, sources: BTreeSet<String>) -> AppResult<()> {
        if sources.is_empty() {
            return Ok(());
        }
        self.transaction(move |catalog| {
            let mut changed = false;
            let mut remaining = Vec::new();
            catalog.entries.retain_mut(|entry| {
                let before = entry.sources.len();
                entry.sources.retain(|source| !sources.contains(source));
                changed |= before != entry.sources.len();
                let visible = entry.explicit || entry.sources.len() >= 2;
                if !visible && !entry.sources.is_empty() {
                    remaining.push(Evidence {
                        entry: entry.clone(),
                        opposite: false,
                    });
                }
                visible
            });
            catalog.evidence.retain_mut(|ev| {
                let before = ev.entry.sources.len();
                ev.entry.sources.retain(|source| !sources.contains(source));
                changed |= before != ev.entry.sources.len();
                !ev.entry.sources.is_empty()
            });
            catalog.evidence.extend(remaining);
            Ok(((), changed))
        })
        .await
    }

    pub async fn commit(
        &self,
        job: &Job,
        peers: Vec<Candidate>,
        judgment: Judgment,
        through: i64,
        unfinished: Vec<String>,
    ) -> AppResult<Vec<String>> {
        let operation = format!("{}:{}", job.seq, job.cursor);
        let seq = job.seq;
        let source = job.source.clone();
        let scope = job.scope.clone();
        self.transaction(move |catalog| {
            if let Some(receipt) = catalog.receipts.get(&operation) {
                return Ok((receipt.clone(), false));
            }
            let mut results = Vec::new();
            for item in judgment.items {
                results.push(apply(catalog, &scope, &source, seq, through, &peers, item)?.into());
            }
            if results.is_empty() {
                return Ok((results, false));
            }
            // Do not discard the receipt of a deferred job that has published
            // files but has not yet acknowledged the queue transaction.
            catalog.receipts.retain(|key, _| unfinished.contains(key));
            catalog.receipts.insert(operation, results.clone());
            Ok((results, true))
        })
        .await
    }
}

fn apply(
    catalog: &mut Catalog,
    scope: &str,
    source: &str,
    seq: i64,
    through: i64,
    peers: &[Candidate],
    item: Proposal,
) -> AppResult<&'static str> {
    let scope = if item.personal { "" } else { scope };
    let category = item.category.ok_or_else(invalid)?;
    if scope.is_empty() && (!item.personal || category == MemoryCategory::Project) {
        return Err(invalid());
    }
    let target = item
        .target
        .as_ref()
        .and_then(|id| peers.iter().find(|peer| &peer.id == id));
    let topic = target.map_or(item.topic.trim(), |peer| &peer.topic);
    let subject = key(scope, topic);
    if catalog
        .barriers
        .get(&subject)
        .is_some_and(|cutoff| *cutoff >= seq)
    {
        return Ok("已忽略删除前的旧请求");
    }
    let index = catalog
        .entries
        .iter()
        .position(|row| key(&row.scope, &row.topic) == subject);
    if let Some(row) = index.map(|index| &catalog.entries[index]) {
        if row.sequence >= seq {
            return Ok("已保留当前记忆");
        }
        if target.is_some_and(|peer| {
            peer.state == "active"
                && (row.id != peer.id || i64::from(row.revision) != peer.revision)
        }) {
            return Err(conflict());
        }
    } else if target.is_some_and(|peer| peer.state == "active") {
        return Err(conflict());
    }
    if item.intent == Intent::Forget {
        let removed = index.is_some()
            || catalog
                .evidence
                .iter()
                .any(|ev| key(&ev.entry.scope, &ev.entry.topic) == subject);
        if !removed {
            return Err(conflict());
        }
        catalog.barriers.insert(subject.clone(), through);
        catalog
            .evidence
            .retain(|ev| key(&ev.entry.scope, &ev.entry.topic) != subject);
        if let Some(index) = index {
            catalog.entries.remove(index);
        }
        return Ok("已忘记");
    }
    let expires = item
        .expires
        .as_deref()
        .map(str::parse)
        .transpose()
        .map_err(|_| invalid())?;
    if expires.is_some_and(|end| end <= chrono::Utc::now()) {
        return Ok("该要求已过期");
    }
    let explicit = matches!(item.intent, Intent::Remember | Intent::Replace);
    let opposite = item.relation == Relation::Opposite;
    let existing = index.map(|index| &catalog.entries[index]);
    let mut rule = item.rule.trim().to_owned();
    let mut sources = BTreeSet::from([source.to_owned()]);
    if !opposite
        && !explicit
        && let Some(entry) = existing
    {
        sources.extend(entry.sources.iter().cloned());
        rule = entry.rule.clone();
    }
    for ev in &catalog.evidence {
        if key(&ev.entry.scope, &ev.entry.topic) == subject
            && ev.opposite == opposite
            && (item.relation == Relation::Same || normalized(&ev.entry.rule) == normalized(&rule))
        {
            sources.extend(ev.entry.sources.iter().cloned());
        }
    }
    let id = existing
        .map(|row| row.id.clone())
        .or_else(|| target.map(|peer| peer.id.clone()))
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let row = Entry {
        id,
        scope: scope.into(),
        topic: topic.into(),
        rule,
        category,
        revision: existing.map_or(1, |row| row.revision + 1),
        keywords: item
            .keywords
            .into_iter()
            .filter(|word| valid_rule(word))
            .collect(),
        updated: now(),
        sequence: seq,
        explicit: explicit || !opposite && existing.is_some_and(|row| row.explicit),
        sources,
        expires,
    };
    if !explicit && (opposite || existing.is_none()) && row.sources.len() < 2 {
        catalog.evidence.retain(|ev| {
            key(&ev.entry.scope, &ev.entry.topic) != subject || ev.opposite != opposite
        });
        catalog.evidence.push(Evidence {
            entry: row,
            opposite,
        });
        return Ok("已收到纠正");
    }
    catalog
        .evidence
        .retain(|ev| key(&ev.entry.scope, &ev.entry.topic) != subject);
    if let Some(index) = index {
        catalog.entries[index] = row;
        Ok("已更新记忆")
    } else {
        catalog.entries.push(row);
        Ok("已记住")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(root: &Path) -> MemoryFiles {
        MemoryFiles::new(root.join("ai-memory"), Arc::new(Semaphore::new(1)))
    }

    fn job(seq: i64, scope: &str) -> Job {
        Job {
            seq,
            scope: scope.into(),
            source: format!("user-{seq}"),
            lease: String::new(),
            model: String::new(),
            provider: String::new(),
            content: String::new(),
            previous: String::new(),
            cursor: 0,
            attempts: 0,
            epoch: 0,
        }
    }

    fn proposal(
        intent: Intent,
        personal: bool,
        topic: &str,
        rule: &str,
        category: MemoryCategory,
    ) -> Proposal {
        Proposal {
            intent,
            quote: rule.into(),
            topic: topic.into(),
            rule: rule.into(),
            personal,
            category: Some(category),
            keywords: vec![topic.into()],
            relation: Relation::New,
            target: None,
            expires: None,
        }
    }

    async fn submit(files: &MemoryFiles, job: Job, proposal: Proposal) -> Vec<String> {
        files
            .commit(
                &job,
                vec![],
                Judgment {
                    items: vec![proposal],
                    ignore: None,
                },
                job.seq,
                vec![],
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn memory_files_preload_scope_and_read_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = files(dir.path());
        assert!(store.catalog().is_none());
        store.prepare().await.unwrap();
        store.preload("a/identity-a");
        assert!(store.snapshot("a/identity-a", true).text.is_empty());
        submit(
            &store,
            job(1, "a/identity-a"),
            proposal(
                Intent::Remember,
                true,
                "汇报语言",
                "用中文回复",
                MemoryCategory::User,
            ),
        )
        .await;
        submit(
            &store,
            job(2, "a/identity-a"),
            proposal(
                Intent::Remember,
                false,
                "发布决策",
                "桌面版先发布",
                MemoryCategory::Project,
            ),
        )
        .await;
        submit(
            &store,
            job(3, "a/identity-b"),
            proposal(
                Intent::Remember,
                false,
                "发布决策",
                "命令行先发布",
                MemoryCategory::Project,
            ),
        )
        .await;
        for (scope, wanted, other) in [
            ("a/identity-a", "桌面版先发布", "命令行先发布"),
            ("a/identity-b", "命令行先发布", "桌面版先发布"),
        ] {
            store.preload(scope);
            let view = store.snapshot(scope, true);
            assert!(view.text.contains(wanted) && view.text.contains("用中文回复"));
            assert!(!view.text.contains(other));
            assert!(store.snapshot(scope, false).text.is_empty());
            assert_eq!(store.search(scope, "发布决策").len(), 1);
        }
        assert!(!store.snapshot("", true).text.contains("发布决策"));
        let entry = store.search("a/identity-a", "发布决策").pop().unwrap();
        assert!(store.detail("a/identity-b", &entry.id).is_none());
        let path = store.detail_path(&entry).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("桌面版先发布"));
        drop(store);
        let reopened = files(dir.path());
        reopened.prepare().await.unwrap();
        reopened.preload("a/identity-a");
        assert!(
            reopened
                .snapshot("a/identity-a", true)
                .text
                .contains("桌面版先发布")
        );
        assert!(
            !fs::read_to_string(reopened.root.join("catalog.json"))
                .unwrap()
                .contains("桌面版先发布")
        );
    }

    #[tokio::test]
    async fn memory_files_deletion_blocks_queued_proposals_and_removes_index_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = files(dir.path());
        let remember = || {
            proposal(
                Intent::Remember,
                false,
                "验收范围",
                "旧记忆唯一标记",
                MemoryCategory::Feedback,
            )
        };
        submit(&store, job(1, "a/id"), remember()).await;
        let entry = store.search("a/id", "验收范围").pop().unwrap();
        let stale = AiMemoryChange::Edit {
            id: entry.id.clone(),
            revision: entry.revision,
            rule: "旧并发版本".into(),
        };
        let file = store.detail_path(&entry).unwrap();
        let index = store.scope_dir("a/id").unwrap().join("MEMORY.md");
        store.preload("a/id");
        store
            .change(
                AiMemoryChange::Edit {
                    id: entry.id.clone(),
                    revision: entry.revision,
                    rule: "新标记".into(),
                },
                3,
            )
            .await
            .unwrap();
        assert_eq!(
            store.change(stale, 3).await.unwrap_err().code,
            "ai.agent_memory_conflict"
        );
        store
            .change(
                AiMemoryChange::Forget {
                    id: entry.id.clone(),
                    revision: entry.revision + 1,
                },
                3,
            )
            .await
            .unwrap();
        assert!(!file.exists());
        assert!(!fs::read_to_string(&index).unwrap().contains("验收范围"));
        assert!(store.snapshot("a/id", true).text.is_empty());
        drop(store);

        let reopened = files(dir.path());
        reopened.prepare().await.unwrap();
        assert_eq!(
            submit(&reopened, job(2, "a/id"), remember()).await,
            ["已忽略删除前的旧请求"]
        );
        assert!(reopened.search("a/id", "验收范围").is_empty());
        assert!(reopened.detail("a/id", &entry.id).is_none());
        assert_eq!(
            submit(&reopened, job(4, "a/id"), remember()).await,
            ["已记住"]
        );
    }

    #[tokio::test]
    async fn memory_files_require_independent_corrections_and_withdraw_sources() {
        let dir = tempfile::tempdir().unwrap();
        let store = files(dir.path());
        let correction = || {
            proposal(
                Intent::Correct,
                false,
                "排查日志",
                "先读日志",
                MemoryCategory::Feedback,
            )
        };
        submit(&store, job(1, "a/id"), correction()).await;
        submit(&store, job(1, "a/id"), correction()).await;
        assert!(store.list().is_empty());
        submit(&store, job(2, "a/id"), correction()).await;
        assert_eq!(store.list().len(), 1);
        submit(
            &store,
            job(3, "a/id"),
            proposal(
                Intent::Remember,
                true,
                "参考位置",
                "产品手册在团队知识库",
                MemoryCategory::Reference,
            ),
        )
        .await;
        store
            .withdraw(["user-1".into(), "user-3".into()].into_iter().collect())
            .await
            .unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].category, MemoryCategory::Reference);
    }

    #[test]
    fn memory_files_index_stops_at_first_complete_byte_or_entry_boundary() {
        let rows: Vec<_> = (0..201)
            .map(|i| Entry {
                id: format!("00000000-0000-4000-8000-{i:012}"),
                scope: String::new(),
                topic: format!("标题{i}"),
                rule: "数据".into(),
                category: MemoryCategory::User,
                revision: 1,
                keywords: vec![],
                updated: -(i as i64),
                sequence: 0,
                explicit: true,
                sources: BTreeSet::new(),
                expires: None,
            })
            .collect();
        let mut catalog = Catalog {
            entries: rows,
            ..Default::default()
        };
        let index = MemoryFiles::index(&catalog, "");
        assert_eq!(index.lines().count(), 200);
        assert!(!index.contains("标题200"));
        for row in &mut catalog.entries {
            row.rule = "中文多字节".repeat(48);
        }
        let index = MemoryFiles::index(&catalog, "");
        assert!(index.len() <= INDEX_BYTES && index.ends_with('\n'));
        assert!(index.len() + catalog.entries[index.lines().count()].row().len() > INDEX_BYTES);
    }
}
