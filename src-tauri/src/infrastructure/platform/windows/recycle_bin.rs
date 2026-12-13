use std::collections::{HashMap, HashSet};

use chrono::DateTime;
use sha2::{Digest, Sha256};
use trash::{TrashItem, TrashItemSize, os_limited};

use crate::contracts::{RecycleBinAction, RecycleBinItem};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::recycle_bin::stale;

fn item_key(item: &TrashItem) -> String {
    // Shell parsing names are host-only. Include the deletion identity so that
    // a later deletion at the same original path cannot reuse a UI selection.
    let mut hash = Sha256::new();
    for value in [
        item.id.as_os_str(),
        item.name.as_os_str(),
        item.original_parent.as_os_str(),
    ] {
        hash.update(value.as_encoded_bytes());
        hash.update([0]);
    }
    hash.update(item.time_deleted.to_le_bytes());
    format!("win:{:x}", hash.finalize())
}

fn snapshot() -> AppResult<Vec<TrashItem>> {
    let items = os_limited::list()
        .map_err(|_| AppErrorDto::new("file.recycle_read", "无法读取 Windows 回收站"))?;
    if items.len() > crate::modules::recycle_bin::MAX_ITEMS {
        return Err(AppErrorDto::new(
            "file.recycle_limit",
            "回收站项目过多，请先在系统回收站中整理",
        ));
    }
    Ok(items)
}

pub(crate) fn windows_items() -> AppResult<Vec<RecycleBinItem>> {
    Ok(snapshot()?
        .into_iter()
        .map(|item| {
            let size = os_limited::metadata(&item).ok().map(|info| info.size);
            RecycleBinItem {
                id: item_key(&item),
                name: item.name.to_string_lossy().into_owned(),
                original_location: item.original_parent.to_string_lossy().into_owned(),
                deleted_at: DateTime::from_timestamp(item.time_deleted, 0)
                    .map(|time| time.to_rfc3339()),
                size_bytes: match size {
                    Some(TrashItemSize::Bytes(bytes)) => i64::try_from(bytes).ok(),
                    _ => None,
                },
                is_directory: matches!(size, Some(TrashItemSize::Entries(_))),
            }
        })
        .collect())
}

pub(crate) fn change_windows(ids: &[String], action: RecycleBinAction) -> AppResult<()> {
    let mut current = snapshot()?
        .into_iter()
        .map(|item| (item_key(&item), item))
        .collect::<HashMap<_, _>>();
    let items = ids
        .iter()
        .map(|id| current.remove(id).ok_or_else(stale))
        .collect::<AppResult<Vec<_>>>()?;
    let mut destinations = HashSet::new();
    let result = match action {
        RecycleBinAction::Restore => {
            for item in &items {
                let target = item.original_path();
                if !destinations.insert(target.to_string_lossy().to_lowercase())
                    || target.try_exists().unwrap_or(true)
                {
                    return Err(AppErrorDto::new(
                        "file.conflict",
                        "原位置存在同名项目，或所选项目重名，请逐项还原",
                    ));
                }
                if !item.original_parent.is_dir() {
                    return Err(AppErrorDto::new(
                        "file.recycle_parent",
                        "原文件夹不存在，请先创建原文件夹",
                    ));
                }
            }
            os_limited::restore_all(items)
        }
        RecycleBinAction::Purge => os_limited::purge_all(items),
    };
    result.map_err(|_| {
        AppErrorDto::new(
            "file.recycle_failed",
            "系统未能完成回收站操作，请刷新后检查剩余项目",
        )
    })?;
    // IFileOperation can return success even after a skipped operation.
    let pending = ids.iter().collect::<HashSet<_>>();
    if snapshot()?
        .iter()
        .any(|item| pending.contains(&item_key(item)))
    {
        return Err(AppErrorDto::new(
            "file.recycle_incomplete",
            "部分项目未处理，请检查回收站后重试",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    #[ignore = "requires Windows Shell and an isolated fixture under the D drive build root"]
    fn file_manager_native_recycle_roundtrip() {
        let fixture = tempfile::tempdir_in(r"D:\DeveloperToolbox").unwrap();
        let root = fixture.path();
        let name = format!("测试-{}.txt", uuid::Uuid::new_v4());
        let path = root.join(&name);
        fs::write(&path, b"test").unwrap();
        trash::delete(&path).unwrap();
        let find_fixture = || {
            windows_items()
                .unwrap()
                .into_iter()
                .find(|row| Path::new(&row.original_location) == root && row.name == name)
        };
        let first = find_fixture().expect("fixture by name and original location");
        assert!(first.deleted_at.is_some());
        assert_eq!(first.size_bytes, Some(4));
        fs::write(&path, b"conflict").unwrap();
        assert_eq!(
            change_windows(std::slice::from_ref(&first.id), RecycleBinAction::Restore)
                .unwrap_err()
                .code,
            "file.conflict"
        );
        assert_eq!(fs::read(&path).unwrap(), b"conflict");
        fs::rename(&path, root.join("conflict.txt")).unwrap();
        change_windows(std::slice::from_ref(&first.id), RecycleBinAction::Restore).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"test");
        assert!(find_fixture().is_none());
        trash::delete(&path).unwrap();
        let second = find_fixture().unwrap();
        assert_ne!(first.id, second.id);
        assert!(change_windows(&[first.id], RecycleBinAction::Purge).is_err());
        change_windows(&[second.id], RecycleBinAction::Purge).unwrap();
        assert!(find_fixture().is_none());
        assert!(!path.exists());
    }
}
