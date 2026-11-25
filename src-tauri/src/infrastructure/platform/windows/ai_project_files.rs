//! Pin the ancestry for absolute Windows paths used by the project file broker.
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ,
};

pub(crate) fn lock_directory(path: &Path) -> io::Result<(PathBuf, Vec<File>)> {
    let path =
        super::collection_files::validate_local(path).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut handles = Vec::new();
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if ancestor.parent().is_none() {
            continue;
        }
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(ancestor)?;
        let meta = handle.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        handles.push(handle);
    }
    Ok((path, handles))
}

pub(crate) fn open_marker(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

fn handle_information(
    file: &File,
) -> io::Result<windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the live handle and the API writes only into info.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
    Ok(info)
}

pub(crate) fn single_link(file: &File) -> io::Result<bool> {
    Ok(handle_information(file)?.nNumberOfLinks == 1)
}

pub(crate) fn directory_identity(file: &File) -> io::Result<String> {
    let info = handle_information(file)?;
    Ok(format!(
        "win:{:x}:{:x}:{:x}:{:x}:{:x}",
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime
    ))
}

/// The file opened for comparison is also the transacted writer. Another process
/// cannot replace the verified bytes between the baseline check and the commit.
#[cfg(test)]
pub(crate) fn commit_candidates(
    changes: &[crate::modules::ai::task_writeback::Change],
    root: &Path,
    cancellation: &tokio_util::sync::CancellationToken,
) -> crate::error::AppResult<()> {
    commit_scoped_candidates(changes, |_| Ok(root), cancellation)
}

pub(crate) fn commit_scoped_candidates<'a>(
    changes: &[crate::modules::ai::task_writeback::Change],
    root_for: impl Fn(&crate::modules::ai::task_writeback::Change) -> crate::error::AppResult<&'a Path>,
    cancellation: &tokio_util::sync::CancellationToken,
) -> crate::error::AppResult<()> {
    use crate::error::AppErrorDto;
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE},
        Storage::FileSystem::{
            CREATE_NEW, CommitTransaction, CreateDirectoryTransactedW, CreateFileTransactedW,
            CreateTransaction, OPEN_EXISTING,
        },
    };
    use windows::core::{HSTRING, PCWSTR};
    let failed = || {
        AppErrorDto::new(
            "ai.task_writeback_unavailable",
            "目标卷不支持事务写入或文件不可写",
        )
    };
    let conflict = || {
        AppErrorDto::new(
            "ai.task_writeback_conflict",
            "目标文件的基线、链接或占用状态已变化",
        )
    };
    // SAFETY: default security, no caller-owned pointers; the returned transaction
    // is exclusively owned. Closing its last handle rolls back uncommitted writes.
    let transaction = unsafe {
        CreateTransaction(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            0,
            0,
            3000,
            PCWSTR::null(),
        )
    }
    .map_err(|_| failed())?;
    let owned = unsafe { OwnedHandle::from_raw_handle(transaction.0) };
    let transaction = HANDLE(owned.as_raw_handle());
    let mut ancestors = Vec::new();
    let mut created = std::collections::BTreeSet::new();
    for change in changes {
        let root = root_for(change)?;
        let target = root.join(&change.path);
        let mut parent = target.parent().ok_or_else(failed)?;
        let mut missing = Vec::new();
        // Pin the nearest existing ancestor. Children created inside this transaction
        // are private until commit; an external occupant makes creation fail.
        while parent != root {
            match std::fs::symlink_metadata(parent) {
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    missing.push(parent.to_owned());
                }
                Err(_) => return Err(conflict()),
            }
            parent = parent.parent().ok_or_else(failed)?;
        }
        ancestors.push(lock_directory(parent).map_err(|_| conflict())?.1);
        for directory in missing.into_iter().rev() {
            if created.insert(directory.clone()) {
                // SAFETY: the transaction owns these directories; the path lives for the call.
                unsafe {
                    CreateDirectoryTransactedW(
                        PCWSTR::null(),
                        &HSTRING::from(directory.as_os_str()),
                        None,
                        transaction,
                    )
                }
                .map_err(|_| conflict())?;
            }
        }
        let filename = HSTRING::from(target.as_os_str());
        // SAFETY: filename lives throughout the call, no template or extended
        // parameters. OPEN_REPARSE_POINT prevents a final symlink traversal.
        let handle = unsafe {
            CreateFileTransactedW(
                &filename,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ,
                None,
                if change.baseline.is_some() {
                    OPEN_EXISTING
                } else {
                    CREATE_NEW
                },
                FILE_FLAG_OPEN_REPARSE_POINT,
                None,
                transaction,
                None,
                None,
            )
        }
        .map_err(|error| match error.code().0 as u32 & 0xffff {
            2 | 3 | 32 | 33 | 80 | 183 | 6800 => conflict(),
            _ => failed(),
        })?;
        // SAFETY: ownership of precisely this valid, fresh handle moves to File.
        let mut file = unsafe { File::from_raw_handle(handle.0) };
        let meta = file.metadata().map_err(|_| failed())?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || !single_link(&file).map_err(|_| failed())?
            || meta.len() > 32768
        {
            return Err(conflict());
        }
        if let Some(expected) = &change.baseline {
            let mut before = Vec::new();
            (&mut file)
                .take(32769)
                .read_to_end(&mut before)
                .map_err(|_| failed())?;
            if format!("{:x}", Sha256::digest(&before)) != *expected {
                return Err(conflict());
            }
        }
        file.rewind().map_err(|_| failed())?;
        file.write_all(change.text.as_bytes())
            .map_err(|_| failed())?;
        file.set_len(change.text.len() as u64)
            .map_err(|_| failed())?;
    }
    if cancellation.is_cancelled() {
        return Err(AppErrorDto::new("ai.cancelled", "写回前任务已取消"));
    }
    // SAFETY: the transaction and pinned directories are live, all transacted
    // file handles are closed. NTFS publishes the complete set or rolls it back.
    unsafe { CommitTransaction(transaction) }.map_err(|_| failed())
}
