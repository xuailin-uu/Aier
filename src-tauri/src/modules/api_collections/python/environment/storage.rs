use super::*;

pub(super) fn manifest(path: &Path, collection: &str) -> AppResult<Manifest> {
    let path = path.join(".toolbox-environment.json");
    let meta = std::fs::symlink_metadata(&path).map_err(|_| {
        error(
            "python_environment_corrupt",
            "环境记录不可用，请清理后重新创建",
        )
    })?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 8192 {
        return Err(error(
            "python_environment_corrupt",
            "环境记录格式或大小无效，请清理后重新创建",
        ));
    }
    #[cfg(windows)]
    crate::infrastructure::platform::windows::collection_files::validate_local(&path)
        .map_err(|_| error("python_environment_corrupt", "环境记录必须为普通本地文件"))?;
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| error("python_environment_corrupt", "环境记录读取失败"))?
        .take(8193)
        .read_to_end(&mut bytes)
        .map_err(|_| error("python_environment_corrupt", "环境记录读取失败"))?;
    if bytes.len() > 8192 {
        return Err(error("python_environment_corrupt", "环境记录大小无效"));
    }
    let data: Manifest = serde_json::from_slice(&bytes)
        .map_err(|_| error("python_environment_corrupt", "环境记录版本或字段无效"))?;
    if data.version != 1
        || data.runtime != 1
        || data.collection_id != collection
        || data.python_identity.len() > 512
        || data.python_version.len() > 64
        || data.uv_version.len() > 256
        || data.revision == 0
        || !data.python_path.is_absolute()
    {
        return Err(error(
            "python_environment_corrupt",
            "环境记录未通过校验，请清理后重新创建",
        ));
    }
    Ok(data)
}
pub(super) fn read_environment(
    root: &Path,
    collection: &str,
) -> AppResult<Option<(Manifest, u64)>> {
    validate_id(collection)?;
    if !entry_exists(root)
        .map_err(|_| error("python_directory_unavailable", "无法检查 Python 环境目录"))?
    {
        return Ok(None);
    }
    check_directory(root)?;
    let path = root.join(environment_name(collection));
    if !entry_exists(&path)
        .map_err(|_| error("python_directory_unavailable", "无法检查集合环境"))?
    {
        return Ok(None);
    }
    check_directory(&path)?;
    let manifest = manifest(&path, collection)?;
    #[cfg(windows)]
    if super::discovery::pin(&manifest.python_path)?.1 != manifest.python_identity {
        return Err(error(
            "python_executable_changed",
            "环境的基础 Python 已改变，请重建环境",
        ));
    }
    #[cfg(windows)]
    super::discovery::pin(&process::executable(&path)).map_err(|_| {
        error(
            "python_environment_corrupt",
            "虚拟环境缺少普通本地解释器，请重建环境",
        )
    })?;
    #[cfg(not(windows))]
    if !process::executable(&path).is_file() {
        return Err(error(
            "python_environment_corrupt",
            "虚拟环境缺少解释器，请重建环境",
        ));
    }
    Ok(Some((
        manifest,
        directory_bytes(&path, MAX_ENVIRONMENT_BYTES)?,
    )))
}
#[cfg(any(windows, test))]
pub(super) fn write_manifest(path: &Path, manifest: &Manifest) -> AppResult<()> {
    use std::io::Write;
    let data = serde_json::to_vec(manifest)
        .map_err(|_| error("python_manifest_failed", "无法编码环境记录"))?;
    if data.len() > 8192 {
        return Err(error("python_manifest_failed", "环境记录超出上限"));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(path)
        .map_err(|_| error("python_directory_unwritable", "环境目录不可写"))?;
    temporary
        .write_all(&data)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|_| error("python_manifest_failed", "环境记录写入失败"))?;
    temporary
        .persist(path.join(".toolbox-environment.json"))
        .map_err(|_| error("python_manifest_failed", "无法原子保存环境记录"))?;
    Ok(())
}
pub(super) fn directory_bytes(path: &Path, limit: u64) -> AppResult<u64> {
    check_directory(path)?;
    let mut queue = vec![path.to_owned()];
    let mut count = 0;
    let mut bytes = 0u64;
    let mut path_bytes = 0usize;
    while let Some(path) = queue.pop() {
        for entry in std::fs::read_dir(path)
            .map_err(|_| error("python_directory_unavailable", "无法读取环境目录"))?
        {
            count += 1;
            if count > 16_384 {
                return Err(error(
                    "python_directory_limit",
                    "环境文件数量超过上限，请清理环境",
                ));
            }
            let entry =
                entry.map_err(|_| error("python_directory_unavailable", "环境文件信息不可用"))?;
            let meta = std::fs::symlink_metadata(entry.path())
                .map_err(|_| error("python_directory_unavailable", "无法读取环境文件信息"))?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(error("python_directory_scope", "环境目录不能包含重解析点"));
                }
            }
            if meta.file_type().is_symlink() {
                return Err(error("python_directory_scope", "环境目录不能包含符号链接"));
            }
            if meta.is_dir() {
                path_bytes =
                    path_bytes.saturating_add(entry.path().as_os_str().len().saturating_mul(2));
                if path_bytes > 1024 * 1024 {
                    return Err(error("python_directory_limit", "环境目录路径超过预算"));
                }
                queue.push(entry.path());
            } else if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
            }
            if bytes > limit {
                return Err(error(
                    "python_environment_size",
                    "环境超过空间预算，请清理环境",
                ));
            }
        }
    }
    Ok(bytes)
}
#[cfg(any(windows, test))]
pub(super) fn runtime_usage(root: &Path) -> AppResult<(usize, u64)> {
    check_directory(root)?;
    let mut count = 0;
    let mut bytes = 0u64;
    for entry in std::fs::read_dir(root)
        .map_err(|_| error("python_directory_unavailable", "无法读取 Python 环境目录"))?
        .take(129)
    {
        let entry = entry.map_err(|_| error("python_directory_unavailable", "无法读取环境信息"))?;
        if entry.file_name() == ".runtime.lock" {
            continue;
        }
        count += 1;
        if count > MAX_ENVIRONMENTS {
            return Err(error(
                "python_environment_limit",
                "环境目录数量超过预算，请清理不使用的环境",
            ));
        }
        bytes = bytes.saturating_add(directory_bytes(&entry.path(), MAX_ENVIRONMENT_BYTES)?);
        if bytes > MAX_RUNTIME_BYTES {
            return Err(error(
                "python_environment_limit",
                "环境目录超过 512 MiB 预算",
            ));
        }
    }
    Ok((count, bytes))
}
pub(super) fn remove_owned_tree(path: &Path) -> AppResult<()> {
    // Delete reparse entries themselves, never their targets. Collect a bounded
    // postorder first so malformed trees fail before any deletion occurs.
    let mut pending = vec![path.to_owned()];
    let mut entries = Vec::new();
    let mut path_bytes = 0usize;
    while let Some(path) = pending.pop() {
        path_bytes = path_bytes.saturating_add(path.as_os_str().len().saturating_mul(2));
        if entries.len() >= 16_384 || path_bytes > 1024 * 1024 {
            return Err(error(
                "python_directory_limit",
                "环境目录项目过多，无法在预算内清理",
            ));
        }
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|_| error("python_cleanup_failed", "无法读取待清理环境"))?;
        let reparse = meta.file_type().is_symlink();
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            reparse || meta.file_attributes() & 0x400 != 0
        };
        let directory = meta.is_dir();
        if directory && !reparse {
            for entry in std::fs::read_dir(&path)
                .map_err(|_| error("python_cleanup_failed", "无法读取待清理目录"))?
            {
                if pending.len() + entries.len() >= 16_384 {
                    return Err(error(
                        "python_directory_limit",
                        "环境项目过多，无法在预算内清理",
                    ));
                }
                pending.push(
                    entry
                        .map_err(|_| error("python_cleanup_failed", "无法读取待清理项目"))?
                        .path(),
                );
            }
        }
        entries.push((path, directory));
    }
    for (path, directory) in entries.into_iter().rev() {
        let result = if directory {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        };
        result.map_err(|_| {
            error(
                "python_cleanup_failed",
                "环境文件被占用或无法清理，请关闭占用程序后重试",
            )
        })?;
    }
    Ok(())
}
pub(super) fn remove_environment(root: &Path, collection: &str) -> AppResult<()> {
    validate_id(collection)?;
    if !entry_exists(root).map_err(|_| error("python_directory_unavailable", "无法检查环境目录"))?
    {
        return Ok(());
    }
    check_directory(root)?;
    let path = root.join(environment_name(collection));
    if entry_exists(&path).map_err(|_| error("python_directory_unavailable", "无法检查集合环境"))?
    {
        remove_owned_tree(&path)?;
    }
    Ok(())
}

