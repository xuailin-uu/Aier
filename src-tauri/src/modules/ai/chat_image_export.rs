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
        let permit = self
            .inner
            .project_picker
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ai.image_export_busy", "已有文件选择窗口打开"))?;
        let (send, receive) = tokio::sync::oneshot::channel();
        window
            .dialog()
            .file()
            .set_parent(window)
            .set_title("保存图片")
            .set_file_name(format!(
                "generated-image-{}.{}",
                id.chars().take(8).collect::<String>(),
                extensions[0]
            ))
            .add_filter("图片", extensions)
            .save_file(move |path| {
                let _permit = permit;
                let _ = send.send(path);
            });
        let Some(target) = receive
            .await
            .app_error("ai.image_export_dialog_failed", "保存窗口已关闭")?
        else {
            return Ok(false);
        };
        let path = target
            .into_path()
            .map_err(|_| AppErrorDto::new("ai.image_export_path_invalid", "保存路径无效"))?;
        projects::blocking(self.inner.blocking_slots.clone(), move || {
            write_original_image(&source, &path, &media_type)
        })
        .await?;
        Ok(true)
    }
}

fn write_original_image(source: &Path, target: &Path, media_type: &str) -> AppResult<()> {
    let check_target = || {
        ensure_safe_path(target)
            .map_err(|_| AppErrorDto::new("ai.image_export_path_invalid", "请选择普通本地文件路径"))
    };
    check_target()?;
    let parent = target
        .parent()
        .ok_or_else(|| AppErrorDto::new("ai.image_export_path_invalid", "保存目录无效"))?;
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
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .app_error("ai.image_export_failed", "无法在所选目录创建文件")?;
    tmp.write_all(&bytes)
        .and_then(|()| tmp.as_file().sync_all())
        .app_error("ai.image_export_failed", "无法写入图片")?;
    check_target()?;
    tmp.persist(target)
        .app_error("ai.image_export_failed", "无法保存到所选位置")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
