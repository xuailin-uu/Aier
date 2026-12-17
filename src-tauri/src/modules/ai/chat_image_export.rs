use super::{AiChatService, MAX_GENERATED_IMAGE_BYTES, detect_image_media_type, projects};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::cloud_document_files::ensure_safe_path;
use std::io::{Read, Write};
use std::path::Path;
use tauri_plugin_dialog::DialogExt;

impl AiChatService {
    pub(crate) async fn save_generated_image<R: tauri::Runtime>(
        &self,
        window: &tauri::Window<R>,
        id: &str,
    ) -> AppResult<bool> {
        let (key, media_type): (String, String) = sqlx::query_as(
            "SELECT a.storage_key,a.media_type FROM ai_chat_attachments a
             JOIN ai_chat_messages m ON m.id=a.message_id
             WHERE a.id=? AND a.state='attached' AND a.kind='image' AND m.role='assistant'",
        )
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("ai.attachment_read_failed", "无法读取生成图片")?
        .ok_or_else(|| AppErrorDto::new("ai.attachment_not_found", "生成图片不存在"))?;
        let extensions: &[&str] = match media_type.as_str() {
            "image/png" => &["png"],
            "image/jpeg" => &["jpg", "jpeg"],
            "image/webp" => &["webp"],
            "image/gif" => &["gif"],
            _ => {
                return Err(AppErrorDto::new(
                    "ai.image_invalid_data",
                    "生成图片格式无效",
                ));
            }
        };
        let source = self.attachment_path(&key)?;
        let name = format!(
            "generated-image-{}.{}",
            id.chars().take(8).collect::<String>(),
            extensions[0]
        );
        let Some(path) = self
            .export_target(window, "保存图片", name, extensions)
            .await?
        else {
            return Ok(false);
        };
        projects::blocking(self.inner.blocking_slots.clone(), move || {
            write_original_image(&source, &path, &media_type)
        })
        .await?;
        Ok(true)
    }

    async fn export_target<R: tauri::Runtime>(
        &self,
        window: &tauri::Window<R>,
        title: &str,
        name: String,
        extensions: &[&str],
    ) -> AppResult<Option<std::path::PathBuf>> {
        let permit = self
            .inner
            .project_picker
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ai.image_export_busy", "已有文件选择窗口打开"))?;
        let (send, receive) = tokio::sync::oneshot::channel();
        let dialog = window
            .dialog()
            .file()
            .set_parent(window)
            .set_title(title)
            .set_file_name(name);
        let dialog = if extensions.is_empty() {
            dialog
        } else {
            dialog.add_filter("图片", extensions)
        };
        dialog.save_file(move |path| {
            let _permit = permit;
            let _ = send.send(path);
        });
        let Some(target) = receive
            .await
            .app_error("ai.image_export_dialog_failed", "保存窗口已关闭")?
        else {
            return Ok(None);
        };
        let path = target
            .into_path()
            .map_err(|_| AppErrorDto::new("ai.image_export_path_invalid", "保存路径无效"))?;
        Ok(Some(path))
    }

