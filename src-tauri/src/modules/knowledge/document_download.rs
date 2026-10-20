use super::documents::document_error;
use crate::{
    error::AppResult, infrastructure::knowledge_document_repository::KnowledgeDocumentRepository,
};
use std::{
    collections::HashSet,
    fs::File,
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

async fn blocked<T: Send + 'static>(
    slots: Arc<Semaphore>,
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let permit = slots
        .acquire_owned()
        .await
        .map_err(|_| document_error("shutdown", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|_| document_error("download_failed", "文档归档任务失败"))?
}
fn writable_path(path: &std::path::Path) -> AppResult<()> {
    if !path.is_absolute()
        || std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file() || m.file_type().is_symlink())
    {
        return Err(document_error("invalid_path", "保存目标必须为普通文件"));
    }
    Ok(())
}
/// One archive, one original file (at most 32 MiB) and one bounded blocking operation at a time.
pub async fn archive(
    repository: KnowledgeDocumentRepository,
    base: String,
    ids: Vec<String>,
    path: PathBuf,
    slots: Arc<Semaphore>,
    cancellation: CancellationToken,
) -> AppResult<()> {
    let temporary =
        path.with_file_name(format!(".knowledge-download-{}.tmp", uuid::Uuid::new_v4()));
    let cleanup = temporary.clone();
    let destination = path.clone();
    let result = async {
        let mut writer = blocked(slots.clone(), move || {
            writable_path(&destination)?;
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|_| document_error("download_failed", "无法创建归档临时文件"))?;
            Ok(ZipWriter::new(file))
        })
        .await?;
        let deadline = Instant::now() + Duration::from_secs(300);
        let mut total = 0usize;
        let mut paths = HashSet::new();
        for id in ids {
            if cancellation.is_cancelled() {
                return Err(document_error("cancelled", "文档下载已取消"));
            }
            let doc = repository.get(&base, &id).await?;
            if doc.relative_path.starts_with('/')
                || doc.relative_path.contains(['\\', ':'])
                || doc
                    .relative_path
                    .split('/')
                    .any(|p| p.is_empty() || matches!(p, "." | ".."))
                || !paths.insert(doc.relative_path.clone())
            {
                return Err(document_error(
                    "invalid_path",
                    "文档路径无效或重复，请刷新列表后重试",
                ));
            }
            let bytes = repository.bytes(&base, &id).await?;
            total = total.saturating_add(bytes.len());
            if total > 1024 * 1024 * 1024 {
                return Err(document_error("download_limit", "单次归档最多 1 GiB"));
            }
            let cancellation = cancellation.clone();
            writer = blocked(slots.clone(), move || {
                writer
                    .start_file(
                        doc.relative_path,
                        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                    )
                    .map_err(|_| document_error("download_failed", "无法添加归档文件"))?;
                for chunk in bytes.chunks(65536) {
                    if cancellation.is_cancelled() {
                        return Err(document_error("cancelled", "文档下载已取消"));
                    }
                    if Instant::now() > deadline {
                        return Err(document_error("download_timeout", "文档下载超时"));
                    }
                    writer
                        .write_all(chunk)
                        .map_err(|_| document_error("download_failed", "无法写入归档文件"))?;
                }
                Ok(writer)
            })
            .await?;
        }
        let temporary = cleanup.clone();
        blocked(slots.clone(), move || {
            if cancellation.is_cancelled() {
                return Err(document_error("cancelled", "文档下载已取消"));
            }
            let file: File = writer
                .finish()
                .map_err(|_| document_error("download_failed", "无法完成文档归档"))?;
            file.sync_all()
                .map_err(|_| document_error("download_failed", "无法同步归档文件"))?;
            drop(file);
            writable_path(&path)?;
            let backup =
                path.with_file_name(format!(".knowledge-download-{}.bak", uuid::Uuid::new_v4()));
            if path.exists() {
                std::fs::rename(&path, &backup)
                    .map_err(|_| document_error("download_failed", "无法替换目标文件"))?;
            }
            if std::fs::rename(&temporary, &path).is_err() {
                if backup.exists() {
                    let _ = std::fs::rename(&backup, &path);
                }
                return Err(document_error(
                    "download_failed",
                    "无法保存归档，已尝试恢复原文件",
                ));
            }
            if backup.exists() {
                let _ = std::fs::remove_file(&backup);
            }
            Ok(())
        })
        .await
    }
    .await;
    if result.is_err() {
        let _ = blocked(slots, move || {
            if cleanup.exists() {
                std::fs::remove_file(cleanup)
                    .map_err(|_| document_error("download_cleanup", "无法清理归档临时文件"))?;
            }
            Ok(())
        })
        .await;
    }
    result
}
