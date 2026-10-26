//! Paths come only from native dialogs, never from WebView IPC arguments.
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;
use crate::modules::quick_drafts::domain::QuickDraftEncoding;
use crate::modules::quick_drafts::service::{decode_text, encode_text};

use super::cloud_document_files::{CloudDocumentFiles, ensure_safe_path};

pub(crate) fn import_file(
    files: &CloudDocumentFiles,
    path: &Path,
    request: ImportCloudDocumentRequest,
) -> AppResult<CloudDocument> {
    files.check()?;
    ensure_safe_path(path)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| cloud_error("invalid_name", "文件名不是有效的 Unicode"))?
        .to_owned();
    validate_name(&name)?;
    let lower = name.to_lowercase();
    let kind = if request.as_text {
        CloudDocumentKind::Text
    } else if lower.ends_with(".drawnix") {
        CloudDocumentKind::Board
    } else if lower.ends_with(".univer.json") {
        CloudDocumentKind::Sheet
    } else if lower.ends_with(".md") || lower.ends_with(".markdown") {
        CloudDocumentKind::Markdown
    } else {
        CloudDocumentKind::Text
    };
    // Reject devices/FIFOs before open: opening them can block indefinitely.
    if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(cloud_error("invalid_path", "请选择普通文件"));
    }
    let file = File::open(path).map_err(|_| cloud_error("io", "无法读取所选文件"))?;
    let metadata = file
        .metadata()
        .map_err(|_| cloud_error("io", "无法读取文件信息"))?;
    let limit = content_limit(kind);
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(cloud_error(
            "content_too_large",
            "请选择大小限制内的普通文件（文本 2 MiB、快照 10 MiB）",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| cloud_error("io", "无法完整读取所选文件"))?;
    if bytes.len() > limit {
        return Err(cloud_error("content_too_large", "导入文件超过大小限制"));
    }
    let (content, mut encoding) = decode_text(&bytes).map_err(|_| {
        cloud_error(
            "invalid_encoding",
            "文件不是受支持的文本；支持 UTF-8、UTF-8 BOM 和带 BOM 的 UTF-16，不支持二进制文件",
        )
    })?;
    validate_content(kind, &content)?;
    // Native snapshots are portable UTF-8 JSON; text keeps its original encoding.
    if matches!(kind, CloudDocumentKind::Board | CloudDocumentKind::Sheet) {
        encoding = QuickDraftEncoding::Utf8;
    }
    files.create_payload(
        CreateCloudDocumentRequest {
            parent_id: request.parent_id,
            name,
            kind,
        },
        Some((content, encoding)),
    )
}

