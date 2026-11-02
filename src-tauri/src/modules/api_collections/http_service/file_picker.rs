use super::*;
#[cfg(all(windows, feature = "desktop"))]
use crate::modules::api_collections::python::CollectionScriptFileAction;
use crate::modules::api_collections::{
    body::CollectionBodyFile,
    files::CollectionFileDialog,
    python::{CollectionScriptFileRequest, CollectionScriptFileResult},
};
#[cfg(all(windows, feature = "desktop"))]
enum Action {
    Body,
    Websocket,
    Script(CollectionScriptFileAction, String),
}
#[cfg(all(windows, feature = "desktop"))]
enum Selection {
    Body(super::super::body::StoredBodyFile),
    Script(CollectionScriptFileResult),
}
#[cfg(all(windows, feature = "desktop"))]
enum Picked {
    Body(CollectionBodyFile),
    Script(CollectionScriptFileResult),
}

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
        match self.choose_file(owner, node, Action::Body).await? {
            Some(Picked::Body(file)) => Ok(Some(file)),
            None => Ok(None),
            _ => Err(error("file_dialog_failed", "文件选择结果无效")),
        }
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    pub async fn pick_websocket_file(
        &self,
        _owner: String,
        _node: String,
    ) -> AppResult<Option<CollectionBodyFile>> {
        Err(error("file_unavailable", "请在 Windows 桌面应用中选择文件"))
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub async fn pick_websocket_file(
        &self,
        owner: String,
        node: String,
    ) -> AppResult<Option<CollectionBodyFile>> {
        match self.choose_file(owner, node, Action::Websocket).await? {
            Some(Picked::Body(file)) => Ok(Some(file)),
            None => Ok(None),
            _ => Err(error("file_dialog_failed", "文件选择结果无效")),
        }
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    pub async fn script_file(
        &self,
        _request: CollectionScriptFileRequest,
    ) -> AppResult<Option<CollectionScriptFileResult>> {
        Err(error(
            "file_unavailable",
            "请在 Windows 桌面应用中导入或导出脚本",
        ))
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub async fn script_file(
        &self,
        request: CollectionScriptFileRequest,
    ) -> AppResult<Option<CollectionScriptFileResult>> {
        super::super::python::script_files::validate_code(&request.code)?;
        if matches!(request.action, CollectionScriptFileAction::Import) && !request.code.is_empty()
        {
            return Err(error("invalid_script_file", "导入脚本时不应传入正文"));
        }
        match self
            .choose_file(
                request.owner_id,
                request.node_id,
                Action::Script(request.action, request.code),
            )
            .await?
        {
            Some(Picked::Script(result)) => Ok(Some(result)),
            None => Ok(None),
            _ => Err(error("file_dialog_failed", "脚本文件操作结果无效")),
        }
    }
    #[cfg(all(windows, feature = "desktop"))]
    async fn choose_file(
        &self,
        owner: String,
        node: String,
        action: Action,
    ) -> AppResult<Option<Picked>> {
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
            if matches!(action, Action::Body)
                && definition.node.kind != super::super::domain::CollectionNodeKind::Http
            {
                return Err(error(
                    "invalid_operation",
                    "只有 HTTP 接口可以选择请求体文件",
                ));
            }
            if matches!(action, Action::Websocket)
                && definition.node.kind != super::super::domain::CollectionNodeKind::Websocket
            {
                return Err(error(
                    "invalid_operation",
                    "只有 WebSocket 接口可以选择消息文件",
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
                        match action {
                            Action::Body => crate::infrastructure::platform::windows::collection_file_dialog::pick(parent, &native_control)?.map(|path| super::super::files::inspect_selected(&path).map(Selection::Body)).transpose(),
                            Action::Websocket=>crate::infrastructure::platform::windows::collection_file_dialog::pick_message(parent,&native_control)?.map(|path|{let selected=super::super::files::inspect_selected(&path)?;if selected.selection.size as usize>super::super::websocket::MAX_WS_MESSAGE_BYTES {return Err(error("ws_file_limit","WebSocket 文件消息最多 1 MiB"));}Ok(Selection::Body(selected))}).transpose(),
                            Action::Script(action, code) => {
                                let export = matches!(action, CollectionScriptFileAction::Export);
                                let selected = crate::infrastructure::platform::windows::collection_file_dialog::script(parent, &native_control, export)?;
                                if native_control.is_cancelled() { return Ok(None); }
                                selected.map(|path| super::super::python::script_files::exchange(&path, action, &code, &native_control).map(Selection::Script)).transpose()
                            }
                        }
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
                file.map(|file| match file {
                    Selection::Body(file) => service.inner.repository.file_grants.stage(&owner, &node, file).map(Picked::Body),
                    Selection::Script(result) => Ok(Picked::Script(result)),
                }).transpose()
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
