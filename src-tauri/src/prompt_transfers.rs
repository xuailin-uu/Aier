use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, FilePath, MessageDialogButtons, MessageDialogKind};
use tokio_util::sync::CancellationToken;

use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    infrastructure::{
        cloud_document_files::ensure_safe_path, prompt_repository::portable::PortableLibrary,
    },
    tasks::TaskState,
};

#[derive(Default)]
pub(crate) struct PromptTransfers {
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Export,
    Import,
}

impl PromptTransfers {
    pub(crate) fn start<R: Runtime>(&self, app: &AppHandle<R>, direction: Direction) {
        let mut worker = self.worker.lock();
        if worker
            .as_ref()
            .is_some_and(|task| !task.inner().is_finished())
        {
            return;
        }
        let state = app.state::<AppState>();
        let registry = state.tasks.clone();
        let task = registry.register("main", "prompt_transfer");
        let handle = app.clone();
        *worker = Some(tauri::async_runtime::spawn(async move {
            registry.set_state(&task.id, TaskState::Running);
            let result = transfer(&handle, direction, &task.cancellation, &task.id).await;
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
                Ok(Some(message)) => {
                    tracing::info!(target: "app::storage", operation_id = %task.id, "prompt transfer complete");
                    handle
                        .dialog()
                        .message(message)
                        .title("提示词数据包")
                        .show(|_| {});
                }
                Err(error) => {
                    tracing::warn!(target: "app::storage", operation_id = %task.id, code = %error.code, "prompt transfer failed");
                    handle
                        .dialog()
                        .message(format!("{}\n\n错误码 {}", error.message, error.code))
                        .title("提示词传输未完成")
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

async fn transfer<R: Runtime>(
    app: &AppHandle<R>,
    direction: Direction,
    cancel: &CancellationToken,
    id: &str,
) -> AppResult<Option<String>> {
    let Some(path) = choose_file(app, direction, cancel).await else {
        return Ok(None);
    };
    let profile = crate::application_data_dir(app).map_err(|_| transfer_failed())?;
    let state = app.state::<AppState>();
    let repository = state.prompts.portable_repository();
    let permit = tokio::select! {
        _ = cancel.cancelled() => return Ok(None),
        ready = state.blocking_slots.clone().acquire_owned() => ready.map_err(|_| transfer_failed())?,
    };
    match direction {
        Direction::Export => {
            let source = repository.portable_library().await?;
            let flag = cancel.clone();
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                validate_export_path(&path, &profile)?;
                if flag.is_cancelled() {
                    return Err(transfer_failed());
                }
                source.write(&path)
            })
            .await
            .map_err(|_| transfer_failed())??;
            Ok(Some(
                "提示词正文、分类和标签已写入选择的 JSON 文件。".into(),
            ))
        }
        Direction::Import => {
            let source = Arc::new(
                tokio::task::spawn_blocking(move || PortableLibrary::read(&path))
                    .await
                    .map_err(|_| transfer_failed())??,
            );
            let preview = repository.preview_portable(source.clone()).await?;
            drop(permit);
            if preview.new_prompts + preview.new_categories + preview.new_tags == 0 {
                return Ok(Some(format!(
                    "此数据包没有新增内容。已识别 {} 条重复提示词。",
                    preview.duplicate_prompts
                )));
            }
            let message = format!(
                "新增 {} 条提示词、{} 个分类和 {} 个标签。跳过 {} 条完全重复的提示词。其中 {} 条与现有提示词同名，将分别保留。继续后会先备份本地数据库。",
                preview.new_prompts,
                preview.new_categories,
                preview.new_tags,
                preview.duplicate_prompts,
                preview.title_conflicts,
            );
            if !approve(app, message, cancel).await {
                return Ok(None);
            }
            let _permit = tokio::select! {
                _ = cancel.cancelled() => return Ok(None),
                ready = state.blocking_slots.clone().acquire_owned() => ready.map_err(|_| transfer_failed())?,
            };
            state
                .persistence
                .create_prompt_import_backup(
                    &profile.join("tools-desktop.sqlite3"),
                    uuid::Uuid::parse_str(id).map_err(|_| transfer_failed())?,
                )
                .await?;
            repository.apply_portable(source, &preview, cancel).await?;
            if app.emit_to("main", "prompt-library-imported", ()).is_err() {
                tracing::warn!(target: "app::storage", operation_id = id, "could not publish prompt library refresh notification");
            }
            Ok(Some(format!(
                "已导入 {} 条提示词和对应的分类、标签。",
                preview.new_prompts
            )))
        }
    }
}

fn validate_export_path(path: &Path, profile: &Path) -> AppResult<()> {
    ensure_safe_path(path).map_err(|_| transfer_failed())?;
    let parent = path.parent().ok_or_else(transfer_failed)?;
    let parent = std::fs::canonicalize(parent).map_err(|_| transfer_failed())?;
    let profile = std::fs::canonicalize(profile).map_err(|_| transfer_failed())?;
    if parent.starts_with(profile) {
        return Err(AppErrorDto::new(
            "prompt.export_location_invalid",
            "请选择应用数据目录以外的保存位置",
        ));
    }
    Ok(())
}

async fn choose_file<R: Runtime>(
    app: &AppHandle<R>,
    direction: Direction,
    cancel: &CancellationToken,
) -> Option<PathBuf> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let callback = move |path| {
        let _ = send.send(path);
    };
    let dialog = app
        .dialog()
        .file()
        .add_filter("工具箱提示词数据包", &["json"]);
    match direction {
        Direction::Export => dialog
            .set_title("导出提示词正文、分类与标签")
            .set_file_name("DeveloperToolbox-Prompts.json")
            .save_file(callback),
        Direction::Import => dialog.set_title("选择提示词数据包").pick_file(callback),
    }
    tokio::select! {
        _ = cancel.cancelled() => None,
        result = receive => match result.ok().flatten() { Some(FilePath::Path(path)) => Some(path), _ => None },
    }
}

async fn approve<R: Runtime>(
    app: &AppHandle<R>,
    message: String,
    cancel: &CancellationToken,
) -> bool {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(message)
        .title("预览提示词导入")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "备份并导入".into(),
            "取消".into(),
        ))
        .show(move |approved| {
            let _ = send.send(approved);
        });
    tokio::select! {
        biased;
        _ = cancel.cancelled() => false,
        result = receive => result.unwrap_or(false),
    }
}

fn transfer_failed() -> AppErrorDto {
    AppErrorDto::new("prompt.transfer_failed", "提示词数据包操作未能完成")
}
