use std::path::PathBuf;

use parking_lot::Mutex;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{
    DialogExt, FilePath, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    app::AppState,
    error::AppErrorDto,
    infrastructure::{
        cloud_document_files::ensure_safe_path, database::archive_restore,
        desktop_profile::DesktopProfile, platform::windows::file_shell::open_reply_file,
    },
    tasks::TaskState,
};

#[derive(Default)]
pub(crate) struct RestoreTasks {
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl RestoreTasks {
    pub(crate) fn start<R: Runtime>(&self, app: &AppHandle<R>) {
        let mut worker = self.worker.lock();
        if worker
            .as_ref()
            .is_some_and(|worker| !worker.inner().is_finished())
        {
            return;
        }
        let app = app.clone();
        let lifecycle = app
            .try_state::<AppState>()
            .map(|state| (state.tasks.clone(), state.blocking_slots.clone()));
        let online = lifecycle.as_ref().map(|(registry, slots)| {
            (
                registry.clone(),
                registry.register("main", "restore-profile-preflight"),
                slots.clone(),
            )
        });
        let cancellation = online
            .as_ref()
            .map(|(_, registration, _)| registration.cancellation.clone())
            .unwrap_or_default();
        *worker = Some(tauri::async_runtime::spawn(async move {
            if let Some((registry, task, _)) = &online {
                registry.set_state(&task.id, TaskState::Running);
            }
            let result = async {
                let profile = crate::application_data_dir(&app)
                    .map_err(|_| AppErrorDto::new("storage.profile_path", "本地档案目录不可用"))?;
                let Some(source) = choose_folder(&app, profile.join("database-recovery"), &cancellation).await else { return Ok(None); };
                let confirmed = confirm(&app,
                    "下次启动时会用所选恢复点替换本地档案，并将当前文件完整保存到恢复事务目录。后台自动连接、同步、计划任务和历史 Agent 自动恢复将暂停，直到你核对数据。",
                    "安排档案恢复", "确认恢复", &cancellation).await;
                if !confirmed { return Ok(None); }
                let _permit = if let Some((_, _, slots)) = online.as_ref() {
                    Some(tokio::select! {
                        _ = cancellation.cancelled() => return Ok(None),
                        permit = slots.clone().acquire_owned() => permit.map_err(|_| AppErrorDto::new("storage.restore_cancelled", "工具箱正在退出，已取消安排恢复"))?,
                    })
                } else { None };
                // On a failed startup AppState was never created. Take the same
                // exclusive lock before publishing a recovery request in that case.
                let _offline_lease = if online.is_none() {
                    let root = profile.clone();
                    Some(tokio::task::spawn_blocking(move || DesktopProfile::open(&root)).await
                        .map_err(|_| AppErrorDto::new("storage.restore_failed", "无法取得恢复所需的档案锁"))??)
                } else { None };
                archive_restore::prepare(profile, source, cancellation.clone()).await.map(Some)
            }.await;
            if let Some((registry, task, _)) = &online {
                registry.set_state(
                    &task.id,
                    match &result {
                        Ok(Some(_)) => TaskState::Completed,
                        Ok(None) => TaskState::Cancelled,
                        Err(_) if cancellation.is_cancelled() => TaskState::Cancelled,
                        Err(_) => TaskState::Failed,
                    },
                );
                registry.remove(&task.id);
            }
            if cancellation.is_cancelled() {
                return;
            }
            match result {
                Ok(Some(id)) if online.is_some() => app.dialog().message(format!("恢复点已验证并准备完成。请从托盘正常退出，再重新打开工具箱完成恢复。\n\n恢复编号 {id}"))
                    .title("待执行的档案恢复").show(|_| {}),
                Ok(Some(_)) => {
                    let handle = app.clone();
                    app.dialog().message("恢复点已验证并准备完成。重启后将执行恢复，当前原档案会保留。")
                        .title("待执行的档案恢复").buttons(MessageDialogButtons::OkCancelCustom("重新打开".into(), "退出".into()))
                        .show(move |open| { if open { handle.request_restart(); } else { handle.exit(1); } });
                }
                Err(error) => report_failure(&app, &error, online.is_none()),
                Ok(None) if online.is_none() => app.exit(1),
                Ok(None) => {},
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

pub(crate) fn show_startup_recovery<R: Runtime>(app: &AppHandle<R>, directory: PathBuf) {
    let interrupted = directory
        .parent()
        .is_some_and(|root| archive_restore::interrupted(root).unwrap_or(false));
    if interrupted {
        show_interrupted_restore(app, directory);
        return;
    }
    let handle = app.clone();
    app.dialog()
        .message("可选择已验证的恢复点，或打开恢复目录查看原文件和恢复记录。")
        .title("本地档案恢复")
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            "选择恢复点".into(),
            "打开恢复点目录".into(),
            "退出".into(),
        ))
        .show_with_result(move |choice| match choice {
            MessageDialogResult::Custom(action) if action == "选择恢复点" => handle
                .state::<std::sync::Arc<RestoreTasks>>()
                .start(&handle),
            MessageDialogResult::Custom(action) if action == "打开恢复点目录" => {
                if ensure_safe_path(&directory).is_ok() && directory.is_dir() {
                    let _ = open_reply_file(&directory, false);
                }
                handle.exit(1);
            }
            _ => handle.exit(1),
        });
}

fn show_interrupted_restore<R: Runtime>(app: &AppHandle<R>, directory: PathBuf) {
    const ROLLBACK: &str = "还原切换前的档案";
    const VIEW: &str = "打开恢复记录";
    let handle = app.clone();
    app.dialog()
        .message("上次恢复在档案切换期间中断。可以按恢复记录还原切换前的文件，也可以检查恢复目录并保留现场。")
        .title("处理未完成的档案恢复")
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            ROLLBACK.into(), VIEW.into(), "退出".into(),
        ))
        .show_with_result(move |choice| match choice {
            MessageDialogResult::Custom(action) if action == ROLLBACK => {
                let app = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let result = async {
                        let root = crate::application_data_dir(&app)
                            .map_err(|_| AppErrorDto::new("storage.profile_path", "本地档案目录不可用"))?;
                        tokio::task::spawn_blocking(move || {
                            let profile = DesktopProfile::open(&root)?;
                            archive_restore::request_rollback(&profile)
                        }).await.map_err(|_| AppErrorDto::new("storage.rollback_failed", "无法安排还原原档案"))?
                    }.await;
                    match result {
                        Ok(_) => app.request_restart(),
                        Err(error) => report_failure(&app, &error, true),
                    }
                });
            }
            MessageDialogResult::Custom(action) if action == VIEW => {
                if ensure_safe_path(&directory).is_ok() && directory.is_dir() {
                    let _ = open_reply_file(&directory, false);
                }
                handle.exit(1);
            }
            _ => handle.exit(1),
        });
}

pub(crate) fn report_completed<R: Runtime>(app: &AppHandle<R>, id: Uuid) {
    app.dialog().message(format!("本地档案已恢复，之前的文件已保留。请先检查数据和计划任务。核对后可从托盘重新启用后台任务。\n\n恢复编号 {id}"))
        .title("档案恢复已完成").show(|_| {});
}

pub(crate) fn finish_review<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if !confirm(
            &handle,
            "确认已核对恢复后的数据库连接、云同步设置和计划任务？下次启动时将按已保存设置执行。",
            "重新启用后台任务",
            "确认启用",
            &CancellationToken::new(),
        )
        .await
        {
            return;
        }
        let result = async {
            let root = crate::application_data_dir(&handle)
                .map_err(|_| AppErrorDto::new("storage.profile_path", "本地档案目录不可用"))?;
            tokio::task::spawn_blocking(move || archive_restore::finish_review(&root))
                .await
                .map_err(|_| AppErrorDto::new("storage.restore_failed", "无法更新恢复确认记录"))?
        }
        .await;
        match result {
            Ok(()) => handle
                .dialog()
                .message("后台任务将在下次启动时启用。")
                .title("档案恢复核对")
                .show(|_| {}),
            Err(error) => report_failure(&handle, &error, false),
        }
    });
}

