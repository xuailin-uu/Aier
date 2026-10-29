//! Paths come only from native dialogs, never from WebView IPC arguments.
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;
use crate::modules::quick_drafts::domain::QuickDraftEncoding;
use crate::modules::quick_drafts::service::decode_text;
#[cfg(test)]
use crate::modules::quick_drafts::service::encode_text;

use super::cloud_document_files::{CloudDocumentFiles, ensure_safe_path};

/// Conversion runs in a disposable Web Worker; publish only the validated snapshot.
pub(crate) fn commit_spreadsheet(
    files: &CloudDocumentFiles,
    request: ImportCloudDocumentRequest,
) -> AppResult<CloudDocument> {
    if request.as_text {
        return Err(cloud_error(
            "invalid_format",
            "表格导入不能同时使用文本模式",
        ));
    }
    let payload = request
        .spreadsheet
        .ok_or_else(|| cloud_error("invalid_format", "缺少表格内容"))?;
    validate_name(&payload.name)?;
    validate_content(CloudDocumentKind::Sheet, &payload.content)?;
    files.create_payload(
        CreateCloudDocumentRequest {
            parent_id: request.parent_id,
            name: payload.name,
            kind: CloudDocumentKind::Sheet,
        },
        Some((payload.content, QuickDraftEncoding::Utf8)),
    )
}

