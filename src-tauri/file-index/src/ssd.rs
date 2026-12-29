//! Concurrent, bounded read-ahead on non-seeking volumes. Only the Walk
//! owner mutates the catalogue. Each read holds a host blocking permit.
use super::*;
use std::{
    collections::VecDeque,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_DIRECTORY_FILE, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{ERROR_NO_MORE_FILES, OBJ_DONT_REPARSE, UNICODE_STRING},
        Storage::FileSystem::*,
        System::{
            IO::{DeviceIoControl, IO_STATUS_BLOCK},
            Ioctl::{IOCTL_STORAGE_QUERY_PROPERTY, StorageDeviceSeekPenaltyProperty},
        },
    },
};

pub fn solid_state(root: &Path) -> bool {
    let Some(drive) = root.to_str() else {
        return false;
    };
    if drive.len() != 3 || !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(":\\") {
        return false;
    }
    let Ok(volume) = fs::OpenOptions::new()
        .access_mode(0)
        .open(format!(r"\\.\{}", &drive[..2]))
    else {
        return false;
    };
    let query = [StorageDeviceSeekPenaltyProperty as u32, 0, 0];
    let mut out = [0u32; 3];
    let mut len = 0;
    // SAFETY: synchronous property query with aligned input and descriptor buffers.
    let ok = unsafe {
        DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            query.as_ptr().cast(),
            12,
            out.as_mut_ptr().cast(),
            12,
            &mut len,
            null_mut(),
        )
    };
    ok != 0 && len >= 9 && out[1] >= 9 && out[2] & 0xff == 0
}

const DEPTH: usize = 12;
struct Request {
    base: Arc<fs::File>,
    relative: PathBuf,
    stamp: u64,
    reply: SyncSender<Option<Listing>>,
}
pub(super) enum Listing {
    Same,
    Rows(u64, Vec<(String, bool)>),
}
struct Pool {
    tx: Option<SyncSender<Request>>,
    handles: Vec<thread::JoinHandle<()>>,
}
impl Drop for Pool {
    fn drop(&mut self) {
        self.tx.take();
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

type Acquire = Arc<dyn Fn() -> Option<Box<dyn Send>> + Send + Sync>;
pub struct Readers {
    acquire: Acquire,
    pool: Weak<Pool>,
}
impl Readers {
    pub fn new<P: Send + 'static>(
        try_acquire: impl Fn() -> Option<P> + Send + Sync + 'static,
    ) -> Self {
        Self {
            acquire: Arc::new(move || try_acquire().map(|p| Box::new(p) as Box<dyn Send>)),
            pool: Weak::new(),
        }
    }
    fn get(&mut self) -> io::Result<Arc<Pool>> {
        if let Some(p) = self.pool.upgrade() {
            return Ok(p);
        }
        let (tx, rx) = mpsc::sync_channel(DEPTH);
        let rx = Arc::new(Mutex::new(rx));
        let mut pool = Pool {
            tx: Some(tx),
            handles: Vec::new(),
        };
        for _ in 0..3 {
            let acquire = self.acquire.clone();
            let rx = rx.clone();
            pool.handles
                .push(
                    thread::Builder::new()
                        .name("index-ssd".into())
                        .spawn(move || {
                            background();
                            let mut buf = vec![0u64; 8192];
                            loop {
                                let job: Request = match rx.lock() {
                                    Ok(lock) => match lock.recv() {
                                        Ok(job) => job,
                                        Err(_) => break,
                                    },
                                    Err(_) => break,
                                };
                                let listing = acquire().and_then(|_permit| read(&job, &mut buf));
                                let _ = job.reply.send(listing);
                            }
                        })?,
                );
        }
        let p = Arc::new(pool);
        self.pool = Arc::downgrade(&p);
        Ok(p)
    }
}

struct Branch {
    path: PathBuf,
    offsets: Vec<usize>,
    result: Option<Receiver<Option<Listing>>>,
}
pub(super) struct Pipeline {
    pool: Arc<Pool>,
    root: PathBuf,
    base: Arc<fs::File>,
    queue: VecDeque<Branch>,
    current: Option<Receiver<Option<Listing>>>,
}
impl Walk {
    /// Only attach to a new whole-volume traversal; watcher paths never become roots.
    pub fn accelerate(&mut self, readers: &mut Readers) -> io::Result<bool> {
        if self.prefetched.is_some() || !self.offsets.is_empty() || !solid_state(&self.path) {
            return Ok(false);
        }
        self.attach(readers)?;
        Ok(true)
    }

