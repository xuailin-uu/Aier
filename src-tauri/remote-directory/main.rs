//! Session-scoped Linux directory and text reader. No shell, network listener or write operations.
//! stdin: u32 path length (high bit requests file bytes), UTF-8 path. stdout: u32 frame length, status, records.
//! Integers are big endian. Keep limits and wire layout in sync with ssh/directory.rs.
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

const MAX_PATH: usize = 4096;
const MAX_ENTRIES: usize = 4096;

const FILE_FLAG: u32 = 1 << 31;
const MAX_TEXT: u64 = 4 * 1024 * 1024;

fn read_text(path: &str) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        return Ok(vec![6]);
    }
    if meta.is_dir() {
        return Ok(vec![7]);
    }
    if !meta.is_file() {
        return Ok(vec![8]);
    }
    // Linux x86-64: refuse a replaced symlink and never block on a FIFO.
    const O_NOFOLLOW: i32 = 0o400000;
    const O_NONBLOCK: i32 = 0o4000;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.dev() != meta.dev() || opened.ino() != meta.ino() {
        return Ok(vec![7]);
    }
    if opened.len() > MAX_TEXT {
        return Ok(vec![3]);
    }
    let mut frame = Vec::with_capacity(opened.len() as usize + 2);
    frame.push(0);
    file.take(MAX_TEXT + 1).read_to_end(&mut frame)?;
    if frame.len() > MAX_TEXT as usize + 1 {
        return Ok(vec![3]);
    }
    Ok(frame)
}

fn reply(path: &str, file: bool) -> io::Result<Vec<u8>> {
    if !path.starts_with('/')
        || path.chars().any(char::is_control)
        || (path != "/" && path[1..].split('/').any(|s| matches!(s, "" | "." | "..")))
    {
        return Ok(vec![4]);
    }
    if file {
        return read_text(path);
    }
    let mut frame = vec![0];
    let mut count = 0;
    for item in fs::read_dir(path)? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if name.chars().any(char::is_control) {
            continue;
        }
        count += 1;
        if count > MAX_ENTRIES || name.len() > 1024 {
            return Ok(vec![3]);
        }
        // DirEntry::metadata does not follow symlinks.
        let meta = item.metadata()?;
        frame.extend_from_slice(&(name.len() as u32).to_be_bytes());
        frame.extend_from_slice(name.as_bytes());
        frame.extend_from_slice(&meta.mode().to_be_bytes());
        frame.extend_from_slice(&meta.uid().to_be_bytes());
        frame.extend_from_slice(&meta.gid().to_be_bytes());
        frame.extend_from_slice(&meta.size().to_be_bytes());
        frame.extend_from_slice(&meta.mtime().to_be_bytes());
    }
    Ok(frame)
}

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    output.write_all(b"AIDIR02\n")?;
    output.flush()?;
    let mut path = [0u8; MAX_PATH];
    loop {
        let mut length = [0u8; 4];
        if input.read(&mut length[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut length[1..])?;
        let request = u32::from_be_bytes(length);
        let len = (request & !FILE_FLAG) as usize;
        if len == 0 || len > path.len() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        input.read_exact(&mut path[..len])?;
        let path = std::str::from_utf8(&path[..len]).map_err(|_| io::ErrorKind::InvalidData)?;
        let reply = reply(path, request & FILE_FLAG != 0).unwrap_or_else(|e| {
            vec![match e.kind() {
                io::ErrorKind::NotFound => 1,
                io::ErrorKind::PermissionDenied => 2,
                _ => 5,
            }]
        });
        output.write_all(&(reply.len() as u32).to_be_bytes())?;
        output.write_all(&reply)?;
        output.flush()?;
    }
}
