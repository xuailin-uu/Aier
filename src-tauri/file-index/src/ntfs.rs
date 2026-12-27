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
        Ioctl::{FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL},
    },
};

#[derive(Clone, Copy, Debug)]
pub struct Cursor {
    pub id: u64,
    pub next: i64,
}

pub struct Journal {
    file: fs::File,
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
            name,
        })?;
        buf = &buf[len..];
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
            file,
            root: root.to_owned(),
        };
        journal.cursor()?;
        Ok(journal)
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

    /// Replay only into dirty parent directories. A gap, unknown record version
    /// or deleted/unresolvable parent invalidates the fast resume path.
    pub fn replay(
        &self,
        mut from: Cursor,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<HashSet<PathBuf>> {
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
            req[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            req[32..].copy_from_slice(&end.id.to_le_bytes());
            let n = self.read(FSCTL_READ_USN_JOURNAL, &req, &mut buf)?;
            let next = i64::from_le_bytes(number(&buf[..n], 0)?);
            if next <= from.next {
                return Err(invalid());
            }
            parse(&buf[8..n], |entry| {
                parents.insert(entry.parent);
                if parents.capacity() * size_of::<u64>() > 16 * 1024 * 1024 {
                    return Err(invalid());
                }
                Ok(())
            })?;
            from.next = next;
        }
        let mut paths = HashSet::new();
        let mut bytes = 0;
        for parent in parents {
            if stop() {
                return Err(cancelled());
            }
            let path = self.directory(parent)?;
            bytes += path.as_os_str().len() + 64;
            if bytes > 32 * 1024 * 1024 {
                return Err(invalid());
            }
            paths.insert(path);
        }
        Ok(paths)
    }

    /// Enumerate the driver's MFT view. Resolve from the root downward, so
    /// rejected links, inaccessible directories and detached records cannot
    /// contribute descendants. Driver records lack size/mtime; fetch on hit.
    pub fn enumerate(&self, mut index: Index, stop: &dyn Fn() -> bool) -> io::Result<Index> {
        if self.root != index.root {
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
                index.missed.insert(path);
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
            index.replace(path, rows)?;
        }
        if index.is_empty() {
            return Err(invalid());
        }
        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
