//! Pin the ancestry for absolute Windows paths used by the project file broker.
use crate::modules::ai::task_writeback::WritebackBudget;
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
    // Validate each opened ancestor below so a missing parent keeps its OS error.
    let path = super::collection_files::validate_local_syntax(path)
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    pin_directory_ancestry(path)
}

// Only project bindings may use WSL shares. Windows commands retain local drive validation.
pub(crate) fn lock_project_directory(path: &Path) -> io::Result<(PathBuf, Vec<File>)> {
    use std::path::Component;
    let Some(path) = crate::modules::windows_path::normalize_wsl_unc_path(path) else {
        return lock_directory(path);
    };
    if !path.is_absolute()
        || path.as_os_str().len() > 32768
        || path.components().count() > 128
        || path.components().any(|part| match part {
            Component::ParentDir | Component::CurDir => true,
            Component::Normal(name) => name.to_string_lossy().contains([':', '\0']),
            _ => false,
        })
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    pin_directory_ancestry(&path)
}

fn pin_directory_ancestry(path: &Path) -> io::Result<(PathBuf, Vec<File>)> {
    let mut handles = Vec::new();
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if ancestor.parent().is_none() && ancestor != path {
            continue;
        }
        handles.push(pin_directory(ancestor)?);
    }
    Ok((path.to_owned(), handles))
}

// A caller descending from a verified root can pin just the child while it
// continues to hold the parent's ancestry.
pub(crate) fn pin_directory(path: &Path) -> io::Result<File> {
    let handle = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = handle.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(handle)
}

