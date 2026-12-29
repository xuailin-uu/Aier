//! Explicit, one-build directory reader. The elevated child never starts Tauri,
//! opens a database, writes a snapshot, reads file contents or accepts commands.
use super::*;
use std::{
    io::{Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
    Storage::FileSystem::*,
    System::{
        Pipes::*,
        Threading::*,
        WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
    },
    UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
};

const FLAG: &str = "--aier-index-reader";
// Same 256 KiB listing budget as the no-reparse SSD reader, plus framing and
// UTF-8 path storage. Only one listing can be in flight.
const FRAME: usize = 512 * 1024;
const IO_WAIT: Duration = Duration::from_secs(15);
fn pipe_name(id: u128) -> String {
    format!(r"\\.\pipe\Aier.IndexReader.{id:032x}")
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub struct AdminReader {
    pipe: Mutex<Option<fs::File>>,
    child: OwnedHandle,
}

impl Index {
    pub fn use_admin_reader(&mut self, reader: &Arc<AdminReader>) {
        self.admin = Arc::downgrade(reader);
    }
}

impl AdminReader {
    fn listen(id: u128) -> io::Result<fs::File> {
        let name = wide(&pipe_name(id));
        // SAFETY: unique local instance, process default ACL, no inheritance.
        let h = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                FRAME as u32,
                FRAME as u32,
                0,
                null(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the newly created server handle is uniquely owned.
        let pipe = unsafe { fs::File::from_raw_handle(h) };
        // SAFETY: nonblocking server handle. Start listening before showing UAC.
        if unsafe { ConnectNamedPipe(h, null_mut()) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(536) {
                return Err(error);
            }
        }
        Ok(pipe)
    }

    pub fn launch(id: u128) -> io::Result<Arc<Self>> {
        let pipe = Self::listen(id)?;
        let exe: Vec<_> = std::env::current_exe()?
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let verb = wide("runas");
        let args = wide(&format!("{FLAG} {id}"));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: verb.as_ptr(),
            lpFile: exe.as_ptr(),
            lpParameters: args.as_ptr(),
            ..Default::default()
        };
        // SAFETY: synchronous UAC for this executable and a host-generated nonce only.
        if unsafe { ShellExecuteExW(&mut info) } == 0 || info.hProcess.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: SEE_MASK_NOCLOSEPROCESS transfers the process handle to us.
        let child = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        Self::accept(pipe, child)
    }

    fn accept(pipe: fs::File, child: OwnedHandle) -> io::Result<Arc<Self>> {
        let h = pipe.as_raw_handle();
        let mut reader = Self {
            pipe: Mutex::new(Some(pipe)),
            child,
        };
        let mut pid = 0;
        let mut ready = [0u8; 1];
        let pipe = reader
            .pipe
            .get_mut()
            .map_err(|_| invalid())?
            .as_mut()
            .ok_or_else(invalid)?;
        // SAFETY: the child handle stays owned until this function returns.
        receive(pipe, &mut ready, &|| unsafe {
            WaitForSingleObject(reader.child.as_raw_handle(), 0) == WAIT_OBJECT_0
        })?;
        // SAFETY: live connected pipe and process, writable PID output.
        if ready != [1]
            || unsafe {
                GetNamedPipeClientProcessId(h, &mut pid) == 0
                    || pid != GetProcessId(reader.child.as_raw_handle())
            }
        {
            return Err(invalid());
        }
        Ok(Arc::new(reader))
    }

    pub fn connected(&self) -> bool {
        // SAFETY: the process handle is held for the lifetime of the reader.
        self.pipe.lock().is_ok_and(|p| p.is_some())
            && unsafe { WaitForSingleObject(self.child.as_raw_handle(), 0) } != WAIT_OBJECT_0
    }

    pub(super) fn list(&self, path: &Path, stop: &dyn Fn() -> bool) -> Option<Vec<(String, bool)>> {
        let mut channel = self.pipe.lock().ok()?;
        let pipe = channel.as_mut()?;
        let bytes = path.to_str()?.as_bytes();
        let result = (|| -> io::Result<_> {
            pipe.write_all(&(bytes.len() as u32).to_le_bytes())?;
            pipe.write_all(bytes)?;
            let mut len = [0; 4];
            receive(pipe, &mut len, stop)?;
            let length = u32::from_le_bytes(len) as usize;
            if length == 0 {
                return Ok(None);
            }
            if length > FRAME {
                return Err(invalid());
            }
            let mut data = vec![0; length];
            receive(pipe, &mut data, stop)?;
            decode(&data).map(Some)
        })();
        if result.is_err() {
            channel.take();
        }
        result.ok().flatten()
    }
}

impl Drop for AdminReader {
    fn drop(&mut self) {
        self.pipe
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        // SAFETY: only wait for our own child. Closing the pipe ends its read loop.
        unsafe {
            let child = self.child.as_raw_handle();
            if WaitForSingleObject(child, 1000) != WAIT_OBJECT_0 {
                // Only this per-request read-only helper is eligible for termination.
                TerminateProcess(child, 1);
                WaitForSingleObject(child, 500);
            }
        }
    }
}

fn receive(pipe: &mut fs::File, mut buffer: &mut [u8], stop: &dyn Fn() -> bool) -> io::Result<()> {
    let start = Instant::now();
    while !buffer.is_empty() {
        if stop() {
            return Err(cancelled());
        }
        if start.elapsed() >= IO_WAIT {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match pipe.read(buffer) {
            Ok(0) => std::thread::sleep(Duration::from_millis(5)),
            Ok(n) => buffer = &mut buffer[n..],
            Err(e) if matches!(e.raw_os_error(), Some(232 | 536)) => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn decode(data: &[u8]) -> io::Result<Vec<(String, bool)>> {
    let mut input = data.strip_prefix(&[1]).ok_or_else(invalid)?;
    let mut rows = Vec::new();
    while let Some((&kind, rest)) = input.split_first() {
        let end = rest.iter().position(|v| *v == 0).ok_or_else(invalid)?;
        let name = std::str::from_utf8(&rest[..end]).map_err(|_| invalid())?;
        if kind > 1 || !safe_name(name) {
            return Err(invalid());
        }
        rows.push((name.to_owned(), kind == 1));
        input = &rest[end + 1..];
    }
    Ok(rows)
}

fn user(process: HANDLE) -> io::Result<Box<[usize; 128]>> {
    let mut raw = null_mut();
    // SAFETY: query-only process and token handles, aligned TOKEN_USER/SID buffer.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut buf = Box::new([0usize; 128]);
        let mut size = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&*buf) as u32,
            &mut size,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(buf)
    }
}

fn verify_host(pipe: &fs::File) -> io::Result<()> {
    let mut pid = 0;
    let mut name = vec![0u16; 32768];
    let mut len = name.len() as u32;
    // SAFETY: the connected server PID is supplied by Windows. Keep both
    // TOKEN_USER allocations alive while comparing the embedded SID pointers.
    unsafe {
        if GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) == 0 {
            return Err(invalid());
        }
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return Err(invalid());
        }
        let host = OwnedHandle::from_raw_handle(raw);
        let parent = user(host.as_raw_handle())?;
        let child = user(GetCurrentProcess())?;
        if EqualSid(
            (*parent.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*child.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) == 0
            || QueryFullProcessImageNameW(raw, 0, name.as_mut_ptr(), &mut len) == 0
            || !std::env::current_exe()?
                .as_os_str()
                .encode_wide()
                .eq(name[..len as usize].iter().copied())
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn listing(path: &str, buf: &mut [u64]) -> Option<Vec<u8>> {
    let bytes = path.as_bytes();
    if bytes.len() <= 3
        || !bytes[0].is_ascii_alphabetic()
        || &bytes[1..3] != b":\\"
        || !path[3..].split('\\').all(safe_name)
    {
        return None;
    }
    let root = &path[..3];
    // SAFETY: only a validated local drive root is passed.
    if !matches!(
        unsafe { GetDriveTypeW(wide(root).as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    ) {
        return None;
    }
    let base = fs::OpenOptions::new()
        .access_mode(FILE_TRAVERSE | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root)
        .ok()?;
    let ssd::Listing::Rows(_, rows) = ssd::read_relative(&base, Path::new(&path[3..]), 0, buf)?
    else {
        return None;
    };
    let mut reply = vec![1];
    for (name, directory) in rows {
        reply.push(u8::from(directory));
        reply.extend_from_slice(name.as_bytes());
        reply.push(0);
    }
    (reply.len() <= FRAME).then_some(reply)
}

fn serve(id: u128) -> io::Result<()> {
    let mut pipe = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_ANONYMOUS)
        .open(pipe_name(id))?;
    verify_host(&pipe)?;
    pipe.write_all(&[1])?;
    let mut buf = vec![0; 8192];
    let mut len = [0; 4];
    while pipe.read_exact(&mut len).is_ok() {
        let n = u32::from_le_bytes(len) as usize;
        if n == 0 || n > 32768 * 4 {
            return Err(invalid());
        }
        let mut bytes = vec![0; n];
        pipe.read_exact(&mut bytes)?;
        let path = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        let data = listing(path, &mut buf).unwrap_or_default();
        pipe.write_all(&(data.len() as u32).to_le_bytes())?;
        pipe.write_all(&data)?;
    }
    Ok(())
}

pub fn run_admin_reader() -> Option<io::Result<()>> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != FLAG {
        return None;
    }
    // SAFETY: query only the current effective token. A normal launch of the
    // helper flag must never produce a successful authorization handshake.
    if unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } == 0 {
        return Some(Err(io::ErrorKind::PermissionDenied.into()));
    }
    Some(
        match (
            args.next().and_then(|v| v.to_str()?.parse().ok()),
            args.next(),
        ) {
            (Some(id), None) => serve(id),
            _ => Err(invalid()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipe_roundtrip() {
        use std::os::windows::process::CommandExt;
        const ID: &str = "AIER_TEST_INDEX_READER";
        if let Ok(id) = std::env::var(ID) {
            serve(id.parse().unwrap()).unwrap();
            return;
        }
        let id = u128::from(std::process::id());
        let pipe = AdminReader::listen(id).unwrap();
        let fixture = tempfile::tempdir().unwrap();
        std::fs::write(fixture.path().join("example.txt"), "private contents").unwrap();
        std::fs::create_dir(fixture.path().join("folder")).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "administrator::tests::pipe_roundtrip"])
            .creation_flags(CREATE_NO_WINDOW)
            .env(ID, id.to_string())
            .spawn()
            .unwrap();
        let reader = AdminReader::accept(pipe, child.into()).unwrap();
        let mut rows = reader.list(fixture.path(), &|| false).unwrap();
        rows.sort();
        assert_eq!(
            rows,
            [("example.txt".into(), false), ("folder".into(), true)]
        );
        reader.pipe.lock().unwrap().take();
        // SAFETY: this test owns the child process handle throughout the wait.
        assert_eq!(
            unsafe { WaitForSingleObject(reader.child.as_raw_handle(), 2000) },
            WAIT_OBJECT_0
        );
    }

    #[test]
    fn directory_reader_rejects_untrusted_paths_and_frames() {
        for path in [
            r"\\host\share",
            r"C:\",
            r"D:\a\..\b",
            r"D:\file:stream",
            r"D:\folder/leaf",
            r"\\?\C:\a",
        ] {
            assert!(listing(path, &mut []).is_none());
        }
        assert_eq!(
            decode(b"\x01\x00doc\0\x01folder\0").unwrap(),
            [("doc".to_owned(), false), ("folder".to_owned(), true)]
        );
        for invalid in [
            b"\x01\x01..\0".as_slice(),
            b"\x01\x02file\0",
            b"\x01\x00a/b\0",
            b"\x01\x00open",
        ] {
            assert!(decode(invalid).is_err());
        }
    }
}
