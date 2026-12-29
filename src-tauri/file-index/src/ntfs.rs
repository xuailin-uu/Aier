//! Optional NTFS accelerator. Use the filesystem driver's MFT enumeration
//! instead of parsing raw sectors. Never enable a privilege or create a journal.
use super::*;
use std::{
    collections::HashMap,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_HANDLE_EOF, INVALID_HANDLE_VALUE},
    Storage::FileSystem::*,
    System::{
        IO::DeviceIoControl,
        Ioctl::{
            FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL,
            USN_REASON_BASIC_INFO_CHANGE, USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE,
            USN_REASON_HARD_LINK_CHANGE, USN_REASON_RENAME_NEW_NAME, USN_REASON_RENAME_OLD_NAME,
            USN_REASON_REPARSE_POINT_CHANGE, USN_REASON_SECURITY_CHANGE,
        },
    },
};

#[derive(Clone, Copy, Debug)]
pub struct Cursor {
    pub id: u64,
    pub next: i64,
}

pub struct Journal {
    file: fs::File,
    remote: Option<Cursor>,
    root: PathBuf,
}

fn number<const N: usize>(buf: &[u8], i: usize) -> io::Result<[u8; N]> {
    buf.get(i..i + N)
        .ok_or_else(invalid)?
        .try_into()
        .map_err(|_| invalid())
}
struct Entry {
    id: u64,
    parent: u64,
    attributes: u32,
    reason: u32,
    name: String,
}
fn parse(mut buf: &[u8], mut visit: impl FnMut(Entry) -> io::Result<()>) -> io::Result<()> {
    while !buf.is_empty() {
        let len = u32::from_le_bytes(number(buf, 0)?) as usize;
        if len < 60 || len > buf.len() || u16::from_le_bytes(number(buf, 4)?) != 2 {
            return Err(invalid());
        }
        let record = &buf[..len];
        let offset = u16::from_le_bytes(number(record, 58)?) as usize;
        let size = u16::from_le_bytes(number(record, 56)?) as usize;
        if offset < 60 || !size.is_multiple_of(2) {
            return Err(invalid());
        }
        let bytes = record.get(offset..offset + size).ok_or_else(invalid)?;
        let name = String::from_utf16(
            &bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|_| invalid())?;
        visit(Entry {
            id: u64::from_le_bytes(number(record, 8)?),
            parent: u64::from_le_bytes(number(record, 16)?),
            attributes: u32::from_le_bytes(number(record, 52)?),
            reason: u32::from_le_bytes(number(record, 40)?),
            name,
        })?;
        buf = &buf[len..];
    }
    Ok(())
}

// Changes to contents alone do not affect the catalogue. Size and
// modification time are queried from the file when displaying a hit.
const CHANGES: u32 = USN_REASON_FILE_CREATE
    | USN_REASON_FILE_DELETE
    | USN_REASON_HARD_LINK_CHANGE
    | USN_REASON_RENAME_OLD_NAME
    | USN_REASON_RENAME_NEW_NAME
    | USN_REASON_SECURITY_CHANGE
    | USN_REASON_REPARSE_POINT_CHANGE
    | USN_REASON_BASIC_INFO_CHANGE;

fn collect_parent(parents: &mut HashSet<u64>, entry: Entry) -> io::Result<()> {
    parents.insert(entry.parent);
    if entry.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        // The containing directory will drop the entire old subtree. Opening
        // a deleted child by file ID would otherwise invalidate every replay.
        if entry.reason & USN_REASON_FILE_DELETE != 0 {
            parents.remove(&entry.id);
        } else if entry.reason & (USN_REASON_SECURITY_CHANGE | USN_REASON_REPARSE_POINT_CHANGE) != 0
        {
            parents.insert(entry.id);
        }
    }
    if parents.capacity() * size_of::<u64>() > 16 * 1024 * 1024 {
        return Err(invalid());
    }
    Ok(())
}