pub(crate) fn cancel_pending<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = async {
            let root = crate::application_data_dir(&handle)
                .map_err(|_| AppErrorDto::new("storage.profile_path", "本地档案目录不可用"))?;
            tokio::task::spawn_blocking(move || archive_restore::cancel_request(&root))
                .await
                .map_err(|_| AppErrorDto::new("storage.restore_failed", "无法取消恢复请求"))?
        }
        .await;
        match result {
            Ok(true) => handle
                .dialog()
                .message("已取消待执行的档案恢复。")
                .title("档案恢复")
                .show(|_| {}),
            Ok(false) => handle
                .dialog()
                .message("当前没有待执行的档案恢复。")
                .title("档案恢复")
                .show(|_| {}),
            Err(error) => report_failure(&handle, &error, false),
        }
    });
}

fn report_failure<R: Runtime>(app: &AppHandle<R>, error: &AppErrorDto, close: bool) {
    let handle = app.clone();
    tracing::warn!(target: "app::storage", code = %error.code, request_id = %error.request_id, "profile restore operation stopped");
    app.dialog()
        .message(format!("{}\n\n错误码 {}", error.message, error.code))
        .title("档案恢复未完成")
        .kind(MessageDialogKind::Warning)
        .show(move |_| {
            if close {
                handle.exit(1);
            }
        });
}

async fn choose_folder<R: Runtime>(
    app: &AppHandle<R>,
    directory: PathBuf,
    cancel: &CancellationToken,
) -> Option<PathBuf> {
    let (send, recv) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("选择本机恢复点文件夹")
        .set_directory(directory)
        .pick_folder(move |selected| {
            let _ = send.send(selected);
        });
    tokio::select! {
        _ = cancel.cancelled() => None,
        picked = recv => match picked.ok().flatten() { Some(FilePath::Path(path)) => Some(path), _ => None },
    }
}

async fn confirm<R: Runtime>(
    app: &AppHandle<R>,
    message: &str,
    title: &str,
    action: &str,
    cancel: &CancellationToken,
) -> bool {
    let (send, recv) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            action.into(),
            "取消".into(),
        ))
        .show(move |approved| {
            let _ = send.send(approved);
        });
    tokio::select! { biased; _ = cancel.cancelled() => false, decision = recv => decision.unwrap_or(false) }
}
