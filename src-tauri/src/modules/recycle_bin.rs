use crate::infrastructure::database::Persistence;
use crate::modules::file_browser::FileBrowserService;
use crate::tasks::{TaskRegistry, TaskState};
use std::sync::Arc;
use tokio::sync::Semaphore;

use std::collections::HashSet;
use std::path::Path;

use crate::contracts::{
    ChangeRecycleBinRequest, FileProviderKind, RecycleBinAction, RecycleBinItem,
};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::file_browser::FileRecoveryRecord;

pub(crate) const MAX_ITEMS: usize = 50_000;

pub(crate) fn stale() -> AppErrorDto {
    AppErrorDto::new("file.recycle_changed", "回收站内容已变化，请刷新后重新选择")
}

pub(crate) fn validate(request: &ChangeRecycleBinRequest) -> AppResult<()> {
    if request.ids.is_empty()
        || request.ids.len() > MAX_ITEMS
        || request.ids.iter().collect::<HashSet<_>>().len() != request.ids.len()
        || request.ids.iter().any(|id| !valid_id(id))
    {
        return Err(AppErrorDto::new("file.recycle_selection", "回收站选择无效"));
    }
    if !request.confirmed && (request.action == RecycleBinAction::Purge || request.ids.len() > 1) {
        return Err(AppErrorDto::new(
            "file.recycle_confirmation",
            "请先确认回收站操作",
        ));
    }
    Ok(())
}

pub(crate) fn valid_id(id: &str) -> bool {
    if let Some(token) = id.strip_prefix("win:") {
        return token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit());
    }
    uuid::Uuid::try_parse(id).is_ok()
}

pub(crate) fn list(records: Vec<FileRecoveryRecord>) -> AppResult<Vec<RecycleBinItem>> {
    let mut result = windows_items()?;
    if result.len() + records.len() > MAX_ITEMS {
        return Err(AppErrorDto::new(
            "file.recycle_limit",
            "回收站项目过多，请先在系统回收站中整理",
        ));
    }
    // Reading protected WSL records must not boot a stopped distribution.
    for record in records {
        if record.provider != FileProviderKind::Wsl {
            continue;
        }
        result.push(RecycleBinItem {
            id: record.id,
            name: record
                .original
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            original_location: record
                .original
                .parent()
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .into_owned(),
            deleted_at: Some(record.created_at),
            size_bytes: record.size_bytes,
            is_directory: record.is_directory,
        });
    }
    Ok(result)
}

#[cfg(not(windows))]
fn windows_items() -> AppResult<Vec<RecycleBinItem>> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub(crate) fn change_windows(_: &[String], _: RecycleBinAction) -> AppResult<()> {
    Err(stale())
}

#[cfg(windows)]
pub(crate) use crate::infrastructure::platform::windows::recycle_bin::change_windows;
#[cfg(windows)]
use crate::infrastructure::platform::windows::recycle_bin::windows_items;

static MUTATION: Semaphore = Semaphore::const_new(1);

pub(crate) async fn change(
    request: ChangeRecycleBinRequest,
    files: FileBrowserService,
    db: Persistence,
    slots: Arc<Semaphore>,
    tasks: TaskRegistry,
) -> AppResult<()> {
    validate(&request)?;
    let _lock = MUTATION
        .try_acquire()
        .map_err(|_| AppErrorDto::new("file.recycle_busy", "回收站操作正在进行中"))?;
    let task = tasks.register("file-manager", "recycle-bin");
    tasks.set_state(&task.id, TaskState::Running);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let result = async {
        let (windows, wsl): (Vec<_>, Vec<_>) = request
            .ids
            .into_iter()
            .partition(|id| id.starts_with("win:"));
        let mut records = Vec::new();
        for id in wsl {
            if task.cancellation.is_cancelled() || std::time::Instant::now() > deadline {
                return Err(AppErrorDto::new(
                    "file.recycle_interrupted",
                    "回收站操作已中断",
                ));
            }
            let record = if let Some(record) = files.recovery_record(&id) {
                record
            } else {
                db.load_file_recovery(&id).await?.ok_or_else(stale)?
            };
            records.push(record);
        }
        let action = request.action;
        let cancel = task.cancellation.clone();
        let permit = slots
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
        let (completed, outcome) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let check = || {
                if cancel.is_cancelled() || std::time::Instant::now() > deadline {
                    Err(AppErrorDto::new(
                        "file.recycle_interrupted",
                        "操作已中断，请检查剩余项目",
                    ))
                } else {
                    Ok(())
                }
            };
            let mut completed = Vec::new();
            let outcome = (|| {
                check()?;
                if !windows.is_empty() {
                    change_windows(&windows, action)?;
                }
                for record in records {
                    check()?;
                    let id = record.id.clone();
                    files.change_wsl_recovery(record, action == RecycleBinAction::Restore)?;
                    completed.push(id);
                }
                Ok(())
            })();
            (completed, outcome)
        })
        .await
        .map_err(|_| AppErrorDto::new("file.worker_failed", "回收站操作未完成"))?;
        if db.is_available() {
            for id in completed {
                db.delete_file_recovery(&id).await?;
            }
        }
        outcome
    }
    .await;
    tasks.set_state(
        &task.id,
        if result.is_ok() {
            TaskState::Completed
        } else {
            TaskState::Failed
        },
    );
    tasks.remove(&task.id);
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_paths_unknown_ids_and_duplicate_selection() {
        let id = uuid::Uuid::new_v4().to_string();
        for ids in [
            vec![],
            vec![r"C:\temp\file".into()],
            vec!["win:bad".into()],
            vec![id.clone(), id.clone()],
        ] {
            assert!(
                validate(&ChangeRecycleBinRequest {
                    ids,
                    action: RecycleBinAction::Purge,
                    confirmed: true
                })
                .is_err()
            );
        }
    }
    #[test]
    fn require_confirmation_for_purge_and_batch_actions() {
        let mut request = ChangeRecycleBinRequest {
            ids: vec![format!("win:{}", "0".repeat(64))],
            action: RecycleBinAction::Restore,
            confirmed: false,
        };
        assert!(validate(&request).is_ok());
        request.action = RecycleBinAction::Purge;
        assert!(validate(&request).is_err());
        request.ids.push(uuid::Uuid::new_v4().to_string());
        request.action = RecycleBinAction::Restore;
        assert!(validate(&request).is_err());
        request.confirmed = true;
        assert!(validate(&request).is_ok());
    }
}