pub(crate) fn matches_spelling(path: &Path, expected: &str) -> io::Result<bool> {
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: The validated path contains no wildcard; the API fills one owned structure.
    match unsafe { FindFirstFileW(&windows::core::HSTRING::from(path.as_os_str()), &mut data) } {
        Ok(handle) => {
            // SAFETY: This is the search handle returned by the immediately preceding call.
            unsafe { FindClose(handle) }?;
            Ok(data
                .cFileName
                .split(|c| *c == 0)
                .next()
                .unwrap_or_default()
                .iter()
                .copied()
                .eq(expected.encode_utf16()))
        }
        Err(e) if matches!(e.code().0 as u32 & 0xffff, 2 | 3 | 267) => Ok(false),
        Err(e) => Err(e.into()),
    }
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

pub(crate) fn wsl_file_index(file: &File) -> io::Result<u64> {
    let info = handle_information(file)?;
    let index = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
    if index == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(index)
}

pub(crate) fn wsl_directory_identity(file: &File, distribution: &str) -> io::Result<String> {
    let info = handle_information(file)?;
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // The WSL UNC provider may change the reported creation time when it
    // enumerates a directory. The file index remains stable across reads.
    Ok(format!(
        "wsl:{}:{:x}:{:x}:{:x}",
        distribution.to_ascii_lowercase(),
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow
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
    commit_scoped_candidates(
        changes,
        |_| Ok(root),
        &WritebackBudget::new(cancellation.clone()),
    )
}

pub(crate) fn commit_scoped_candidates<'a>(
    changes: &[crate::modules::ai::task_writeback::Change],
    root_for: impl Fn(&str) -> crate::error::AppResult<&'a Path>,
    budget: &WritebackBudget,
) -> crate::error::AppResult<()> {
    commit_project_changes(changes, root_for, budget).map(|_| ())
}

pub(crate) fn commit_project_changes<'a>(
    changes: &[crate::modules::ai::task_writeback::Change],
    root_for: impl Fn(&str) -> crate::error::AppResult<&'a Path>,
    budget: &WritebackBudget,
) -> crate::error::AppResult<std::collections::BTreeMap<String, String>> {
    use crate::modules::ai::task_writeback::Entry;
    use std::collections::{BTreeMap, BTreeSet};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            CommitTransaction, CreateDirectoryTransactedW, CreateTransaction,
            DeleteFileTransactedW, MOVE_FILE_FLAGS, MoveFileTransactedW,
            RemoveDirectoryTransactedW,
        },
    };
    use windows::core::{HSTRING, PCWSTR};

    #[cfg(test)]
    let trial = root_for("project")
        .ok()
        .and_then(crate::modules::ai::t08_faults::Trial::at);
    #[cfg(test)]
    if let Some(trial) = &trial {
        trial.before(changes);
    }
    let resolve = |path: &str| {
        let (mount, name) = path
            .strip_prefix('/')
            .and_then(|p| p.split_once('/'))
            .ok_or_else(conflict)?;
        crate::modules::ai::task_shell::validate_path(name)?;
        Ok::<_, crate::error::AppErrorDto>((root_for(mount)?, name.to_owned()))
    };
    // SAFETY: The returned handle is exclusively owned; dropping an uncommitted
    // transaction rolls back every operation, including temporary rename targets.
    let tx = unsafe {
        CreateTransaction(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            0,
            0,
            5000,
            PCWSTR::null(),
        )
    }
    .map_err(|_| unavailable())?;
    let owned = unsafe { OwnedHandle::from_raw_handle(tx.0) };
    let tx = HANDLE(owned.as_raw_handle());
    let mut locations = BTreeMap::new();
    let mut directories_to_remove = BTreeSet::new();
    let mut staged = BTreeMap::new();
    let mut staging_directories = BTreeMap::new();
    for change in changes {
        budget.check()?;
        let (root, name) = resolve(&change.path)?;
        let target = root.join(name);
        if change.before == Some(Entry::Directory) {
            directories_to_remove.insert(target.clone());
        }
        if let Some(from) = &change.moved_from {
            let (source_root, _) = resolve(from)?;
            let staging = staging_directories
                .entry(source_root.to_owned())
                .or_insert_with(|| {
                    source_root.join(format!(".toolbox-move-{}", uuid::Uuid::new_v4()))
                });
            staged.insert(from.clone(), staging.join(staged.len().to_string()));
        }
        locations.insert(change.path.clone(), target);
    }
    // Pin the existing directory chains through commit. Directories scheduled for
    // removal are unpinned only immediately before their own transacted removal.
    let mut pins = BTreeMap::new();
    for change in changes {
        budget.check()?;
        let target = &locations[&change.path];
        let mut parent = target.parent().ok_or_else(conflict)?;
        loop {
            if pins.contains_key(parent) {
                break;
            }
            match std::fs::symlink_metadata(parent) {
                Ok(meta) if meta.is_dir() => {
                    let (_, chain) = lock_directory(parent).map_err(|_| conflict())?;
                    let paths = parent
                        .ancestors()
                        .filter(|p| p.parent().is_some())
                        .collect::<Vec<_>>();
                    for (path, handle) in paths.into_iter().rev().zip(chain) {
                        pins.entry(path.to_owned()).or_insert(handle);
                    }
                    break;
                }
                Ok(_)
                    if changes.iter().any(|c| {
                        locations[&c.path] == parent && c.after == Some(Entry::Directory)
                    }) =>
                {
                    ()
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    ()
                }
                _ => return Err(conflict()),
            }
            parent = parent.parent().ok_or_else(conflict)?;
        }
        if let Some(ref expected) = change.before {
            verify_transacted(tx, target, expected, budget).map_err(|mut error| {
                if error.code == "ai.task_writeback_conflict" {
                    let kind = if *expected == Entry::Directory {
                        "目录"
                    } else {
                        "文件"
                    };
                    error.message =
                        format!("写回冲突 {}：预期原{kind}，{}", change.path, error.message);
                }
                error
            })?;
        }
    }
    for staging in staging_directories.values() {
        // SAFETY: CREATE_NEW semantics keep this transaction-private directory disjoint from user files.
        unsafe {
            CreateDirectoryTransactedW(
                PCWSTR::null(),
                &HSTRING::from(staging.as_os_str()),
                None,
                tx,
            )
        }
        .map_err(|e| windows_conflict("准备移动", e))?;
    }
    let move_path = |from: &Path, to: &Path| {
        use windows::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, CopyFileTransactedW};
        let from = HSTRING::from(from.as_os_str());
        let to = HSTRING::from(to.as_os_str());
        // SAFETY: Both validated paths and the live transaction outlast these calls.
        match unsafe { MoveFileTransactedW(&from, &to, None, None, MOVE_FILE_FLAGS(0), tx) } {
            Ok(()) => Ok(()),
            // A pre-existing destination directory may be pinned against writes to
            // its reparse metadata. Preserve that pin and transfer the file atomically.
            Err(e) if matches!(e.code().0 as u32 & 0xffff, 17 | 32) => unsafe {
                CopyFileTransactedW(&from, &to, None, None, None, COPY_FILE_FAIL_IF_EXISTS.0, tx)
                    .and_then(|()| DeleteFileTransactedW(&from, tx))
            }
            .map_err(|e| windows_conflict("移动", e)),
            Err(e) => Err(windows_conflict("移动", e)),
        }
    };
    for (from, temp) in &staged {
        budget.check()?;
        move_path(locations.get(from).ok_or_else(conflict)?, temp)?;
    }
    for change in changes {
        budget.check()?;
        if matches!(change.before, Some(Entry::File(_)))
            && !matches!(change.after, Some(Entry::File(_)))
            && !staged.contains_key(&change.path)
        {
            // SAFETY: The verified regular file and its parent belong to this transaction.
            unsafe {
                DeleteFileTransactedW(&HSTRING::from(locations[&change.path].as_os_str()), tx)
            }
            .map_err(|e| windows_conflict(&format!("删除文件 {}", change.path), e))?;
        }
    }
    for target in directories_to_remove.iter().rev() {
        budget.check()?;
        pins.remove(target);
        // SAFETY: Only an empty directory can be removed. An unobserved child aborts the batch.
        unsafe { RemoveDirectoryTransactedW(&HSTRING::from(target.as_os_str()), tx) }
            .map_err(|e| windows_conflict("删除目录", e))?;
    }
    let mut created = BTreeMap::new();
    for change in changes.iter().filter(|c| c.after == Some(Entry::Directory)) {
        budget.check()?;
        // SAFETY: Parents precede children in the virtual-path ordering; an existing target is a conflict.
        unsafe {
            CreateDirectoryTransactedW(
                PCWSTR::null(),
                &HSTRING::from(locations[&change.path].as_os_str()),
                None,
                tx,
            )
        }
        .map_err(|e| windows_conflict(&format!("创建目录 {}（预期不存在）", change.path), e))?;
        if change.before.is_none() {
            let directory = transacted_file(tx, &locations[&change.path], true, true)?;
            created.insert(
                change.path.clone(),
                directory_identity(&directory).map_err(|_| unavailable())?,
            );
        }
    }
    for change in changes {
        budget.check()?;
        if let Some(from) = &change.moved_from {
            move_path(
                staged.get(from).ok_or_else(conflict)?,
                &locations[&change.path],
            )?;
        } else if let Some(from) = &change.copied_from {
            use windows::Win32::Storage::FileSystem::{
                COPY_FILE_FAIL_IF_EXISTS, CopyFileTransactedW,
            };
            let (root, leaf) = resolve(from)?;
            let source = root.join(leaf);
            let _pin =
                lock_directory(source.parent().ok_or_else(conflict)?).map_err(|_| conflict())?;
            verify_transacted(
                tx,
                &source,
                change.after.as_ref().ok_or_else(conflict)?,
                budget,
            )?;
            // SAFETY: The source has just been verified in this transaction; destination is exclusive.
            unsafe {
                CopyFileTransactedW(
                    &HSTRING::from(source.as_os_str()),
                    &HSTRING::from(locations[&change.path].as_os_str()),
                    None,
                    None,
                    None,
                    COPY_FILE_FAIL_IF_EXISTS.0,
                    tx,
                )
            }
            .map_err(|e| windows_conflict("复制", e))?;
        } else if matches!(change.after, Some(Entry::File(_))) {
            use std::io::{Seek, Write};
            let existing = matches!(change.before, Some(Entry::File(_)));
            let mut file = transacted_file(tx, &locations[&change.path], existing, false).map_err(
                |mut error| {
                    if error.code == "ai.task_writeback_conflict" {
                        let expected = if existing {
                            "原文件可写"
                        } else {
                            "文件不存在"
                        };
                        error.message = format!(
                            "写回冲突 {}：预期{expected}，{}",
                            change.path, error.message
                        );
                    }
                    error
                },
            )?;
            if let Some(Entry::File(hash)) = &change.before {
                verify_bytes(&mut file, hash, budget).map_err(|mut error| {
                    if error.code == "ai.task_writeback_conflict" {
                        error.message = format!("写回冲突 {}：{}", change.path, error.message);
                    }
                    error
                })?;
            }
            file.rewind().map_err(|_| unavailable())?;
            file.write_all(&change.bytes).map_err(|_| unavailable())?;
            file.set_len(change.bytes.len() as u64)
                .map_err(|_| unavailable())?;
            #[cfg(test)]
            if let Some(trial) = &trial {
                trial.after_write(changes, &change.path);
            }
        }
    }
    for staging in staging_directories.values() {
        // SAFETY: The temporary directory belongs to this transaction and is now empty.
        unsafe { RemoveDirectoryTransactedW(&HSTRING::from(staging.as_os_str()), tx) }
            .map_err(|e| windows_conflict("收尾移动", e))?;
    }
    budget.check()?;
    // SAFETY: All temporary file handles have closed and the transaction is live.
    unsafe { CommitTransaction(tx) }.map_err(|_| unavailable())?;
    #[cfg(test)]
    if let Some(trial) = &trial {
        trial.committed(changes);
    }
    Ok(created)
}

