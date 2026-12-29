use super::*;
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::ERROR_IO_INCOMPLETE,
    Storage::FileSystem::*,
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::*,
    },
};

// Query the directory itself with list permission. A protected, replaced
// or unsupported directory must go through the normal checked listing.
pub(super) fn directory_stamp(path: &Path) -> u64 {
    let Ok(file) = fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    else {
        return 0;
    };
    handle_stamp(&file)
}

pub(super) fn handle_stamp(file: &fs::File) -> u64 {
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: synchronous query into a correctly sized, aligned FILE_BASIC_INFO.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&mut info as *mut FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0
        || info.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
            != FILE_ATTRIBUTE_DIRECTORY
    {
        return 0;
    }
    info.ChangeTime as u64
}

/// Only used by the dedicated scan thread. Never alter a shared pool worker.
pub fn background() {
    // SAFETY: the pseudo handle denotes the calling thread and is not closed.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

pub fn volume(root: &Path) -> io::Result<u32> {
    let wide = root
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut serial = 0;
    // SAFETY: root is terminated, serial is writable and optional outputs are absent.
    if unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            null_mut(),
            0,
            &mut serial,
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(serial)
}

// Single outstanding operation on a dedicated directory handle. Heap addresses
// remain stable until GetOverlappedResult completes, including cancellation.
pub struct Watch {
    file: fs::File,
    root: PathBuf,
    op: Box<OVERLAPPED>,
    buffer: Box<[u32; 16384]>,
    pending: bool,
}
impl Watch {
    pub fn new(root: &Path) -> io::Result<Self> {
        let file = fs::OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED | FILE_FLAG_OPEN_REPARSE_POINT,
            )
            .open(root)?;
        let mut watch = Self {
            file,
            root: root.into(),
            op: Box::default(),
            buffer: Box::new([0; 16384]),
            pending: false,
        };
        watch.arm()?;
        Ok(watch)
    }
    fn arm(&mut self) -> io::Result<()> {
        *self.op = OVERLAPPED::default();
        // Size and mtime are fetched on demand for visible hits. Watching
        // every log/DB write overflows the volume-wide name notification buffer.
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SECURITY;
        // SAFETY: live directory handle, DWORD-aligned owned buffer and one
        // live OVERLAPPED. No callback or reference to the buffer while pending.
        if unsafe {
            ReadDirectoryChangesW(
                self.file.as_raw_handle(),
                self.buffer.as_mut_ptr().cast(),
                65536,
                1,
                filter,
                null_mut(),
                &mut *self.op,
                None,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.pending = true;
        Ok(())
    }
    pub fn poll(&mut self, excluded: &Path) -> io::Result<HashSet<PathBuf>> {
        let mut n = 0;
        // SAFETY: the handle and operation belong to this watcher.
        if unsafe { GetOverlappedResult(self.file.as_raw_handle(), &*self.op, &mut n, 0) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_IO_INCOMPLETE as i32) {
                return Ok(HashSet::new());
            }
            self.pending = false;
            return Err(error);
        }
        self.pending = false;
        // Zero bytes is a lost batch, never evidence that the index is fresh.
        if n == 0 || n > 65536 {
            return Err(invalid());
        }
        let mut dirs = HashSet::new();
        let mut offset = 0;
        loop {
            let header = self.buffer.get(offset..offset + 3).ok_or_else(invalid)?;
            let next = header[0] as usize;
            let len = header[2] as usize;
            if !len.is_multiple_of(2) || offset * 4 + 12 + len > n as usize {
                return Err(invalid());
            }
            // SAFETY: checked byte range, aligned start and completed read.
            let wide = unsafe {
                std::slice::from_raw_parts(
                    self.buffer.as_ptr().add(offset + 3).cast::<u16>(),
                    len / 2,
                )
            };
            let name = String::from_utf16(wide).map_err(|_| invalid())?;
            if !Path::new(&name)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            {
                return Err(invalid());
            }
            let path = self.root.join(name);
            if !path.starts_with(excluded)
                && let Some(parent) = path.parent()
            {
                dirs.insert(parent.to_owned());
            }
            if next == 0 {
                break;
            }
            if !next.is_multiple_of(4) || next < 12 + len {
                return Err(invalid());
            }
            offset += next / 4;
        }
        self.arm()?;
        Ok(dirs)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if self.pending {
            let mut n = 0;
            // SAFETY: wait for completion before freeing either heap allocation.
            unsafe {
                CancelIoEx(self.file.as_raw_handle(), &*self.op);
                GetOverlappedResult(self.file.as_raw_handle(), &*self.op, &mut n, 1);
            }
        }
    }
}
