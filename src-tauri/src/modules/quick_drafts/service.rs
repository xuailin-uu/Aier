use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(feature = "desktop")]
use tauri_plugin_dialog::DialogExt;
use tokio::sync::Semaphore;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::quick_draft_repository::QuickDraftRepository;

use super::domain::{
    MAX_DRAFT_BYTES, QuickDraft, QuickDraftEncoding, QuickDraftIdRequest, UpdateQuickDraftRequest,
    normalize_draft_name, validate_quick_draft_id, validate_quick_draft_input,
};

#[derive(Clone)]
pub struct QuickDraftService {
    repository: QuickDraftRepository,
    blocking_slots: Arc<Semaphore>,
    #[cfg(feature = "desktop")]
    dialog_app: Arc<parking_lot::Mutex<Option<tauri::AppHandle>>>,
}

impl QuickDraftService {
    pub fn new(repository: QuickDraftRepository, blocking_slots: Arc<Semaphore>) -> Self {
        Self {
            repository,
            blocking_slots,
            #[cfg(feature = "desktop")]
            dialog_app: Arc::new(parking_lot::Mutex::new(None)),
        }
    }

    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.dialog_app.lock() = Some(app);
    }

    pub async fn list(&self) -> AppResult<Vec<QuickDraft>> {
        self.repository.list().await
    }

    pub async fn get(&self, draft_id: String) -> AppResult<QuickDraft> {
        let draft_id = validate_quick_draft_id(draft_id)?;
        self.repository.get(&draft_id).await
    }

    pub async fn create(&self) -> AppResult<QuickDraft> {
        self.repository.create_empty().await
    }

    pub async fn update(&self, request: UpdateQuickDraftRequest) -> AppResult<QuickDraft> {
        let input = validate_quick_draft_input(request.draft_id, request.name, request.content)?;
        self.repository.update(&input).await
    }

    pub async fn delete(&self, request: QuickDraftIdRequest) -> AppResult<EmptyResponse> {
        let draft_id = validate_quick_draft_id(request.draft_id)?;
        self.repository.delete(&draft_id).await?;
        Ok(EmptyResponse { ok: true })
    }

    #[cfg(feature = "desktop")]
    pub async fn open_file(&self) -> AppResult<Option<QuickDraft>> {
        let app = self.dialog_app.lock().clone().ok_or_else(|| {
            AppErrorDto::new("quick_draft.dialog_unavailable", "文件选择窗口尚未就绪")
        })?;
        let permit = self
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("quick_draft.shutting_down", "应用正在退出"))?;
        let selected = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            app.dialog()
                .file()
                .add_filter(
                    "文本与代码文件",
                    &[
                        "txt", "md", "markdown", "json", "yaml", "yml", "toml", "xml", "html",
                        "css", "js", "jsx", "ts", "tsx", "rs", "py", "go", "java", "c", "cpp", "h",
                        "hpp", "sql", "sh", "ps1", "bat", "cmd", "log", "ini", "conf",
                    ],
                )
                .blocking_pick_file()
        })
        .await
        .app_error("quick_draft.dialog_failed", "无法打开文件选择窗口")?;
        let Some(path) = selected else {
            return Ok(None);
        };
        let path = path
            .into_path()
            .map_err(|_| AppErrorDto::new("quick_draft.invalid_path", "所选文件路径无效"))?;
        self.open_selected_file(path).await.map(Some)
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn open_file(&self) -> AppResult<Option<QuickDraft>> {
        Err(AppErrorDto::new(
            "quick_draft.dialog_unavailable",
            "当前环境不支持文件选择窗口",
        ))
    }

    #[cfg(feature = "desktop")]
    pub async fn save_file(
        &self,
        request: super::domain::SaveQuickDraftFileRequest,
    ) -> AppResult<Option<QuickDraft>> {
        let draft = self.get(request.draft_id.clone()).await?;
        let selected_path =
            if request.save_as || draft.file_path.is_none() {
                let app = self.dialog_app.lock().clone().ok_or_else(|| {
                    AppErrorDto::new("quick_draft.dialog_unavailable", "文件保存窗口尚未就绪")
                })?;
                let file_name = draft.name.clone();
                let permit = self
                    .blocking_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| AppErrorDto::new("quick_draft.shutting_down", "应用正在退出"))?;
                let selected = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    app.dialog()
                        .file()
                        .set_file_name(file_name)
                        .blocking_save_file()
                })
                .await
                .app_error("quick_draft.dialog_failed", "无法打开保存窗口")?;
                let Some(path) = selected else {
                    return Ok(None);
                };
                Some(path.into_path().map_err(|_| {
                    AppErrorDto::new("quick_draft.invalid_path", "保存文件路径无效")
                })?)
            } else {
                None
            };
        self.save_to_file(request.draft_id, selected_path)
            .await
            .map(Some)
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn save_file(
        &self,
        _request: super::domain::SaveQuickDraftFileRequest,
    ) -> AppResult<Option<QuickDraft>> {
        Err(AppErrorDto::new(
            "quick_draft.dialog_unavailable",
            "当前环境不支持文件保存窗口",
        ))
    }

    pub async fn open_selected_file(&self, path: PathBuf) -> AppResult<QuickDraft> {
        let permit = self
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("quick_draft.shutting_down", "应用正在退出"))?;
        let decoded = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            read_text_file(&path).map(|(name, content, encoding)| (path, name, content, encoding))
        })
        .await
        .app_error("quick_draft.worker_failed", "无法读取所选文件")??;
        self.repository
            .create_from_file(
                decoded.1,
                decoded.2,
                decoded.0.to_string_lossy().into_owned(),
                decoded.3,
            )
            .await
    }

    pub async fn save_to_file(
        &self,
        draft_id: String,
        selected_path: Option<PathBuf>,
    ) -> AppResult<QuickDraft> {
        let draft_id = validate_quick_draft_id(draft_id)?;
        let draft = self.repository.get(&draft_id).await?;
        let path = selected_path
            .or_else(|| draft.file_path.as_ref().map(PathBuf::from))
            .ok_or_else(|| AppErrorDto::new("quick_draft.path_required", "请选择保存位置"))?;
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .ok_or_else(|| AppErrorDto::new("quick_draft.invalid_path", "保存文件名无效"))?;
        let name = normalize_draft_name(name)?;
        let content = draft.content.clone();
        let encoding = draft.encoding;
        let write_path = path.clone();
        let permit = self
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("quick_draft.shutting_down", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            write_text_file_atomically(&write_path, &content, encoding)
        })
        .await
        .app_error("quick_draft.worker_failed", "无法保存快速草稿")??;
        self.repository
            .mark_file_saved(&draft_id, &path.to_string_lossy(), &name)
            .await
    }
}