    pub(crate) async fn save_artifact<R: tauri::Runtime>(
        &self,
        window: &tauri::Window<R>,
        conversation: String,
        message: String,
        call: Option<String>,
        path: String,
    ) -> AppResult<bool> {
        use super::{AiChatMessageStatus, AiChatRole};
        let missing = || AppErrorDto::new("ai.artifact_missing", "回复产物不可用");
        let reply = self.message(&message).await?;
        if reply.conversation_id != conversation
            || !matches!(reply.role, AiChatRole::Assistant)
            || reply.status != AiChatMessageStatus::Completed
        {
            return Err(missing());
        }
        let name = if call.is_some() {
            path.as_str()
        } else {
            &reply
                .attachments
                .iter()
                .find(|a| a.id == path)
                .ok_or_else(missing)?
                .file_name
        };
        let name = name
            .rsplit(['/', '\\'])
            .next()
            .filter(|n| !matches!(*n, "" | "." | "..") && !n.contains([':', '\0']))
            .ok_or_else(missing)?;
        let Some(target) = self
            .export_target(window, "保存产物", name.to_owned(), &[])
            .await?
        else {
            return Ok(false);
        };
        // Resolve only persisted reply data. The WebView never supplies bytes or a destination.
        let data = if let Some(id) = call {
            let tool = reply
                .tool_calls
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(missing)?;
            if tool.change_summary.is_some() {
                ArtifactData::Snapshot(
                    self.agent_artifact_bytes(conversation, message, id, path)
                        .await?,
                )
            } else {
                let receipt: serde_json::Value =
                    serde_json::from_str(tool.output.as_deref().ok_or_else(missing)?)
                        .map_err(|_| missing())?;
                let text = receipt["artifacts"]
                    .as_array()
                    .and_then(|files| {
                        files
                            .iter()
                            .find(|f| f["role"] == "deliverable" && f["path"] == path)
                    })
                    .and_then(|f| f["text"].as_str())
                    .ok_or_else(missing)?;
                ArtifactData::Text(text.to_owned())
            }
        } else {
            let file = self
                .attachments_for_message(&message)
                .await?
                .into_iter()
                .find(|a| a.public.id == path)
                .ok_or_else(missing)?;
            ArtifactData::Attachment(self.attachment_path(&file.storage_key)?)
        };
        projects::blocking(self.inner.blocking_slots.clone(), move || {
            use base64::Engine;
            let bytes = match data {
                ArtifactData::Snapshot(encoded) => base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map_err(|_| missing())?,
                ArtifactData::Text(text) => text.into_bytes(),
                ArtifactData::Attachment(source) => std::fs::read(source)
                    .app_error("ai.attachment_read_failed", "无法读取产物附件")?,
            };
            write_export(&target, &bytes)
        })
        .await?;
        Ok(true)
    }
}

enum ArtifactData {
    Snapshot(String),
    Text(String),
    Attachment(std::path::PathBuf),
}

fn write_original_image(source: &Path, target: &Path, media_type: &str) -> AppResult<()> {
    let mut bytes = Vec::new();
    std::fs::File::open(source)
        .and_then(|file| {
            file.take(MAX_GENERATED_IMAGE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .app_error("ai.attachment_read_failed", "无法读取图片原文件")?;
    if bytes.len() > MAX_GENERATED_IMAGE_BYTES
        || detect_image_media_type(&bytes) != Some(media_type)
    {
        return Err(AppErrorDto::new(
            "ai.image_invalid_data",
            "图片原文件大小或格式无效",
        ));
    }
    write_export(target, &bytes)
}

fn write_export(target: &Path, bytes: &[u8]) -> AppResult<()> {
    let check_target = || {
        ensure_safe_path(target)
            .map_err(|_| AppErrorDto::new("ai.image_export_path_invalid", "请选择普通本地文件路径"))
    };
    check_target()?;
    let parent = target
        .parent()
        .ok_or_else(|| AppErrorDto::new("ai.image_export_path_invalid", "保存目录无效"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .app_error("ai.image_export_failed", "无法在所选目录创建文件")?;
    tmp.write_all(bytes)
        .and_then(|()| tmp.as_file().sync_all())
        .app_error("ai.image_export_failed", "无法写入文件")?;
    check_target()?;
    tmp.persist(target)
        .app_error("ai.image_export_failed", "无法保存到所选位置")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_binary_artifacts_without_preview_conversion() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["网页.html", "报告.pdf", "视频.mp4", "压缩包.zip"] {
            let target = dir.path().join(name);
            let original = b"\x00\xfforiginal\x00";
            write_export(&target, original).unwrap();
            assert_eq!(std::fs::read(target).unwrap(), original);
        }
        assert!(write_export(Path::new("../invalid"), b"no").is_err());
    }

    #[test]
    fn exports_original_bytes_to_selected_file_and_preserves_it_on_read_failure() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("stored-image");
        let target = dir.path().join("用户选择的图片.png");
        let original = b"\x89PNG\r\n\x1a\noriginal-image";
        std::fs::write(&source, original).unwrap();
        std::fs::write(&target, b"previous file").unwrap();
        write_original_image(&source, &target, "image/png").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), original);
        std::fs::write(&source, b"invalid image").unwrap();
        assert!(write_original_image(&source, &target, "image/png").is_err());
        assert_eq!(std::fs::read(target).unwrap(), original);
    }
}
