use super::*;
use crate::modules::api_collections::{body::CollectionBodyFile, files::CollectionFileDialog};

pub(super) struct Picker {
    pub owner: String,
    pub node: String,
    pub cancel: CancellationToken,
    pub control: CollectionFileDialog,
    pub done: CancellationToken,
}

impl CollectionHttpService {
    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.inner.app.lock() = Some(app);
    }

    pub(super) fn cancel_picker_owner(&self, owner: &str) {
        if let Some(picker) = self
            .inner
            .picker
            .lock()
            .as_ref()
            .filter(|p| p.owner == owner)
        {
            picker.cancel.cancel();
            picker.control.cancel();
        }
    }

    #[cfg(not(all(windows, feature = "desktop")))]
    pub async fn pick_body_file(
        &self,
        _owner: String,
        _node: String,
    ) -> AppResult<Option<CollectionBodyFile>> {
        Err(error("file_unavailable", "请在 Windows 桌面应用中选择文件"))
    }

    #[cfg(all(windows, feature = "desktop"))]
    pub async fn pick_body_file(
        &self,
        owner: String,
        node: String,
    ) -> AppResult<Option<CollectionBodyFile>> {
        use tauri::Manager;
        validate_id(&owner)?;
        validate_id(&node)?;
        let receiver = {
            let structure = self
                .inner
                .structure
                .clone()
                .try_read_owned()
                .map_err(|_| error("busy", "目录正在变更，请稍后重试"))?;
            let definition = self.inner.repository.get(&node).await?;
            if definition.node.kind != super::super::domain::CollectionNodeKind::Http {
                return Err(error(
                    "invalid_operation",
                    "只有 HTTP 接口可以选择请求体文件",
                ));
            }
            let parent = self
                .inner
                .app
                .lock()
                .as_ref()
                .and_then(|app| app.get_webview_window("main"))
                .ok_or_else(|| error("window_closed", "主窗口已关闭"))?
                .hwnd()
                .map_err(|_| error("window_closed", "无法访问主窗口"))?
                .0 as isize;
            let admission = self.inner.admission.lock();
            if self.inner.closed.is_cancelled() {
                return Err(error("closing", "请求工作区正在关闭"));
            }
            if self.inner.state.lock().owner.as_deref() != Some(&owner) {
                return Err(error("channel_closed", "请求工作区连接已关闭"));
            }
            let mut picker = self.inner.picker.lock();
            if picker.is_some() {
                return Err(error(
                    "file_dialog_busy",
                    "已有文件选择窗口，请先完成或取消",
                ));
            }
            // One joining worker plus one fresh COM STA, both charged to the global four-slot budget.
            let permit = self
                .inner
                .blocking
                .clone()
                .try_acquire_many_owned(2)
                .map_err(|_| error("busy", "后台操作繁忙，请稍后重试"))?;
            let registration = self
                .inner
                .tasks
                .register(node.clone(), "collection-file-picker");
            self.inner
                .tasks
                .set_state(&registration.id, TaskState::Running);
            let cancel = registration.cancellation.clone();
            let done = CancellationToken::new();
            let control = CollectionFileDialog::default();
            *picker = Some(Picker {
                owner: owner.clone(),
                node: node.clone(),
                cancel: cancel.clone(),
                control: control.clone(),
                done: done.clone(),
            });
            let native_control = control.clone();
            let mut worker = self.inner.jobs.spawn_blocking(move || {
                let _permit = permit;
                std::thread::Builder::new()
                    .name("collection-file-dialog".into())
                    .spawn(move || {
                        let _io = native_control.io().bind_current_thread()?;
                        crate::infrastructure::platform::windows::collection_file_dialog::pick(
                            parent,
                            &native_control,
                        )?
                        .map(|path| super::super::files::inspect_selected(&path))
                        .transpose()
                    })
                    .map_err(|_| error("file_dialog_failed", "无法启动文件选择窗口"))?
                    .join()
                    .map_err(|_| error("file_dialog_failed", "文件选择线程异常结束"))?
            });
            let service = self.clone();
            let (sender, receiver) = tokio::sync::oneshot::channel();
            self.inner.jobs.spawn(async move {
            let result = tokio::select! {
                biased;
                result = &mut worker => result,
                _ = cancel.cancelled() => { control.cancel(); worker.await },
                _ = tokio::time::sleep(Duration::from_secs(300)) => { cancel.cancel(); control.cancel(); worker.await },
            }.map_err(|_| error("file_dialog_failed", "文件选择后台操作异常结束"))
             .and_then(|result| result)
             .and_then(|file| {
                let state = service.inner.state.lock();
                if cancel.is_cancelled() || state.owner.as_deref() != Some(&owner) { return Ok(None); }
                file.map(|file| service.inner.repository.file_grants.stage(&owner, &node, file)).transpose()
            });
            service.inner.tasks.remove(&registration.id);
            *service.inner.picker.lock() = None;
            done.cancel();
            let _ = sender.send(result);
        });
            drop(picker);
            drop(admission);
            drop(structure);
            receiver
        };
        receiver
            .await
            .map_err(|_| error("file_dialog_failed", "文件选择操作已结束"))?
    }
}