    fn attach(&mut self, readers: &mut Readers) -> io::Result<()> {
        let base = fs::OpenOptions::new()
            .access_mode(FILE_TRAVERSE | FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.path)?;
        self.prefetched = Some(Pipeline {
            root: self.path.clone(),
            pool: readers.get()?,
            base: Arc::new(base),
            queue: VecDeque::new(),
            current: None,
        });
        Ok(())
    }
}
impl Pipeline {
    pub(super) fn step(
        &mut self,
        w: &mut Walk,
        index: &mut Index,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<bool> {
        if self.root != index.root || !index.allowed(&w.path) {
            return Err(invalid());
        }
        let listing = if w.resume && index.folder(&w.path).is_some() {
            Some(Listing::Same)
        } else {
            self.current.take().and_then(|rx| rx.recv().ok()).flatten()
        };
        match listing {
            Some(Listing::Same) => {}
            Some(Listing::Rows(stamp, entries)) => {
                let mut rows = Vec::with_capacity(entries.len());
                for (name, dir) in entries {
                    if w.path.join(&name) != index.excluded {
                        rows.push(Row::new(index.intern(&name)?, dir));
                    }
                }
                index.commit_listing(&w.path, rows, stamp, false)?;
            }
            // Busy host, unsupported filesystem, transient failure or very large
            // directory: use the original streaming path, including missed tracking.
            None => index.refresh_rows(&w.path, stop)?,
        }
        w.offsets.push(0);
        while w.advance(index, stop)? {
            let stamp = if w.verify {
                index
                    .key(&w.path)
                    .and_then(|k| index.folders.get(k.as_slice()))
                    .map_or(0, |f| f.stamp)
            } else {
                0
            };
            let result = if w.resume && index.folder(&w.path).is_some() {
                None
            } else {
                let (reply, rx) = mpsc::sync_channel(1);
                let relative = w
                    .path
                    .strip_prefix(&index.root)
                    .map_err(|_| invalid())?
                    .to_owned();
                let req = Request {
                    base: self.base.clone(),
                    relative,
                    stamp,
                    reply,
                };
                self.pool
                    .tx
                    .as_ref()
                    .and_then(|tx| tx.try_send(req).ok())
                    .map(|_| rx)
            };
            // Only the last child needs to carry the continuation of the parent.
            // Earlier children have their own independent depth-first subtrees.
            let full = self.queue.len() + 1 == DEPTH;
            self.queue.push_back(Branch {
                path: w.path.clone(),
                offsets: if full {
                    std::mem::take(&mut w.offsets)
                } else {
                    Vec::new()
                },
                result,
            });
            if full {
                break;
            }
            w.path.pop();
        }
        if let Some(next) = self.queue.pop_front() {
            w.path = next.path;
            w.offsets = next.offsets;
            self.current = next.result;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

// A single relative open rejects reparses in *any* component. Enumerate
// through that exact handle so a later path replacement cannot redirect I/O.
fn read(job: &Request, buf: &mut [u64]) -> Option<Listing> {
    read_relative(&job.base, &job.relative, job.stamp, buf)
}

pub(super) fn read_relative(
    base: &fs::File,
    relative: &Path,
    previous: u64,
    buf: &mut [u64],
) -> Option<Listing> {
    let mut path: Vec<u16> = relative.as_os_str().encode_wide().collect();
    let len = u16::try_from(path.len() * 2).ok()?;
    let name = UNICODE_STRING {
        Length: len,
        MaximumLength: len,
        Buffer: path.as_mut_ptr(),
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: base.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = null_mut();
    let mut ios = IO_STATUS_BLOCK::default();
    // SAFETY: name, path storage, root and out parameters live through synchronous open.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &attrs,
            &mut ios,
            null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status != 0 || handle.is_null() {
        return None;
    }
    // SAFETY: successful NtCreateFile transferred one owned handle.
    let file = unsafe { fs::File::from_raw_handle(handle) };
    let stamp = windows::handle_stamp(&file);
    if stamp == 0 {
        return None;
    }
    if stamp == previous {
        return Some(Listing::Same);
    }
    let mut entries = Vec::new();
    let mut bytes = 0;
    loop {
        // SAFETY: aligned output buffer, live directory handle, synchronous call.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileFullDirectoryInfo,
                buf.as_mut_ptr().cast(),
                size_of_val(buf) as u32,
            )
        } == 0
        {
            return (io::Error::last_os_error().raw_os_error() == Some(ERROR_NO_MORE_FILES as i32))
                .then_some(Listing::Rows(stamp, entries));
        }
        // SAFETY: the initialized u64 buffer can be read as bytes until the next call.
        let mut b =
            unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), size_of_val(buf)) };
        loop {
            let word = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
            let next = word(0)? as usize;
            let flags = word(std::mem::offset_of!(FILE_FULL_DIR_INFO, FileAttributes))?;
            let n = word(std::mem::offset_of!(FILE_FULL_DIR_INFO, FileNameLength))? as usize;
            let start = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
            if !n.is_multiple_of(2) || (next != 0 && next < start + n) {
                return None;
            }
            if flags & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                let units = b
                    .get(start..start + n)?
                    .chunks_exact(2)
                    .map(|a| u16::from_le_bytes([a[0], a[1]]));
                let name = char::decode_utf16(units)
                    .collect::<Result<String, _>>()
                    .ok()?;
                if name != "." && name != ".." {
                    bytes += 64 + name.capacity();
                    if bytes > 256 * 1024 || !safe_name(&name) {
                        return None;
                    }
                    entries.push((name, flags & FILE_ATTRIBUTE_DIRECTORY != 0));
                }
            }
            if next == 0 {
                break;
            }
            b = b.get(next..)?;
        }
    }
}

