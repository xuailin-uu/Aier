use std::path::PathBuf;

use parking_lot::Mutex;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio_util::sync::CancellationToken;

use crate::{app::AppState, error::AppErrorDto, tasks::TaskState};

#[derive(Default)]
pub(crate) struct RecoveryCopies {
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl RecoveryCopies {
    pub(crate) fn start<R: Runtime>(&self, app: &AppHandle<R>) {
        let mut worker = self.worker.lock();
        if worker
            .as_ref()
            .is_some_and(|task| !task.inner().is_finished())
        {
            return;
        }
        let Some(profile) = crate::application_data_dir(app).ok() else {
            return;
        };
        let stage = app.state::<AppState>();
        let registry = stage.tasks.clone();
        let task = registry.register("main", "recovery_copy");
        let slots = stage.blocking_slots.clone();
        let handle = app.clone();
        *worker = Some(tauri::async_runtime::spawn(async move {
            registry.set_state(&task.id, TaskState::Running);
            let result = async {
                let Some(source) = choose_folder(&handle, "选择需要恢复的备份文件夹", Some(profile.join("database-recovery")), &task.cancellation).await else {
                    return Ok(None);
                };
                let Some(destination) = choose_folder(&handle, "选择恢复副本的保存位置", None, &task.cancellation).await else {
                    return Ok(None);
                };
                let _permit = tokio::select! {
                    _ = task.cancellation.cancelled() => return Ok(None),
                    permit = slots.acquire_owned() => permit.map_err(|_| {
                        AppErrorDto::new("storage.recovery_worker_closed", "工具箱正在退出，请重新打开后再创建恢复副本")
                    })?,
                };
                crate::infrastructure::database::materialize_recovery_copy(profile, source, destination, task.cancellation.clone()).await.map(Some)
            }.await;
            registry.set_state(
                &task.id,
                match &result {
                    Ok(Some(_)) => TaskState::Completed,
                    Ok(None) => TaskState::Cancelled,
                    Err(_) if task.cancellation.is_cancelled() => TaskState::Cancelled,
                    Err(_) => TaskState::Failed,
                },
            );
            registry.remove(&task.id);
            if task.cancellation.is_cancelled() {
                return;
            }
            match result {
                Ok(Some(path)) => {
                    handle.dialog()
                        .message("数据库及随附文件已校验并写入选定位置。副本中的受保护配置继续使用原 Windows 用户的保护信息。")
                        .title("恢复副本已创建")
                        .buttons(MessageDialogButtons::OkCancelCustom("打开副本目录".into(), "关闭".into()))
                        .show(move |open| {
                            if open && crate::infrastructure::cloud_document_files::ensure_safe_path(&path).is_ok() && path.is_dir() {
                                let _ = crate::infrastructure::platform::windows::file_shell::open_reply_file(&path, false);
                            }
                        });
                }
                Err(error) => {
                    tracing::warn!(target: "app::storage", operation_id = %task.id, code = %error.code, "recovery copy failed");
                    handle
                        .dialog()
                        .message(format!("{}\n\n错误码 {}", error.message, error.code))
                        .title("恢复副本未创建")
                        .kind(MessageDialogKind::Warning)
                        .show(|_| {});
                }
                Ok(None) => {}
            }
        }));
    }

    pub(crate) async fn wait_for_shutdown(&self) {
        let worker = self.worker.lock().take();
        if let Some(worker) = worker {
            let _ = worker.await;
        }
    }
}

async fn choose_folder<R: Runtime>(
    app: &AppHandle<R>,
    title: &str,
    directory: Option<PathBuf>,
    cancellation: &CancellationToken,
) -> Option<PathBuf> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(directory) = directory.filter(|path| path.is_dir()) {
        dialog = dialog.set_directory(directory);
    }
    dialog.pick_folder(move |path| {
        let _ = sender.send(path);
    });
    tokio::select! {
        _ = cancellation.cancelled() => None,
        selected = receiver => match selected.ok().flatten() {
            Some(tauri_plugin_dialog::FilePath::Path(path)) => Some(path),
            _ => None,
        },
    }
}
