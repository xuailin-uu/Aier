use super::*;
use crate::contracts::{DirectoryOrder, DirectoryPage, DirectoryPageRequest};
use std::{cmp::Ordering, collections::VecDeque, ffi::OsString};
const CACHE_BYTES: usize = 16 * 1024 * 1024;

struct Item {
    name: OsString,
    key: Vec<u16>,
    dir: bool,
    hidden: bool,
    link: bool,
    bytes: u64,
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
}
impl Item {
    fn compare(&self, other: &Self, sort: DirectoryOrder) -> Ordering {
        use DirectoryOrder::*;
        other
            .dir
            .cmp(&self.dir)
            .then_with(|| match sort {
                SizeAsc if !self.dir => self.bytes.cmp(&other.bytes),
                SizeDesc if !self.dir => other.bytes.cmp(&self.bytes),
                ModifiedAsc => self.modified.cmp(&other.modified),
                ModifiedDesc => other.modified.cmp(&self.modified),
                _ => Ordering::Equal,
            })
            .then_with(|| {
                let order =
                    compare_names(&self.key, &other.key).then_with(|| self.name.cmp(&other.name));
                if sort == NameDesc {
                    order.reverse()
                } else {
                    order
                }
            })
    }
}
#[cfg(windows)]
fn compare_names(a: &[u16], b: &[u16]) -> Ordering {
    use windows::Win32::Globalization::{
        CSTR_EQUAL, CompareStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS,
    };
    // SAFETY: the locale is a static terminated string and both UTF-16 slices live through the call.
    let result = unsafe {
        CompareStringEx(
            windows::core::w!("zh-CN"),
            NORM_IGNORECASE | SORT_DIGITSASNUMBERS,
            a,
            b,
            None,
            None,
            None,
        )
    };
    if result.0 == 0 {
        a.cmp(b)
    } else {
        result.0.cmp(&CSTR_EQUAL.0)
    }
}
#[cfg(not(windows))]
fn compare_names(a: &[u16], b: &[u16]) -> Ordering {
    a.cmp(b)
}