impl Journal {
    pub fn open(root: &Path) -> io::Result<Self> {
        let drive = root.to_str().ok_or_else(invalid)?;
        if drive.len() != 3 || !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(":\\")
        {
            return Err(invalid());
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .open(format!(r"\\.\{}", &drive[..2]))?;
        let journal = Self {
            remote: None,
            file,
            root: root.to_owned(),
        };
        journal.cursor()?;
        Ok(journal)
    }

    /// The service returns no paths or handles. OpenFileById below runs
    /// against the local drive root with the interactive user's token.
    pub fn connect(root: &Path, stop: &dyn Fn() -> bool) -> io::Result<Self> {
        match Self::open(root) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                let file = fs::OpenOptions::new()
                    .access_mode(FILE_TRAVERSE)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(root)?;
                let (cursor, _) = broker::request(root, None, stop)?;
                Ok(Self {
                    root: root.to_owned(),
                    file,
                    remote: Some(cursor),
                })
            }
            other => other,
        }
    }

    pub fn direct(&self) -> bool {
        self.remote.is_none()
    }

    fn read(&self, code: u32, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        // SAFETY: synchronous call, exact slice lengths and a read-only volume
        // handle. Only the three private, read-only controls above are used.
        let ok = unsafe {
            DeviceIoControl(
                self.file.as_raw_handle(),
                code,
                if input.is_empty() {
                    null()
                } else {
                    input.as_ptr().cast()
                },
                input.len() as u32,
                out.as_mut_ptr().cast(),
                out.len() as u32,
                &mut n,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if n as usize > out.len() {
            return Err(invalid());
        }
        Ok(n as usize)
    }

    fn bounds(&self) -> io::Result<(i64, Cursor)> {
        let mut buf = [0; 128];
        let n = self.read(FSCTL_QUERY_USN_JOURNAL, &[], &mut buf)?;
        let b = &buf[..n];
        let first = i64::from_le_bytes(number(b, 8)?).max(i64::from_le_bytes(number(b, 24)?));
        Ok((
            first,
            Cursor {
                id: u64::from_le_bytes(number(b, 0)?),
                next: i64::from_le_bytes(number(b, 16)?),
            },
        ))
    }
    pub fn cursor(&self) -> io::Result<Cursor> {
        if let Some(cursor) = self.remote {
            return Ok(cursor);
        }
        Ok(self.bounds()?.1)
    }

    fn directory(&self, id: u64) -> io::Result<PathBuf> {
        let desc = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
        };
        // SAFETY: the descriptor uses the FileId variant; no inherited handle.
        let handle = unsafe {
            OpenFileById(
                self.file.as_raw_handle(),
                &desc,
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: this call assumes sole ownership of a successful OpenFileById.
        let file = unsafe { fs::File::from_raw_handle(handle) };
        let mut buf = vec![0u16; 32768];
        // SAFETY: live handle and writable UTF-16 buffer of the indicated size.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED,
            )
        } as usize;
        if n == 0 || n >= buf.len() {
            return Err(invalid());
        }
        let path = String::from_utf16(&buf[..n]).map_err(|_| invalid())?;
        let path = PathBuf::from(path.strip_prefix(r"\\?\").ok_or_else(invalid)?);
        if !path.starts_with(&self.root) {
            return Err(invalid());
        }
        Ok(path)
    }

    pub(super) fn changed_parents(
        &self,
        mut from: Cursor,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<(Cursor, HashSet<u64>)> {
        let (first, end) = self.bounds()?;
        if from.id != end.id || from.next < first || from.next > end.next {
            return Err(invalid());
        }
        let mut parents = HashSet::new();
        let mut buf = vec![0; 1024 * 1024];
        while from.next < end.next {
            if stop() {
                return Err(cancelled());
            }
            let mut req = [0; 40];
            req[..8].copy_from_slice(&from.next.to_le_bytes());
            req[8..12].copy_from_slice(&CHANGES.to_le_bytes());
            req[32..].copy_from_slice(&end.id.to_le_bytes());
            let n = self.read(FSCTL_READ_USN_JOURNAL, &req, &mut buf)?;
            let next = i64::from_le_bytes(number(&buf[..n], 0)?);
            if next <= from.next {
                return Err(invalid());
            }
            parse(&buf[8..n], |entry| collect_parent(&mut parents, entry))?;
            from.next = next;
        }
        Ok((end, parents))
    }

    /// Never treat a partial journal response as a completed replay.
    pub fn replay(
        &self,
        index: &mut Index,
        from: Cursor,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<HashSet<PathBuf>> {
        let (_, parents) = if self.remote.is_some() {
            broker::request(&self.root, Some(from), stop)?
        } else {
            self.changed_parents(from, stop)?
        };
        self.resolve(index, parents, stop)
    }

    fn resolve(
        &self,
        index: &mut Index,
        mut parents: HashSet<u64>,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<HashSet<PathBuf>> {
        if self.root != index.root {
            return Err(invalid());
        }
        parents.extend(index.deferred.iter().copied());
        if parents.capacity() * size_of::<u64>() > 16 * 1024 * 1024 {
            return Err(invalid());
        }
        let mut deferred = Vec::new();
        let mut paths = HashSet::new();
        let mut bytes = 0;
        for parent in parents {
            if stop() {
                return Err(cancelled());
            }
            let path = match self.directory(parent) {
                Ok(p) => p,
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    deferred.push(parent);
                    continue;
                }
                Err(e) => return Err(e),
            };
            bytes += path.as_os_str().len() + 64;
            if bytes > 32 * 1024 * 1024 {
                return Err(invalid());
            }
            paths.insert(path);
        }
        index.set_deferred(deferred)?;
        Ok(paths)
    }

    /// Enumerate the driver's MFT view. Resolve from the root downward, so
    /// rejected links, inaccessible directories and detached records cannot
    /// contribute descendants. Driver records lack size/mtime; fetch on hit.
    pub fn enumerate(&self, mut index: Index, stop: &dyn Fn() -> bool) -> io::Result<Index> {
        if self.remote.is_some() || self.root != index.root {
            return Err(invalid());
        }
        let mut children: HashMap<u64, Vec<Entry>> = HashMap::new();
        let mut start = 0u64;
        let mut root = None;
        let mut buf = vec![0; 1024 * 1024];
        let mut used = 0;
        loop {
            if stop() {
                return Err(cancelled());
            }
            let mut req = [0; 24];
            req[..8].copy_from_slice(&start.to_le_bytes());
            req[16..].copy_from_slice(&i64::MAX.to_le_bytes());
            let n = match self.read(FSCTL_ENUM_USN_DATA, &req, &mut buf) {
                Err(e) if e.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) => break,
                result => result?,
            };
            let next = u64::from_le_bytes(number(&buf[..n], 0)?);
            if next <= start {
                return Err(invalid());
            }
            parse(&buf[8..n], |entry| {
                if entry.id == entry.parent && entry.id & 0x0000_ffff_ffff_ffff == 5 {
                    root = Some(entry.id);
                } else if entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
                    && safe_name(&entry.name)
                    && entry.id & 0x0000_ffff_ffff_ffff >= 16
                {
                    used += 128 + entry.name.len();
                    if used > index.budget {
                        return Err(io::ErrorKind::OutOfMemory.into());
                    }
                    children.entry(entry.parent).or_default().push(entry);
                }
                Ok(())
            })?;
            start = next;
        }
        let mut pending = vec![(root.ok_or_else(invalid)?, self.root.clone())];
        while let Some((id, path)) = pending.pop() {
            if stop() {
                return Err(cancelled());
            }
            if !index.allowed(&path) {
                continue;
            }
            if !fs::OpenOptions::new()
                .access_mode(FILE_LIST_DIRECTORY)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)
                .and_then(|f| f.metadata())
                .is_ok_and(|m| !is_link(&m) && m.is_dir())
            {
                index.mark_missed(&path)?;
                continue;
            }
            let mut rows = Vec::new();
            for entry in children.remove(&id).unwrap_or_default() {
                if stop() {
                    return Err(cancelled());
                }
                let directory = entry.attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
                if directory {
                    let sub = path.join(&entry.name);
                    if !index.allowed(&sub) {
                        continue;
                    }
                    pending.push((entry.id, sub));
                }
                rows.push(Row::new(index.intern(&entry.name)?, directory));
            }
            rows.sort_unstable_by(|a, b| index.names.raw(a.name()).cmp(index.names.raw(b.name())));
            index.replace(path, rows, 0)?;
        }
        if index.is_empty() {
            return Err(invalid());
        }
        Ok(index)
    }
}

impl Index {
    pub fn clear_deferred(&mut self) -> bool {
        if self.deferred.is_empty() {
            return false;
        }
        self.revision += 1;
        self.used -= size_of_val(&*self.deferred);
        self.deferred = Box::default();
        true
    }
    pub fn retry_deferred(&mut self, stop: &dyn Fn() -> bool) -> io::Result<HashSet<PathBuf>> {
        if self.deferred.is_empty() {
            return Ok(HashSet::new());
        }
        let file = fs::OpenOptions::new()
            .access_mode(FILE_TRAVERSE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.root)?;
        let local = Journal {
            file,
            root: self.root.clone(),
            remote: None,
        };
        local.resolve(self, HashSet::new(), stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deleted_parents_collapse_to_the_surviving_directory() {
        let mut ids = HashSet::new();
        for (id, parent, reason) in [
            (22, 21, USN_REASON_FILE_DELETE),
            (21, 20, USN_REASON_FILE_DELETE),
            (11, 20, USN_REASON_SECURITY_CHANGE),
        ] {
            collect_parent(
                &mut ids,
                Entry {
                    id,
                    parent,
                    attributes: FILE_ATTRIBUTE_DIRECTORY,
                    reason,
                    name: "item".to_string(),
                },
            )
            .unwrap();
        }
        assert_eq!(ids, HashSet::from([11, 20]));
    }
    #[test]
    fn only_valid_v2_records() {
        let mut record = [0u8; 64];
        record[..4].copy_from_slice(&64u32.to_le_bytes());
        record[4] = 2;
        record[56] = 2;
        record[58] = 60;
        record[60] = b'a';
        parse(&record, |v| {
            assert_eq!(v.name, "a");
            Ok(())
        })
        .unwrap();
        for n in 1..64 {
            assert!(parse(&record[..n], |_| Ok(())).is_err());
        }
        record[4] = 3;
        assert!(parse(&record, |_| Ok(())).is_err());
    }
}

#[cfg(test)]
#[test]
#[ignore = "Read-only capability probe on the Windows benchmark machine"]
fn journal_access_probe() {
    for letter in ["C", "D"] {
        let root = PathBuf::from(format!("{letter}:\\"));
        match Journal::open(&root) {
            Ok(_) => println!("{letter} journal available"),
            Err(error) => println!(
                "{letter} journal unavailable {:?}, directory walk",
                error.raw_os_error()
            ),
        }
    }
}