fn read_text_file(path: &Path) -> AppResult<(String, String, QuickDraftEncoding)> {
    let metadata =
        std::fs::metadata(path).app_error("quick_draft.file_read_failed", "无法读取所选文件")?;
    if !metadata.is_file() {
        return Err(AppErrorDto::new(
            "quick_draft.not_a_file",
            "所选项目不是文件",
        ));
    }
    if metadata.len() > MAX_DRAFT_BYTES as u64 {
        return Err(AppErrorDto::new(
            "quick_draft.file_too_large",
            "仅支持不超过 2 MiB 的文本文件",
        ));
    }
    let bytes =
        std::fs::read(path).app_error("quick_draft.file_read_failed", "无法读取所选文件")?;
    let (content, encoding) = decode_text(&bytes)?;
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .ok_or_else(|| AppErrorDto::new("quick_draft.invalid_path", "文件名无效"))?;
    Ok((normalize_draft_name(name)?, content, encoding))
}

pub(crate) fn decode_text(bytes: &[u8]) -> AppResult<(String, QuickDraftEncoding)> {
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        let content = String::from_utf8(bytes[3..].to_vec())
            .app_error("quick_draft.invalid_encoding", "文件不是有效的 UTF-8 文本")?;
        return Ok((content, QuickDraftEncoding::Utf8Bom));
    }
    if bytes.starts_with(&[0xff, 0xfe]) {
        return decode_utf16(&bytes[2..], true)
            .map(|content| (content, QuickDraftEncoding::Utf16Le));
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return decode_utf16(&bytes[2..], false)
            .map(|content| (content, QuickDraftEncoding::Utf16Be));
    }
    if bytes.contains(&0) {
        return Err(AppErrorDto::new(
            "quick_draft.binary_file",
            "所选文件包含二进制数据，无法作为文本编辑",
        ));
    }
    let content = String::from_utf8(bytes.to_vec()).app_error(
        "quick_draft.invalid_encoding",
        "当前支持 UTF-8、UTF-8 BOM 与 UTF-16 文本",
    )?;
    Ok((content, QuickDraftEncoding::Utf8))
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> AppResult<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(AppErrorDto::new(
            "quick_draft.invalid_encoding",
            "UTF-16 文件长度无效",
        ));
    }
    let units = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect::<Vec<_>>();
    String::from_utf16(&units)
        .app_error("quick_draft.invalid_encoding", "文件不是有效的 UTF-16 文本")
}