struct Index {
    scope: String,
    directory: String,
    sort: DirectoryOrder,
    hidden: bool,
    folders: bool,
    stamp: Option<SystemTime>,
    items: Vec<Item>,
    cost: usize,
    token: String,
    created: Instant,
}
#[derive(Default)]
pub(super) struct PageCache(VecDeque<Arc<Index>>);
impl PageCache {
    pub(super) fn clear_scopes(&mut self, ids: &HashSet<String>) {
        self.0.retain(|i| !ids.contains(&i.scope))
    }
    fn insert(&mut self, index: Arc<Index>) {
        while self.0.len() >= 64
            || self.0.iter().map(|i| i.cost).sum::<usize>() + index.cost > CACHE_BYTES
        {
            if self.0.pop_front().is_none() {
                return;
            }
        }
        self.0.push_back(index)
    }
}
fn stale() -> AppErrorDto {
    AppErrorDto::new("file.page_stale", "目录内容已变化，请刷新后继续")
}
impl FileBrowserService {
    pub fn directory_page(&self, r: DirectoryPageRequest) -> AppResult<DirectoryPage> {
        if !(1..=500).contains(&r.limit) {
            return Err(AppErrorDto::new(
                "file.page_invalid",
                "每批只允许读取 1 至 500 项",
            ));
        }
        let (handle, scope) = self.resolve(&r.directory_ref)?;
        let (directory, meta) = validate_in_scope_with_metadata(&scope, &handle.path, true)?;
        if !meta.is_dir() {
            return Err(stale());
        }
        let stamp = meta.modified().ok();
        let (index, start) = if let Some(cursor) = &r.cursor {
            let (token, offset) = cursor.split_once(':').ok_or_else(stale)?;
            let start = offset.parse::<usize>().map_err(|_| stale())?;
            let index = self
                .pages
                .lock()
                .0
                .iter()
                .find(|i| {
                    i.token == token
                        && i.directory == r.directory_ref
                        && i.scope == handle.scope_id
                        && i.stamp == stamp
                        && i.sort == r.sort
                        && i.hidden == r.show_hidden
                        && i.folders == r.folders_only
                        && i.created.elapsed() < Duration::from_secs(300)
                })
                .cloned()
                .ok_or_else(stale)?;
            if start >= index.items.len() || start == 0 {
                return Err(stale());
            }
            (index, start)
        } else {
            let mut items = Vec::new();
            let mut cost = 0;
            let started = Instant::now();
            for (n, item) in fs::read_dir(&directory)
                .app_error("file.read_failed", "无法读取目录")?
                .enumerate()
            {
                if n >= MAX_DIRECTORY_ENTRIES {
                    return Err(AppErrorDto::new(
                        "file.directory_entry_limit",
                        "目录项目过多，请进入更具体的子目录",
                    ));
                }
                if n % 500 == 0
                    && (scope.cancellation.is_cancelled()
                        || started.elapsed() > Duration::from_secs(15))
                {
                    return Err(stale());
                }
                let item = item.app_error("file.read_failed", "无法读取目录项")?;
                if is_recovery_area(&scope, &item.path()) {
                    continue;
                }
                let metadata = item
                    .metadata()
                    .app_error("file.metadata_failed", "无法读取项目属性")?;
                if r.folders_only && !metadata.is_dir() {
                    continue;
                }
                let name = item.file_name();
                let hidden = is_hidden_entry(&metadata, &name.to_string_lossy());
                if hidden && !r.show_hidden {
                    continue;
                }
                let key: Vec<u16> = name
                    .to_string_lossy()
                    .to_lowercase()
                    .encode_utf16()
                    .collect();
                cost += 2 * std::mem::size_of::<Item>() + name.len() + 2 * key.capacity();
                if cost > CACHE_BYTES {
                    return Err(AppErrorDto::new(
                        "file.directory_index_limit",
                        "目录索引超出容量限制，请缩小范围",
                    ));
                }
                items.push(Item {
                    name,
                    key,
                    dir: metadata.is_dir(),
                    hidden,
                    link: is_reparse_point(&metadata),
                    bytes: metadata.len(),
                    created: metadata.created().ok(),
                    modified: metadata.modified().ok(),
                });
            }
            items.sort_unstable_by(|a, b| a.compare(b, r.sort));
            if scope.cancellation.is_cancelled()
                || fs::metadata(&directory)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    != stamp
            {
                return Err(stale());
            }
            let index = Arc::new(Index {
                scope: handle.scope_id.clone(),
                directory: r.directory_ref,
                sort: r.sort,
                hidden: r.show_hidden,
                folders: r.folders_only,
                stamp,
                items,
                cost,
                token: uuid::Uuid::new_v4().to_string(),
                created: Instant::now(),
            });
            if index.items.len() > usize::from(r.limit) {
                self.pages.lock().insert(index.clone());
            }
            (index, 0)
        };
        let end = (start + usize::from(r.limit)).min(index.items.len());
        let mut entries = Vec::with_capacity(end - start);
        for item in &index.items[start..end] {
            let path = directory.join(&item.name);
            ensure_lexically_within(&scope.root, &path)?;
            entries.push(DirectoryEntry {
                entry_ref: self.insert_entry(&handle.scope_id, path.clone())?,
                name: item.name.to_string_lossy().into_owned(),
                display_path: path.to_string_lossy().into_owned(),
                is_directory: item.dir,
                is_hidden: item.hidden,
                is_symlink: item.link,
                size_bytes: (!item.dir).then(|| i64::try_from(item.bytes).unwrap_or(i64::MAX)),
                created_at: item.created.map(system_time_to_string),
                modified_at: item.modified.map(system_time_to_string),
                permissions: None,
                user_id: None,
                group_id: None,
            });
        }
        let parent = navigable_parent(&scope.root, &directory)
            .map(|p| -> AppResult<_> {
                Ok(DirectoryLocation {
                    directory_ref: self.insert_entry(&handle.scope_id, p.to_path_buf())?,
                    display_path: p.to_string_lossy().into_owned(),
                })
            })
            .transpose()?;
        Ok(DirectoryPage {
            entries,
            parent,
            total: index.items.len() as u32,
            next_cursor: (end < index.items.len()).then(|| format!("{}:{end}", index.token)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{modules::terminal::TerminalService, tasks::TaskRegistry};

    #[test]
    fn directory_pages_are_scoped_sorted_bounded_and_complete() {
        let fixture = tempfile::tempdir().unwrap();
        let n = if std::env::var_os("TOOLBOX_LARGE_PAGE_TEST").is_some() {
            50000
        } else {
            1001
        };
        for i in (0..n).rev() {
            fs::write(fixture.path().join(format!("sample-{i:05}.txt")), []).unwrap();
        }
        let root = fixture.path().canonicalize().unwrap();
        let service =
            FileBrowserService::new(TerminalService::new(TaskRegistry::default()).unwrap());
        let open = |id| {
            service
                .open_rooted_scope(
                    id,
                    root.clone(),
                    root.clone(),
                    root.clone(),
                    FileProviderKind::Windows,
                    false,
                )
                .unwrap()
                .initial_ref
        };
        let dir = open("paging");
        let request = |cursor| DirectoryPageRequest {
            directory_ref: dir.clone(),
            sort: DirectoryOrder::NameAsc,
            show_hidden: false,
            folders_only: false,
            limit: 500,
            cursor,
        };
        assert!(
            service
                .directory_page(DirectoryPageRequest {
                    limit: 501,
                    ..request(None)
                })
                .is_err()
        );
        let start = Instant::now();
        let first = service.directory_page(request(None)).unwrap();
        let elapsed = start.elapsed();
        let bytes = serde_json::to_vec(&first).unwrap().len();
        assert_eq!(first.total, n);
        assert_eq!(first.entries.len(), 500);
        let cursor = first.next_cursor.clone();
        assert!(
            service
                .directory_page(DirectoryPageRequest {
                    sort: DirectoryOrder::NameDesc,
                    ..request(cursor.clone())
                })
                .is_err()
        );
        assert!(
            service
                .directory_page(DirectoryPageRequest {
                    directory_ref: open("other"),
                    ..request(cursor.clone())
                })
                .is_err()
        );
        let mut page = first;
        let mut seen = 0;
        loop {
            assert!(page.entries.len() <= 500);
            for entry in page.entries {
                assert_eq!(entry.name, format!("sample-{seen:05}.txt"));
                seen += 1;
            }
            let Some(next) = page.next_cursor else { break };
            page = service.directory_page(request(Some(next))).unwrap();
        }
        assert_eq!(seen, n);
        let start = Instant::now();
        let full = service.list_entries(&dir).unwrap();
        let full_elapsed = start.elapsed();
        assert_eq!(full.entries.len(), n as usize);
        println!(
            "directory test n={n} full_bytes={} first_bytes={bytes} full_time={full_elapsed:?} first_time={elapsed:?}",
            serde_json::to_vec(&full).unwrap().len()
        );
        fs::remove_file(root.join("sample-00001.txt")).unwrap();
        assert!(service.directory_page(request(cursor)).is_err());
    }
}