#[cfg(test)]
#[test]
fn read_ahead_handles_wide_nested_siblings_and_releases_workers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for n in 0..31 {
        for child in 0..3 {
            let dir = root.join(format!("f{n}/分支{child}/leaf"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("简体.txt"), "").unwrap();
        }
    }
    let mut index = Index::new(root.into(), root.join("cache"), 8 << 20);
    let mut readers = Readers::new(|| Some(()));
    let mut walk = Walk::new(root.into());
    walk.attach(&mut readers).unwrap();
    let job = Request {
        base: walk.prefetched.as_ref().unwrap().base.clone(),
        relative: PathBuf::from("f10").join("分支0"),
        stamp: 0,
        reply: mpsc::sync_channel(1).0,
    };
    let Some(Listing::Rows(stamp, rows)) = read(&job, &mut vec![0; 8192]) else {
        panic!("direct relative read failed")
    };
    assert_eq!(rows, vec![("leaf".to_string(), true)]);
    assert!(matches!(
        read(&Request { stamp, ..job }, &mut vec![0; 8192]),
        Some(Listing::Same)
    ));
    while walk.step(&mut index, &|| false).unwrap() {}
    assert!(readers.pool.upgrade().is_none());
    assert_eq!(
        (index.directory_count(), index.len(), index.missed()),
        (218, 310, 0)
    );
    fs::rename(root.join("f0"), root.join("moved")).unwrap();
    fs::write(root.join("f30/分支1/leaf/test.md"), "").unwrap();
    let mut walk = Walk::reconcile(root.into());
    walk.attach(&mut readers).unwrap();
    while walk.step(&mut index, &|| false).unwrap() {}
    assert_eq!(
        (index.directory_count(), index.len(), index.missed()),
        (218, 311, 0)
    );
    assert!(index.folder(&root.join("f0")).is_none());
    let mut busy = Readers::new(|| None::<()>);
    let mut walk = Walk::reconcile(root.into());
    walk.attach(&mut busy).unwrap();
    while walk.step(&mut index, &|| false).unwrap() {}
    assert_eq!(index.len(), 311);
    let mut walk = Walk::new(root.into());
    walk.attach(&mut readers).unwrap();
    assert!(walk.step(&mut index, &|| true).is_err());
    drop(walk);
    assert!(readers.pool.upgrade().is_none());
}