pub(crate) fn encode_text(content: &str, encoding: QuickDraftEncoding) -> Vec<u8> {
    match encoding {
        QuickDraftEncoding::Utf8 => content.as_bytes().to_vec(),
        QuickDraftEncoding::Utf8Bom => {
            [vec![0xef, 0xbb, 0xbf], content.as_bytes().to_vec()].concat()
        }
        QuickDraftEncoding::Utf16Le => {
            let mut bytes = vec![0xff, 0xfe];
            bytes.extend(content.encode_utf16().flat_map(u16::to_le_bytes));
            bytes
        }
        QuickDraftEncoding::Utf16Be => {
            let mut bytes = vec![0xfe, 0xff];
            bytes.extend(content.encode_utf16().flat_map(u16::to_be_bytes));
            bytes
        }
    }
}

fn write_text_file_atomically(
    path: &Path,
    content: &str,
    encoding: QuickDraftEncoding,
) -> AppResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| AppErrorDto::new("quick_draft.invalid_path", "保存目录无效"))?;
    if !parent.is_dir() {
        return Err(AppErrorDto::new(
            "quick_draft.invalid_path",
            "保存目录不存在",
        ));
    }
    let token = uuid::Uuid::new_v4();
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("draft");
    let temporary = parent.join(format!(".{file_name}.{token}.tmp"));
    let backup = parent.join(format!(".{file_name}.{token}.bak"));
    let result = (|| -> AppResult<()> {
        let mut file = std::fs::File::create(&temporary)
            .app_error("quick_draft.file_write_failed", "无法创建临时保存文件")?;
        file.write_all(&encode_text(content, encoding))
            .app_error("quick_draft.file_write_failed", "无法写入快速草稿")?;
        file.sync_all()
            .app_error("quick_draft.file_write_failed", "无法同步快速草稿到磁盘")?;
        if path.exists() {
            std::fs::rename(path, &backup)
                .app_error("quick_draft.file_write_failed", "无法准备替换原文件")?;
        }
        if let Err(error) = std::fs::rename(&temporary, path) {
            tracing::error!(%error, "failed to replace quick draft target");
            if backup.exists() {
                let _ = std::fs::rename(&backup, path);
            }
            return Err(
                AppErrorDto::new("quick_draft.file_write_failed", "无法替换原文件").retryable(),
            );
        }
        if backup.exists() {
            let _ = std::fs::remove_file(&backup);
        }
        Ok(())
    })();
    if result.is_err() && temporary.exists() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_encodings_round_trip() {
        let sample = "第一行\r\nsecond";
        for encoding in [
            QuickDraftEncoding::Utf8,
            QuickDraftEncoding::Utf8Bom,
            QuickDraftEncoding::Utf16Le,
            QuickDraftEncoding::Utf16Be,
        ] {
            let bytes = encode_text(sample, encoding);
            let (decoded, detected) = decode_text(&bytes).expect("supported encoding");
            assert_eq!(decoded, sample);
            assert_eq!(detected, encoding);
        }
    }
}