fn conflict() -> crate::error::AppErrorDto {
    crate::error::AppErrorDto::new(
        "ai.task_writeback_conflict",
        "文件或目录的基线、目标位置或占用状态已变化，本批操作已停止",
    )
}
fn windows_conflict(operation: &str, error: windows::core::Error) -> crate::error::AppErrorDto {
    crate::error::AppErrorDto::new(
        "ai.task_writeback_conflict",
        format!(
            "{operation}未完成（Windows 错误 {}），本批事务已回滚",
            error.code().0 as u32 & 0xffff
        ),
    )
}
fn unavailable() -> crate::error::AppErrorDto {
    crate::error::AppErrorDto::new(
        "ai.task_writeback_unavailable",
        "目标卷不支持事务写入或文件不可写",
    )
}
fn transacted_file(
    tx: windows::Win32::Foundation::HANDLE,
    path: &Path,
    existing: bool,
    directory: bool,
) -> crate::error::AppResult<File> {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::{
            CREATE_NEW, CreateFileTransactedW, FILE_SHARE_DELETE, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
    };
    use windows::core::HSTRING;
    let (access, share, flags) = if directory {
        (
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )
    } else {
        (
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    // SAFETY: Path and transaction are live. The fresh handle is transferred exactly once.
    let raw = unsafe {
        CreateFileTransactedW(
            &HSTRING::from(path.as_os_str()),
            access,
            share,
            None,
            if existing { OPEN_EXISTING } else { CREATE_NEW },
            flags,
            None,
            tx,
            None,
            None,
        )
    }
    .map_err(|e| windows_conflict("打开事务文件", e))?;
    let file = unsafe { File::from_raw_handle(raw.0) };
    let meta = file.metadata().map_err(|_| unavailable())?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || meta.is_dir() != directory
        || (!directory && (!meta.is_file() || !single_link(&file).map_err(|_| unavailable())?))
    {
        return Err(conflict());
    }
    Ok(file)
}
fn verify_bytes(
    file: &mut File,
    expected: &str,
    budget: &WritebackBudget,
) -> crate::error::AppResult<()> {
    let actual = budget.digest(file)?;
    if actual != expected {
        return Err(crate::error::AppErrorDto::new(
            "ai.task_writeback_conflict",
            format!("预期摘要 {expected}，实际 {actual}"),
        ));
    }
    Ok(())
}
fn verify_transacted(
    tx: windows::Win32::Foundation::HANDLE,
    path: &Path,
    expected: &crate::modules::ai::task_writeback::Entry,
    budget: &WritebackBudget,
) -> crate::error::AppResult<()> {
    use crate::modules::ai::task_writeback::Entry;
    let mut file = transacted_file(tx, path, true, *expected == Entry::Directory)?;
    if let Entry::File(hash) = expected {
        verify_bytes(&mut file, hash, budget)?;
    }
    Ok(())
}
