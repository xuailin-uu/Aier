//! Scoped local file handles. Callers hold one of the application's four blocking slots.
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_FLAG_SEQUENTIAL_SCAN, FILE_NAME_NORMALIZED, FILE_SHARE_READ, GetDriveTypeW,
            GetFileInformationByHandle, GetFinalPathNameByHandleW,
        },
    },
    core::PCWSTR,
};

use crate::{
    error::AppResult,
    modules::api_collections::{
        body::{CollectionBodyFile, MAX_UPLOAD_BYTES, StoredBodyFile},
        domain::error,
    },
};

fn io_error(cause: std::io::Error) -> crate::error::AppErrorDto {
    match cause.kind() {
        std::io::ErrorKind::NotFound => error("file_not_found", "所选文件已删除或移动，请重新选择"),
        std::io::ErrorKind::PermissionDenied => error(
            "file_permission_denied",
            "无法读取所选文件，请检查权限或是否被其他程序占用",
        ),
        _ => error("file_read_failed", "无法读取所选文件，请重新选择后重试"),
    }
}
fn scope_error() -> crate::error::AppErrorDto {
    error(
        "file_scope",
        "请选择普通本地文件；网络路径、设备路径和重解析点不可用于上传",
    )
}

pub(super) fn validate_local_syntax(path: &Path) -> AppResult<&Path> {
    let path = dunce::simplified(path);
    if !path.is_absolute() || path.as_os_str().len() > 32768 {
        return Err(scope_error());
    }
    let disk = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(disk) | Prefix::VerbatimDisk(disk) => disk,
            _ => return Err(scope_error()),
        },
        _ => return Err(scope_error()),
    };
    let root = [u16::from(disk), b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a terminated UTF-16 drive root; GetDriveType does not retain it.
    if !matches!(
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) },
        2 | 3 | 5 | 6
    ) {
        return Err(scope_error());
    }
    if path.components().count() > 128 {
        return Err(error("file_scope", "文件路径层级超过 128 层上限"));
    }
    for component in path.components() {
        if matches!(component, Component::ParentDir | Component::CurDir) {
            return Err(scope_error());
        }
        if let Component::Normal(name) = component {
            if name.to_string_lossy().contains([':', '\0']) {
                return Err(scope_error());
            }
        }
    }
    Ok(path)
}

pub(crate) fn validate_local(path: &Path) -> AppResult<PathBuf> {
    let path = validate_local_syntax(path)?;
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, Component::Normal(_)) {
            let metadata = std::fs::symlink_metadata(&current).map_err(io_error)?;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err(scope_error());
            }
        }
    }
    Ok(path.to_owned())
}

fn opened(path: &Path) -> AppResult<(File, PathBuf, String, u32)> {
    opened_with_limit(path, MAX_UPLOAD_BYTES)
}
/// Runtime executables share identity/reparse checks, with a separate metadata
/// size ceiling; this never widens the 64 MiB HTTP upload allowance.
pub(crate) fn open_program(path: &Path) -> AppResult<(File, PathBuf, String)> {
    let (file, path, identity, _) = opened_with_limit(path, 256 * 1024 * 1024)?;
    Ok((file, path, identity))
}
fn opened_with_limit(path: &Path, maximum: u64) -> AppResult<(File, PathBuf, String, u32)> {
    let selected = validate_local(path)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_SEQUENTIAL_SCAN.0)
        .open(&selected)
        .map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(scope_error());
    }
    if metadata.len() > maximum {
        return Err(if maximum == MAX_UPLOAD_BYTES {
            error("file_limit", "文件请求体不能超过 64 MiB")
        } else {
            error(
                "python_executable_limit",
                "解释器或 uv 文件超过 256 MiB 上限",
            )
        });
    }
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut name = vec![0u16; 32768];
    // SAFETY: file owns a live handle throughout both calls, info and name are
    // writable buffers with their declared sizes, and neither API retains them.
    let length = unsafe {
        GetFileInformationByHandle(handle, &mut info)
            .map_err(|_| error("file_read_failed", "无法核对所选文件身份"))?;
        GetFinalPathNameByHandleW(handle, &mut name, FILE_NAME_NORMALIZED)
    } as usize;
    if length == 0 || length >= name.len() {
        return Err(scope_error());
    }
    let actual = PathBuf::from(std::ffi::OsString::from_wide(&name[..length]));
    let actual = dunce::simplified(&actual).to_owned();
    // Handle-derived paths detect an ancestor junction swapped after preflight.
    // Shell selection supplies a full path; aliases must be selected again using
    // their resolved local path rather than silently widening the grant.
    if !selected
        .to_string_lossy()
        .eq_ignore_ascii_case(&actual.to_string_lossy())
    {
        return Err(scope_error());
    }
    validate_local(&actual)?;
    let identity = format!(
        "{:08x}:{:08x}{:08x}:{:08x}{:08x}:{}",
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftLastWriteTime.dwHighDateTime,
        info.ftLastWriteTime.dwLowDateTime,
        metadata.len()
    );
    Ok((file, actual, identity, metadata.len() as u32))
}

pub(crate) fn inspect_selected(path: &Path) -> AppResult<StoredBodyFile> {
    let (_handle, path, identity, size) = opened(path)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| {
            !name.is_empty() && name.len() <= 1024 && !name.chars().any(char::is_control)
        })
        .ok_or_else(|| error("invalid_file", "文件名无法用于请求，请选择其他文件"))?
        .to_owned();
    Ok(StoredBodyFile {
        selection: CollectionBodyFile {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            size,
        },
        path,
        identity,
    })
}

pub(crate) fn open_selected(selection: &StoredBodyFile) -> AppResult<File> {
    let (file, _, identity, size) = opened(&selection.path)?;
    if selection.identity != identity || selection.selection.size != size {
        return Err(error(
            "file_changed",
            "文件在选择后已发生变化，请重新选择文件",
        ));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_local_scope_rejects_network_devices_relative_paths_and_ads() {
        for path in [
            r"\\server\share\file.bin",
            r"\\.\NUL",
            r"C:\file.bin:stream",
            r"relative\file.bin",
            r"\\?\UNC\server\share\file.bin",
        ] {
            assert!(validate_local(Path::new(path)).is_err(), "{path}");
        }
    }
    #[test]
    fn windows_file_identity_read_sharing_and_size_are_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upload.bin");
        std::fs::write(&path, [0, 255, 1]).unwrap();
        let selected = inspect_selected(&path).unwrap();
        let read = open_selected(&selected).unwrap();
        assert!(OpenOptions::new().write(true).open(&path).is_err());
        drop(read);
        std::fs::write(&path, b"changed").unwrap();
        assert_eq!(
            open_selected(&selected).unwrap_err().code,
            "collection.file_changed"
        );
        let held = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(inspect_selected(&path).is_err());
        drop(held);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            open_selected(&selected).unwrap_err().code,
            "collection.file_not_found"
        );
        let file = File::create(&path).unwrap();
        file.set_len(MAX_UPLOAD_BYTES + 1).unwrap();
        drop(file);
        assert_eq!(
            inspect_selected(&path).unwrap_err().code,
            "collection.file_limit"
        );
    }
}
