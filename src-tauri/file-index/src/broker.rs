//! One short-lived SCM service invocation per NTFS checkpoint or replay.
//! Only a fixed local volume, its serial and a cursor cross the boundary.
//! The per-call local pipe accepts a SYSTEM writer only; no command stream,
//! filenames, security tokens or volume handles are transferred.
use super::*;
use std::{
    io::Write,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING,
        ERROR_SERVICE_ALREADY_RUNNING, INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, GetDriveTypeW, PIPE_ACCESS_INBOUND, ReadFile,
        SECURITY_ANONYMOUS,
    },
    System::{Pipes::*, Services::*, WindowsProgramming::DRIVE_FIXED},
};
const NAME: &str = "AierIndexJournal";
const WAIT: Duration = Duration::from_secs(15);
const MAX_IDS: usize = 16 * 1024 * 1024 / 8;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn pipe_name(nonce: u128) -> String {
    format!(r"\\.\pipe\Aier.Index.v1.{nonce:032x}")
}
fn valid_drive(root: &Path) -> io::Result<u8> {
    let s = root.to_str().ok_or_else(invalid)?;
    if s.len() != 3 || !s.ends_with(":\\") || !s.as_bytes()[0].is_ascii_alphabetic() {
        return Err(invalid());
    }
    // SAFETY: wide is NUL terminated for the duration of the call.
    if unsafe { GetDriveTypeW(wide(s).as_ptr()) } != DRIVE_FIXED {
        return Err(invalid());
    }
    Ok(s.as_bytes()[0])
}
struct Service(SC_HANDLE);
impl Service {
    fn check(h: SC_HANDLE) -> io::Result<Self> {
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(h))
        }
    }
    fn open() -> io::Result<Self> {
        // SAFETY: local SCM, no database override, constant service name and minimal rights.
        unsafe {
            let scm = Self::check(OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT))?;
            Self::check(OpenServiceW(scm.0, wide(NAME).as_ptr(), SERVICE_START))
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: the non-null SCM handle is uniquely owned.
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn response_pipe(nonce: u128) -> io::Result<fs::File> {
    response_pipe_with_acl(nonce, "D:P(A;;GA;;;SY)")
}
fn response_pipe_with_acl(nonce: u128, acl: &str) -> io::Result<fs::File> {
    let mut sd = null_mut();
    // SAFETY: valid out pointer; descriptor freed immediately after CreateNamedPipe.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(acl).as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    // SAFETY: one local, nonblocking inbound instance. No handles inherited.
    let h = unsafe {
        CreateNamedPipeW(
            wide(&pipe_name(nonce)).as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            65536,
            0,
            &sa,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: descriptor was allocated by the conversion function.
    unsafe {
        LocalFree(sd);
    }
    if h == INVALID_HANDLE_VALUE {
        return Err(err);
    }
    // SAFETY: unique ownership of a valid pipe handle.
    let pipe = unsafe { fs::File::from_raw_handle(h) };
    // SAFETY: the pipe is synchronous with PIPE_NOWAIT, so this starts listening.
    if unsafe { ConnectNamedPipe(h, null_mut()) } == 0 {
        let e = io::Error::last_os_error();
        if !matches!(
            e.raw_os_error().map(|c| c as u32),
            Some(ERROR_PIPE_LISTENING | ERROR_PIPE_CONNECTED)
        ) {
            return Err(e);
        }
    }
    Ok(pipe)
}
fn pause(start: Instant, stop: &dyn Fn() -> bool) -> io::Result<()> {
    if stop() {
        return Err(cancelled());
    }
    if start.elapsed() >= WAIT {
        return Err(io::ErrorKind::TimedOut.into());
    }
    thread::sleep(Duration::from_millis(10));
    Ok(())
}
pub(super) fn request(
    root: &Path,
    from: Option<Cursor>,
    stop: &dyn Fn() -> bool,
) -> io::Result<(Cursor, HashSet<u64>)> {
    let service = Service::open()?;
    let letter = valid_drive(root)?;
    let serial = volume(root)?;
    let mut random = [0u8; 16];
    // SAFETY: system RNG and exactly 16 writable bytes.
    if unsafe {
        BCryptGenRandom(
            null_mut(),
            random.as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } != 0
    {
        return Err(invalid());
    }
    let nonce = u128::from_le_bytes(random);
    let pipe = response_pipe(nonce)?;
    let c = from.unwrap_or(Cursor { id: 0, next: -1 });
    let args = wide(&format!("{letter}:{serial}:{}:{}:{nonce}", c.id, c.next));
    let start = Instant::now();
    loop {
        if stop() {
            return Err(cancelled());
        }
        // SAFETY: the service handle and NUL-terminated argument remain live.
        if unsafe { StartServiceW(service.0, 1, &args.as_ptr()) } != 0 {
            break;
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_SERVICE_ALREADY_RUNNING as i32) {
            return Err(e);
        }
        pause(start, stop)?;
    }
    receive(pipe, start, from, stop)
}

fn receive(
    pipe: fs::File,
    start: Instant,
    from: Option<Cursor>,
    stop: &dyn Fn() -> bool,
) -> io::Result<(Cursor, HashSet<u64>)> {
    let mut data = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        if stop() {
            return Err(cancelled());
        }
        // std::fs::File maps ERROR_NO_DATA to EOF on a nonblocking pipe.
        // ReadFile preserves the distinction between backpressure and close.
        let mut count = 0;
        // SAFETY: live synchronous handle and buffer; count is a valid output.
        let ok = unsafe {
            ReadFile(
                pipe.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut count,
                null_mut(),
            )
        };
        let chunk = if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(count as usize)
        };
        match chunk {
            Ok(0) => pause(start, stop)?,
            Ok(n) => {
                if data.len() + n > 24 + MAX_IDS * 8 {
                    return Err(invalid());
                }
                data.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => break,
            Err(e)
                if matches!(
                    e.raw_os_error().map(|c| c as u32),
                    Some(ERROR_NO_DATA | ERROR_PIPE_LISTENING)
                ) =>
            {
                pause(start, stop)?
            }
            Err(e) => return Err(e),
        }
    }
    decode(&data, from)
}
fn decode(data: &[u8], from: Option<Cursor>) -> io::Result<(Cursor, HashSet<u64>)> {
    if data.len() < 24 || !data.len().is_multiple_of(8) {
        return Err(invalid());
    }
    let word = |i| {
        Ok::<_, io::Error>(u64::from_le_bytes(
            data[i..i + 8].try_into().map_err(|_| invalid())?,
        ))
    };
    let cursor = Cursor {
        id: word(0)?,
        next: word(8)? as i64,
    };
    let n = word(16)?;
    if n > MAX_IDS as u64
        || n as usize != (data.len() - 24) / 8
        || cursor.next < 0
        || from.map_or(n != 0, |c| c.id != cursor.id || c.next > cursor.next)
    {
        return Err(invalid());
    }
    let mut ids = HashSet::new();
    for i in (24..data.len()).step_by(8) {
        ids.insert(word(i)?);
    }
    Ok((cursor, ids))
}

fn serve(arg: &str) -> io::Result<()> {
    let mut parts = arg.split(':');
    let mut field = || parts.next().ok_or_else(invalid);
    let letter = field()?.parse::<u8>().map_err(|_| invalid())?;
    let serial = field()?.parse::<u32>().map_err(|_| invalid())?;
    let id = field()?.parse::<u64>().map_err(|_| invalid())?;
    let next = field()?.parse::<i64>().map_err(|_| invalid())?;
    let nonce = field()?.parse::<u128>().map_err(|_| invalid())?;
    if parts.next().is_some() || !letter.is_ascii_alphabetic() || next < -1 {
        return Err(invalid());
    }
    let root = PathBuf::from(format!("{}:\\", letter as char));
    valid_drive(&root)?;
    if volume(&root)? != serial {
        return Err(invalid());
    }
    let pipe = writer(nonce)?;
    let start = Instant::now();
    let journal = Journal::open(&root)?;
    let (end, ids) = if next < 0 {
        (journal.cursor()?, HashSet::new())
    } else {
        journal.changed_parents(Cursor { id, next }, &|| start.elapsed() >= WAIT)?
    };
    transmit(pipe, start, end, ids)
}

fn writer(nonce: u128) -> io::Result<fs::File> {
    // The service may only send data. Deny impersonation by the pipe owner.
    let pipe = fs::OpenOptions::new()
        .write(true)
        .security_qos_flags(SECURITY_ANONYMOUS)
        .open(pipe_name(nonce))?;
    // SAFETY: pipe is live and the mode pointer is valid. Never wait for a stalled reader.
    if unsafe { SetNamedPipeHandleState(pipe.as_raw_handle(), &PIPE_NOWAIT, null(), null()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(pipe)
}
fn transmit(mut pipe: fs::File, start: Instant, end: Cursor, ids: HashSet<u64>) -> io::Result<()> {
    let mut data = Vec::with_capacity(24 + ids.len() * 8);
    data.extend_from_slice(&end.id.to_le_bytes());
    data.extend_from_slice(&end.next.to_le_bytes());
    data.extend_from_slice(&(ids.len() as u64).to_le_bytes());
    for id in ids {
        data.extend_from_slice(&id.to_le_bytes());
    }
    let mut rest = &data[..];
    while !rest.is_empty() {
        if start.elapsed() >= WAIT {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match pipe.write(&rest[..rest.len().min(65536)])? {
            0 => pause(start, &|| false)?,
            n => rest = &rest[n..],
        }
    }
    Ok(())
}

unsafe extern "system" fn control(_: u32) {}
unsafe extern "system" fn service_main(argc: u32, argv: *mut *mut u16) {
    // SAFETY: SCM invokes this entry with an argument vector valid until return.
    let h = unsafe { RegisterServiceCtrlHandlerW(wide(NAME).as_ptr(), Some(control)) };
    if h.is_null() {
        return;
    }
    let mut status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: SERVICE_RUNNING,
        ..Default::default()
    };
    // SAFETY: registered SCM status handle and initialized structure.
    unsafe {
        SetServiceStatus(h, &status);
    }
    let result = (|| -> io::Result<()> {
        if argc != 2 || argv.is_null() {
            return Err(invalid());
        }
        // SAFETY: the SCM supplies exactly two terminated strings including the service name.
        let arg = unsafe { *argv.add(1) };
        if arg.is_null() {
            return Err(invalid());
        }
        let mut len = 0;
        // SAFETY: stop at the first NUL, bounding the fixed decimal request format.
        while len < 96 && unsafe { *arg.add(len) } != 0 {
            len += 1
        }
        if len == 96 {
            return Err(invalid());
        }
        // SAFETY: all len elements were just checked.
        serve(
            &String::from_utf16(unsafe { std::slice::from_raw_parts(arg, len) })
                .map_err(|_| invalid())?,
        )
    })();
    status.dwCurrentState = SERVICE_STOPPED;
    status.dwWin32ExitCode = u32::from(result.is_err());
    // SAFETY: last call on this service status handle.
    unsafe {
        SetServiceStatus(h, &status);
    }
}
pub fn run_service() -> io::Result<()> {
    let mut name = wide(NAME);
    let entries = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: terminated service table and name stay live until dispatch returns.
    if unsafe { StartServiceCtrlDispatcherW(entries.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn rejects_truncated_foreign_or_regressed_journal() {
    let from = Some(Cursor { id: 7, next: 12 });
    let bytes = [7u64, 13, 1, 42]
        .into_iter()
        .flat_map(u64::to_le_bytes)
        .collect::<Vec<_>>();
    assert!(decode(&bytes, from).unwrap().1.contains(&42));
    for n in 0..bytes.len() {
        assert!(decode(&bytes[..n], from).is_err());
    }
    for c in [Cursor { id: 8, next: 12 }, Cursor { id: 7, next: 15 }] {
        assert!(decode(&bytes, Some(c)).is_err());
    }
    assert!(decode(&bytes, None).is_err());
    assert!(serve("0:1:2:3:4").is_err());
}

#[cfg(test)]
#[test]
fn pipe_accepts_only_allowed_writer_and_reassembles_multiple_chunks() {
    let nonce = u128::from(std::process::id());
    let locked = response_pipe(nonce).unwrap();
    assert!(writer(nonce).is_err());
    drop(locked);
    let nonce = nonce + 1;
    let pipe = response_pipe_with_acl(nonce, "D:P(A;;GA;;;IU)(A;;GA;;;SY)(A;;GA;;;BA)").unwrap();
    let start = Instant::now();
    let worker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        transmit(
            writer(nonce)?,
            start,
            Cursor { id: 3, next: 40 },
            (0..24000).collect(),
        )
    });
    let result = receive(pipe, start, Some(Cursor { id: 3, next: 12 }), &|| false);
    worker.join().unwrap().unwrap();
    let (_, ids) = result.unwrap();
    assert_eq!(ids.len(), 24000);
    assert!(ids.contains(&23999));
}