pub(crate) fn prepare_import(
    files: &CloudDocumentFiles,
    path: &Path,
    request: ImportCloudDocumentRequest,
) -> AppResult<CloudDocumentImport> {
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if request.as_text || !matches!(extension.as_str(), "xls" | "xlsx" | "csv") {
        return import_file(files, path, request)
            .map(|document| CloudDocumentImport::Document(Box::new(document)));
    }
    files.check()?;
    ensure_safe_path(path)?;
    if !std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_SNAPSHOT_BYTES as u64)
    {
        return Err(cloud_error(
            "content_too_large",
            "请选择不超过 10 MiB 的普通表格文件",
        ));
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| cloud_error("invalid_name", "文件名无效"))?
        .to_owned();
    validate_name(&name)?;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| cloud_error("io", "无法读取表格"))?
        .take(MAX_SNAPSHOT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| cloud_error("io", "无法完整读取表格"))?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(cloud_error("content_too_large", "表格超过 10 MiB"));
    }
    // Bound decompressed XLSX data before passing it to the browser parser.
    if extension == "xlsx" {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes))
            .map_err(|_| cloud_error("invalid_format", "XLSX 文件损坏或已加密"))?;
        if archive.len() > 2_048 {
            return Err(cloud_error(
                "content_too_large",
                "XLSX 内部文件数量超过限制",
            ));
        }
        let mut expanded = 0u64;
        for index in 0..archive.len() {
            let file = archive
                .by_index(index)
                .map_err(|_| cloud_error("invalid_format", "XLSX 内部文件无效"))?;
            expanded = expanded.saturating_add(file.size());
            if expanded > 32 * 1024 * 1024 {
                return Err(cloud_error(
                    "content_too_large",
                    "XLSX 解压内容不能超过 32 MiB",
                ));
            }
        }
    }
    Ok(CloudDocumentImport::Spreadsheet { name, bytes })
}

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
    if !request.as_text
        && [
            ".doc",
            ".docx",
            ".ppt",
            ".pptx",
            ".univer-docs.json",
            ".univer-slides.json",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        return Err(cloud_error(
            "unsupported_kind",
            "已移除 Word 和演示文稿支持；Office 文件仅支持 XLS/XLSX/CSV 表格",
        ));
    }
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
    if matches!(
        kind,
        CloudDocumentKind::Board
            | CloudDocumentKind::Sheet
            | CloudDocumentKind::Document
            | CloudDocumentKind::Slides
    ) {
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
    let bytes = if let Some(converted) = request.converted {
        if document.meta.kind != CloudDocumentKind::Sheet
            || converted.bytes.len() > MAX_SNAPSHOT_BYTES
        {
            return Err(cloud_error("invalid_format", "表格导出类型或大小无效"));
        }
        let valid = match converted.format {
            CloudSpreadsheetFormat::Xlsx => converted.bytes.starts_with(b"PK\x03\x04"),
            CloudSpreadsheetFormat::Xls => converted
                .bytes
                .starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]),
            CloudSpreadsheetFormat::Csv => std::str::from_utf8(&converted.bytes).is_ok(),
        };
        if !valid {
            return Err(cloud_error("invalid_format", "转换后的表格格式无效"));
        }
        converted.bytes
    } else {
        transfer_content_bytes(&document)?
    };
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
                spreadsheet: None,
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
                converted: None,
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
    fn retired_office_types_reject_import_and_creation_but_keep_backup_data() {
        let (dir, files) = setup();
        for name in [
            "sample.docx",
            "sample.pptx",
            "old.univer-docs.json",
            "old.univer-slides.json",
        ] {
            let source = dir.path().join(name);
            std::fs::write(&source, b"{}").expect("source");
            assert_eq!(
                import(&files, &source).expect_err("unsupported").code,
                "cloud_document.unsupported_kind"
            );
            assert!(files.catalog().expect("catalog").is_empty());
        }
        for kind in [CloudDocumentKind::Document, CloudDocumentKind::Slides] {
            let request = CreateCloudDocumentRequest {
                name: format!("legacy-{kind:?}"),
                kind,
                parent_id: None,
            };
            assert!(files.create(request.clone()).is_err());
            let original = files
                .create_payload(
                    request,
                    Some((
                        r#"{"id":"legacy","body":{"dataStream":"保留内容"}}"#.into(),
                        QuickDraftEncoding::Utf8,
                    )),
                )
                .expect("historical fixture");
            assert_eq!(
                files.read(&original.meta.id).expect("read").content,
                original.content
            );
            assert!(
                files
                    .save(SaveCloudDocumentRequest {
                        id: original.meta.id.clone(),
                        expected_revision: original.meta.revision.clone(),
                        content: "{}".into()
                    })
                    .is_err()
            );
            assert_eq!(
                files.read(&original.meta.id).expect("unchanged").content,
                original.content
            );
            let target = dir.path().join(format!("backup-{kind:?}.json"));
            export(&files, &target, &original).expect("backup");
            assert_eq!(
                std::fs::read_to_string(target).expect("backup content"),
                original.content
            );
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
                spreadsheet: None,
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
                    as_text: true,
                    spreadsheet: None,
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
    #[test]
    fn spreadsheet_selection_does_not_publish_until_validated_commit() {
        let (dir, files) = setup();
        let source = dir.path().join("sample.xlsx");
        let bytes =
            include_bytes!("../../../test/fixtures/cloud-documents/spreadsheets/sample.xlsx");
        std::fs::write(&source, bytes).expect("fixture");
        let selected = prepare_import(
            &files,
            &source,
            ImportCloudDocumentRequest {
                parent_id: None,
                as_text: false,
                spreadsheet: None,
            },
        )
        .expect("select");
        assert!(matches!(selected, CloudDocumentImport::Spreadsheet { .. }));
        assert!(files.catalog().expect("catalog").is_empty());
        let document = commit_spreadsheet(
            &files,
            ImportCloudDocumentRequest {
                parent_id: None,
                as_text: false,
                spreadsheet: Some(ImportedCloudSpreadsheet {
                    name: "sample.univer.json".into(),
                    content: include_str!("../../../test/fixtures/cloud-documents/workbook.json")
                        .into(),
                }),
            },
        )
        .expect("commit");
        assert_eq!(document.meta.kind, CloudDocumentKind::Sheet);
        validate_document_content(document.meta.kind, &document.meta.id, &document.content)
            .expect("identity");
        assert_eq!(std::fs::read(source).expect("source retained"), bytes);
    }

    #[test]
    fn invalid_spreadsheet_commit_and_zip_budget_publish_nothing() {
        let (dir, files) = setup();
        for name in ["valid.univer.json", "../escape.univer.json"] {
            assert!(
                commit_spreadsheet(
                    &files,
                    ImportCloudDocumentRequest {
                        parent_id: None,
                        as_text: false,
                        spreadsheet: Some(ImportedCloudSpreadsheet {
                            name: name.into(),
                            content: "{}".into()
                        }),
                    }
                )
                .is_err()
            );
        }
        let path = dir.path().join("oversize.xlsx");
        let mut zip = zip::ZipWriter::new(File::create(&path).expect("fixture"));
        zip.start_file(
            "sheet.xml",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .expect("entry");
        zip.write_all(&vec![b' '; 32 * 1024 * 1024 + 1])
            .expect("body");
        zip.finish().expect("zip");
        assert!(
            prepare_import(
                &files,
                &path,
                ImportCloudDocumentRequest {
                    parent_id: None,
                    as_text: false,
                    spreadsheet: None
                }
            )
            .is_err()
        );
        assert!(files.catalog().expect("catalog").is_empty());
    }

    #[test]
    fn converted_exports_keep_revision_and_path_guards() {
        let (dir, files) = setup();
        let source = dir.path().join("book.univer.json");
        std::fs::write(
            &source,
            include_str!("../../../test/fixtures/cloud-documents/workbook.json"),
        )
        .expect("fixture");
        let document = import(&files, &source).expect("sheet");
        for (format, bytes) in [
            (
                CloudSpreadsheetFormat::Xlsx,
                include_bytes!("../../../test/fixtures/cloud-documents/spreadsheets/sample.xlsx")
                    .as_slice(),
            ),
            (
                CloudSpreadsheetFormat::Xls,
                include_bytes!("../../../test/fixtures/cloud-documents/spreadsheets/sample.xls")
                    .as_slice(),
            ),
            (
                CloudSpreadsheetFormat::Csv,
                include_bytes!("../../../test/fixtures/cloud-documents/spreadsheets/sample.csv")
                    .as_slice(),
            ),
        ] {
            let target = dir.path().join(format!("export{}", format.extension()));
            let request = ExportCloudDocumentRequest {
                id: document.meta.id.clone(),
                expected_revision: document.meta.revision.clone(),
                converted: Some(CloudSpreadsheetExport {
                    format,
                    bytes: bytes.to_vec(),
                }),
            };
            export_file(&files, &target, request.clone()).expect("export");
            assert_eq!(std::fs::read(&target).expect("exported"), bytes);
            assert!(
                export_file(&files, &files.root().join("manifest.json"), request.clone()).is_err()
            );
            let mut stale = request.clone();
            stale.expected_revision = uuid::Uuid::new_v4().to_string();
            assert!(export_file(&files, &target, stale).is_err());
            let mut invalid = request;
            invalid.converted.as_mut().expect("payload").bytes = vec![0xff];
            assert!(export_file(&files, &target, invalid).is_err());
            assert_eq!(std::fs::read(&target).expect("retained"), bytes);
        }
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