pub(super) fn prepare_root(root: &Path) -> AppResult<()> {
    check_directory(
        root.parent()
            .ok_or_else(|| error("python_directory_scope", "Python 环境目录无效"))?,
    )?;
    if !entry_exists(root)? {
        std::fs::create_dir(root).map_err(|_| {
            error(
                "python_directory_unwritable",
                "Python 环境目录不可写，请检查应用数据目录权限",
            )
        })?;
    }
    check_directory(root)?;
    Ok(())
}
pub(super) fn check_directory(path: &Path) -> AppResult<()> {
    #[cfg(windows)]
    crate::infrastructure::platform::windows::collection_files::validate_local(path)
        .map_err(|_| error("python_directory_scope", "Python 环境仅允许普通本地目录"))?;
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| error("python_directory_unavailable", "Python 环境目录不可用"))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(error(
                "python_directory_scope",
                "Python 环境目录不能为重解析点",
            ));
        }
    }
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(error(
            "python_directory_scope",
            "Python 环境目录必须为应用拥有的普通目录",
        ));
    }
    Ok(())
}

pub(super) fn runtime_lease(root: &Path) -> AppResult<std::fs::File> {
    prepare_root(root)?;
    let lock_path = root.join(".runtime.lock");
    if entry_exists(&lock_path)? {
        #[cfg(windows)]
        crate::infrastructure::platform::windows::collection_files::validate_local(&lock_path)
            .map_err(|_| error("python_directory_scope", "环境锁文件不能为重解析点"))?;
        if std::fs::symlink_metadata(&lock_path)
            .map_err(|_| error("python_directory_scope", "无法读取环境锁"))?
            .file_type()
            .is_symlink()
        {
            return Err(error("python_directory_scope", "环境锁不能为符号链接"));
        }
    }
    let lease = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .map_err(|_| error("python_directory_unwritable", "无法锁定环境目录"))?;
    lease.try_lock().map_err(|_| {
        error(
            "python_runtime_owned",
            "Python 环境正由另一个应用实例使用，请稍后重试",
        )
    })?;
    for entry in std::fs::read_dir(root)
        .map_err(|_| error("python_directory_unavailable", "无法检查中断的环境任务"))?
        .take(129)
    {
        let entry =
            entry.map_err(|_| error("python_directory_unavailable", "环境目录项目不可用"))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(suffix) = name
            .strip_prefix(".creating-")
            .or_else(|| name.strip_prefix(".retired-"))
            .or_else(|| name.strip_prefix(".removed-"))
            && suffix.len() == 73
            && suffix.as_bytes()[36] == b'-'
            && validate_id(&suffix[..36]).is_ok()
            && validate_id(&suffix[37..]).is_ok()
        {
            let final_path = root.join(environment_name(&suffix[..36]));
            if name.starts_with(".retired-")
                && !entry_exists(&final_path)
                    .map_err(|_| error("python_recovery_pending", "无法检查原环境"))?
            {
                std::fs::rename(entry.path(), final_path)
                    .map_err(|_| error("python_recovery_pending", "无法恢复上次中断的环境"))?;
            } else {
                remove_owned_tree(&entry.path())?;
            }
        }
    }
    Ok(lease)
}

pub(super) fn environment_name(collection: &str) -> String {
    use sha2::{Digest, Sha256};
    // SQLite IDs are case sensitive, Windows filenames are not. Hash the exact
    // ID so differently cased UUIDs cannot share a virtual environment.
    format!("{:x}", Sha256::digest(collection.as_bytes()))
}
pub(super) fn entry_exists(path: &Path) -> AppResult<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(error(
            "python_directory_unavailable",
            "无法读取 Python 环境目录项目",
        )),
    }
}