pub(crate) fn export_file(
    files: &CloudDocumentFiles,
    path: &Path,
    request: ExportCloudDocumentRequest,
) -> AppResult<()> {
    files.check()?;
    validate_id(&request.id)?;
    validate_id(&request.expected_revision)?;
    ensure_safe_path(path)?;
    // Export must never replace a manifest, revision or configuration in this library.
    let parent = path
        .parent()
        .ok_or_else(|| cloud_error("invalid_path", "导出目录无效"))?;
    let canonical_parent = parent
        .canonicalize()
        .map_err(|_| cloud_error("invalid_path", "导出目录不存在"))?;
    let canonical_root = files
        .root()
        .canonicalize()
        .map_err(|_| cloud_error("io", "文档库不可用"))?;
    if canonical_parent.starts_with(&canonical_root) {
        return Err(cloud_error(
            "unsafe_path",
            "不能导出到当前文档库内部，请选择其他目录",
        ));
    }
    if path.exists() && !path.is_file() {
        return Err(cloud_error("invalid_path", "导出目标不是普通文件"));
    }
    let document = files.read(&request.id)?;
    if document.meta.revision != request.expected_revision {
        return Err(cloud_error(
            "revision_conflict",
            "文档修订已改变，请重新导出",
        ));
    }
    if document.waiting_for_sync
        || document.meta.deleted
        || document.meta.kind == CloudDocumentKind::Folder
    {
        return Err(cloud_error(
            "read_only",
            "当前文档不支持导出，请等待完整修订到齐或恢复文档",
        ));
    }
    let bytes = encode_text(&document.content, document.meta.encoding);
    if bytes.len() > content_limit(document.meta.kind) {
        return Err(cloud_error(
            "content_too_large",
            "按原编码导出超过文件大小限制，请拆分文档",
        ));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| cloud_error("io", "无法创建导出临时文件"))?;
    temporary
        .write_all(&bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|_| cloud_error("io", "无法写入导出文件，原目标保留"))?;
    files.check()?;
    ensure_safe_path(path)?;
    temporary
        .persist(path)
        .map_err(|_| cloud_error("io", "无法替换导出目标，原目标保留"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_util::sync::CancellationToken;
    fn setup() -> (tempfile::TempDir, CloudDocumentFiles) {
        let directory = tempfile::tempdir().expect("fixture");
        let files =
            CloudDocumentFiles::open(&directory.path().join("library"), CancellationToken::new())
                .expect("library");
        (directory, files)
    }
    fn import(files: &CloudDocumentFiles, path: &Path) -> AppResult<CloudDocument> {
        import_file(
            files,
            path,
            ImportCloudDocumentRequest {
                parent_id: None,
                as_text: false,
            },
        )
    }
    fn export(files: &CloudDocumentFiles, path: &Path, document: &CloudDocument) -> AppResult<()> {
        export_file(
            files,
            path,
            ExportCloudDocumentRequest {
                id: document.meta.id.clone(),
                expected_revision: document.meta.revision.clone(),
            },
        )
    }
    #[test]
    fn all_text_encodings_names_and_mixed_newlines_roundtrip_without_changing_source() {
        let (dir, files) = setup();
        for (index, encoding) in [
            QuickDraftEncoding::Utf8,
            QuickDraftEncoding::Utf8Bom,
            QuickDraftEncoding::Utf16Le,
            QuickDraftEncoding::Utf16Be,
        ]
        .into_iter()
        .enumerate()
        {
            for (suffix, content) in [("", ""), (".unknown", "中文\r\nline\nlast\r")] {
                let source = dir.path().join(format!("名称{index}{suffix}"));
                let bytes = encode_text(content, encoding);
                std::fs::write(&source, &bytes).expect("source");
                let document = import(&files, &source).expect("import");
                assert_eq!(document.content, content);
                assert_eq!(document.meta.encoding, encoding);
                let destination = dir.path().join("exported");
                export(&files, &destination, &document).expect("export");
                assert_eq!(std::fs::read(&destination).expect("read"), bytes);
                assert_eq!(std::fs::read(&source).expect("source retained"), bytes);
            }
        }
    }
    #[test]
    fn native_snapshots_validate_and_imported_workbooks_get_an_independent_identity() {
        let (dir, files) = setup();
        for (name, content) in [
            (
                "board.drawnix",
                include_str!("../../../test/fixtures/cloud-documents/board.drawnix"),
            ),
            (
                "book.univer.json",
                include_str!("../../../test/fixtures/cloud-documents/workbook.json"),
            ),
        ] {
            let source = dir.path().join(name);
            std::fs::write(&source, content).expect("source");
            let document = import(&files, &source).expect("native import");
            validate_document_content(document.meta.kind, &document.meta.id, &document.content)
                .expect("valid");
            let destination = dir.path().join(format!("export-{name}"));
            export(&files, &destination, &document).expect("export");
            assert_eq!(
                std::fs::read_to_string(&destination).expect("exported"),
                document.content
            );
            assert_eq!(
                std::fs::read_to_string(&source).expect("unchanged"),
                content
            );
        }
    }
    #[test]
    fn invalid_native_binary_oversize_and_collisions_publish_nothing() {
        let (dir, files) = setup();
        for (name, bytes) in [
            ("broken.drawnix", b"not json".to_vec()),
            ("broken.univer.json", b"{}".to_vec()),
            ("image.bin", vec![0, 1]),
            ("huge.txt", vec![b'a'; MAX_TEXT_BYTES + 1]),
        ] {
            let source = dir.path().join(name);
            std::fs::write(&source, &bytes).expect("source");
            assert!(import(&files, &source).is_err());
            assert!(files.catalog().expect("catalog").is_empty());
            assert_eq!(std::fs::read(&source).expect("unchanged"), bytes);
        }
        let source = dir.path().join("broken.drawnix");
        let document = import_file(
            &files,
            &source,
            ImportCloudDocumentRequest {
                parent_id: None,
                as_text: true,
            },
        )
        .expect("explicit text import");
        assert_eq!(document.meta.kind, CloudDocumentKind::Text);
        assert!(
            import_file(
                &files,
                &source,
                ImportCloudDocumentRequest {
                    parent_id: None,
                    as_text: true
                }
            )
            .is_err()
        );
        assert_eq!(files.catalog().expect("catalog").len(), 1);
    }
    #[test]
    fn export_rejects_library_paths_and_stale_revisions_and_retains_the_target() {
        let (dir, files) = setup();
        let source = dir.path().join("source.txt");
        std::fs::write(&source, "content").expect("source");
        let document = import(&files, &source).expect("import");
        assert!(export(&files, &files.root().join("library.json"), &document).is_err());
        let target = dir.path().join("existing.txt");
        std::fs::write(&target, "original").expect("target");
        let mut stale = document.clone();
        stale.meta.revision = uuid::Uuid::new_v4().to_string();
        assert!(export(&files, &target, &stale).is_err());
        assert_eq!(
            std::fs::read_to_string(&target).expect("retained"),
            "original"
        );
        export(&files, &target, &document).expect("replace");
        assert_eq!(
            std::fs::read_to_string(&target).expect("replaced"),
            "content"
        );
    }
    #[cfg(unix)]
    #[test]
    fn symlink_sources_and_destinations_are_rejected() {
        let (dir, files) = setup();
        let source = dir.path().join("source.txt");
        std::fs::write(&source, "content").expect("source");
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&source, &link).expect("symlink");
        assert!(import(&files, &link).is_err());
        let document = import(&files, &source).expect("import");
        assert!(export(&files, &link, &document).is_err());
    }
}
