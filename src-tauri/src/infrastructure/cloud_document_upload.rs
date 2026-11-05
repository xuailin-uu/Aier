//! Native-picker uploads: bounded metadata plan, one payload at a time, no WebView paths.
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::cloud_document_files::{CloudDocumentFiles, ensure_safe_path};
use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;
use crate::modules::quick_drafts::{domain::QuickDraftEncoding, service::decode_text};

const MAX_UPLOAD_ENTRIES: usize = 1_000;
const UPLOAD_BATCH_BYTES: u64 = 48 * 1024 * 1024;
const UPLOAD_BATCH_ENTRIES: usize = 100;

struct Entry {
    path: PathBuf,
    parent: Option<usize>,
    name: String,
    display_name: String,
    directory: bool,
    bytes: u64,
}

fn plan(
    files: &CloudDocumentFiles,
    path: &Path,
    parent: Option<usize>,
    depth: usize,
    entries: &mut Vec<Entry>,
    total: &mut u64,
) -> AppResult<()> {
    files.check()?;
    ensure_safe_path(path)?;
    if depth > MAX_DEPTH || entries.len() >= MAX_UPLOAD_ENTRIES {
        return Err(cloud_error(
            "upload_limit",
            "每次上传最多 1,000 个文件和文件夹，目录深度最多 32 层",
        ));
    }
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| cloud_error("io", "无法读取上传项信息"))?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(cloud_error(
            "unsafe_path",
            "上传不能包含链接、设备或其他特殊文件",
        ));
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| cloud_error("invalid_name", "上传项名称无效"))?
        .to_owned();
    validate_name(&name)?;
    let directory = metadata.is_dir();
    let bytes = if directory { 0 } else { metadata.len() };
    *total = total.saturating_add(bytes);
    if *total > MAX_LIBRARY_BYTES {
        return Err(cloud_error(
            "upload_limit",
            "所选文件超过文档库 1 GiB 安全预算，请减少文件后重试",
        ));
    }
    let display_name = parent
        .map(|index| format!("{}/{}", entries[index].display_name, name))
        .unwrap_or_else(|| name.clone());
    let index = entries.len();
    entries.push(Entry {
        path: path.to_owned(),
        parent,
        name,
        display_name,
        directory,
        bytes,
    });
    if directory {
        // ReadDir stays streaming: wide directories cannot allocate an unbounded list.
        for child in std::fs::read_dir(path).map_err(|_| cloud_error("io", "无法读取上传目录"))?
        {
            let child = child.map_err(|_| cloud_error("io", "无法读取上传目录项"))?;
            plan(files, &child.path(), Some(index), depth + 1, entries, total)?;
        }
    }
    Ok(())
}

fn upload_file(
    files: &CloudDocumentFiles,
    entry: &Entry,
    parent_id: Option<String>,
) -> AppResult<CloudDocument> {
    files.check()?;
    ensure_safe_path(&entry.path)?;
    let metadata = std::fs::symlink_metadata(&entry.path)
        .map_err(|_| cloud_error("io", "无法读取上传文件"))?;
    if !metadata.is_file() || metadata.len() != entry.bytes {
        return Err(cloud_error(
            "source_changed",
            "文件在选择后发生变化，请重新上传",
        ));
    }
    if metadata.len() > MAX_SNAPSHOT_BYTES as u64 {
        return Err(cloud_error(
            "content_too_large",
            "单个上传文件不能超过 10 MiB",
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&entry.path)
        .map_err(|_| cloud_error("io", "无法打开上传文件"))?
        .take(MAX_SNAPSHOT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| cloud_error("io", "无法完整读取上传文件"))?;
    if bytes.len() as u64 != entry.bytes {
        return Err(cloud_error(
            "source_changed",
            "文件在上传期间发生变化，请重新上传",
        ));
    }
    let lower = entry.name.to_lowercase();
    let native_kind = if lower.ends_with(".drawnix") || lower.ends_with(".drwanix") {
        CloudDocumentKind::Board
    } else if lower.ends_with(".univer.json") {
        CloudDocumentKind::Sheet
    } else if lower.ends_with(".md") || lower.ends_with(".markdown") {
        CloudDocumentKind::Markdown
    } else {
        CloudDocumentKind::Text
    };
    // These formats keep their original bytes; no parser or converter is required to upload.
    let opaque = [
        ".xls",
        ".xlsx",
        ".doc",
        ".docx",
        ".ppt",
        ".pptx",
        ".univer-docs.json",
        ".univer-slides.json",
        ".pdf",
        ".zip",
        ".7z",
        ".exe",
        ".dll",
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".webp",
        ".mp3",
        ".mp4",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix));
    let editable = (!opaque)
        .then(|| decode_text(&bytes).ok())
        .flatten()
        .filter(|(content, _)| validate_content(native_kind, content).is_ok());
    let (kind, content, encoding) = match editable {
        Some((content, encoding)) => (native_kind, content, encoding),
        None => (
            CloudDocumentKind::Binary,
            binary_content(&bytes),
            QuickDraftEncoding::Utf8,
        ),
    };
    files.create_payload(
        CreateCloudDocumentRequest {
            parent_id,
            name: entry.name.clone(),
            kind,
        },
        Some((content, encoding)),
    )
}

pub(crate) fn upload_paths(
    files: &mut CloudDocumentFiles,
    paths: Vec<PathBuf>,
    request: UploadCloudDocumentsRequest,
    progress: impl Fn(CloudUploadProgress) -> AppResult<()>,
) -> AppResult<CloudUploadReport> {
    let mut entries = Vec::new();
    let mut total_bytes = 0;
    for path in paths {
        ensure_safe_path(&path)?;
        let canonical = dunce::canonicalize(&path)
            .map_err(|_| cloud_error("invalid_path", "上传来源不可用"))?;
        if canonical.starts_with(files.root()) || files.root().starts_with(&canonical) {
            return Err(cloud_error(
                "unsafe_path",
                "不能上传当前文档库或包含文档库的目录",
            ));
        }
        if std::fs::symlink_metadata(&path)
            .map_err(|_| cloud_error("io", "上传来源不可用"))?
            .is_dir()
            != request.directory
        {
            return Err(cloud_error("invalid_path", "所选上传类型无效"));
        }
        plan(files, &path, None, 1, &mut entries, &mut total_bytes)?;
    }
    let mut report = CloudUploadProgress {
        total: entries.len() as u32,
        total_bytes,
        ..Default::default()
    };
    progress(report.clone())?;
    let mut parents = HashMap::new();
    let mut items = Vec::with_capacity(entries.len());
    let (mut batch_bytes, mut batch_entries) = (0u64, 0usize);
    for (index, entry) in entries.into_iter().enumerate() {
        files.check()?;
        if batch_entries >= UPLOAD_BATCH_ENTRIES
            || batch_bytes.saturating_add(entry.bytes) > UPLOAD_BATCH_BYTES
        {
            files.set_upload_deadline();
            batch_bytes = 0;
            batch_entries = 0;
        }
        batch_bytes = batch_bytes.saturating_add(entry.bytes);
        batch_entries += 1;
        let parent = match entry.parent {
            Some(parent) => parents.get(&parent).cloned().ok_or_else(|| {
                cloud_error("upload_parent_failed", "父文件夹上传失败，未上传此项目")
            }),
            None => Ok(request.parent_id.clone()),
        };
        let result = parent.and_then(|parent_id| {
            if entry.directory {
                // Revalidate after enumeration to avoid following a replaced directory.
                ensure_safe_path(&entry.path)?;
                if !std::fs::symlink_metadata(&entry.path).is_ok_and(|meta| meta.is_dir()) {
                    return Err(cloud_error("source_changed", "上传目录发生变化"));
                }
                files.create(CreateCloudDocumentRequest {
                    parent_id,
                    name: entry.name.clone(),
                    kind: CloudDocumentKind::Folder,
                })
            } else {
                upload_file(files, &entry, parent_id)
            }
        });
        let (document, error) = match result {
            Ok(document) => {
                if entry.directory {
                    parents.insert(index, Some(document.meta.id.clone()));
                }
                report.uploaded += 1;
                report.uploaded_bytes += entry.bytes;
                (Some(document.meta), None)
            }
            Err(error) => {
                report.failed += 1;
                (None, Some(error))
            }
        };
        report.completed += 1;
        report.item = Some(CloudUploadItem {
            index: index as u32,
            name: entry.display_name,
            bytes: entry.bytes,
            document,
            error,
        });
        if let Some(item) = &report.item {
            items.push(item.clone());
        }
        progress(report.clone())?;
    }
    Ok(CloudUploadReport {
        progress: report,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tokio_util::sync::CancellationToken;

    fn setup() -> (tempfile::TempDir, CloudDocumentFiles) {
        let dir = tempfile::tempdir().expect("fixture");
        let files = CloudDocumentFiles::open(&dir.path().join("library"), CancellationToken::new())
            .expect("library");
        (dir, files)
    }
    fn request(directory: bool) -> UploadCloudDocumentsRequest {
        UploadCloudDocumentsRequest {
            parent_id: None,
            directory,
        }
    }

    #[test]
    fn folder_upload_preserves_root_nested_empty_directories_and_arbitrary_file_bytes() {
        let (dir, mut files) = setup();
        let source = dir.path().join("资料 #%");
        std::fs::create_dir_all(source.join("子目录/空目录")).expect("directories");
        let raw = (0..=255).collect::<Vec<u8>>();
        std::fs::write(source.join("子目录/合同.docx"), &raw).expect("binary");
        let text = b"\xef\xbb\xbfhello\r\nworld\n";
        std::fs::write(source.join("readme.custom"), text).expect("text");
        let events = RefCell::new(Vec::new());
        let report = upload_paths(&mut files, vec![source.clone()], request(true), |event| {
            events.borrow_mut().push(event);
            Ok(())
        })
        .expect("upload");
        assert_eq!(
            (
                report.progress.total,
                report.progress.uploaded,
                report.progress.failed
            ),
            (5, 5, 0)
        );
        assert_eq!(
            report.progress.uploaded_bytes,
            (raw.len() + text.len()) as u64
        );
        assert_eq!(events.borrow().len(), 6);
        assert_eq!(events.borrow()[0].completed, 0);
        let root = report.items[0].document.as_ref().expect("root");
        assert_eq!(root.name, "资料 #%");
        let binary = report
            .items
            .iter()
            .find_map(|item| {
                item.document
                    .as_ref()
                    .filter(|meta| meta.name == "合同.docx")
            })
            .expect("binary metadata");
        assert_eq!(binary.kind, CloudDocumentKind::Binary);
        assert_eq!(binary.content_bytes as usize, raw.len());
        let document = files.read(&binary.id).expect("read");
        assert_eq!(transfer_content_bytes(&document).expect("decode"), raw);
        assert!(
            files
                .save(SaveCloudDocumentRequest {
                    id: binary.id.clone(),
                    expected_revision: binary.revision.clone(),
                    content: String::new()
                })
                .is_err()
        );
        let exported = dir.path().join("export.docx");
        super::super::cloud_document_transfer::export_file(
            &files,
            &exported,
            ExportCloudDocumentRequest {
                id: binary.id.clone(),
                expected_revision: binary.revision.clone(),
                converted: None,
            },
        )
        .expect("export");
        assert_eq!(std::fs::read(exported).expect("export bytes"), raw);
        assert_eq!(
            std::fs::read(source.join("子目录/合同.docx")).expect("source retained"),
            raw
        );
        let empty = report
            .items
            .iter()
            .find_map(|item| item.document.as_ref().filter(|meta| meta.name == "空目录"))
            .expect("empty folder");
        let child = files
            .meta(empty.parent_id.as_deref().expect("parent"))
            .expect("child");
        assert_eq!(child.parent_id.as_deref(), Some(root.id.as_str()));
        let text_meta = report
            .items
            .iter()
            .find_map(|item| {
                item.document
                    .as_ref()
                    .filter(|meta| meta.name == "readme.custom")
            })
            .expect("text metadata");
        assert_eq!(
            transfer_content_bytes(&files.read(&text_meta.id).expect("read text"))
                .expect("text bytes"),
            text
        );
    }

    #[test]
    fn multiple_files_report_collisions_without_overwriting_successes_or_existing_data() {
        let (dir, mut files) = setup();
        files
            .create(CreateCloudDocumentRequest {
                parent_id: None,
                name: "same.exe".into(),
                kind: CloudDocumentKind::Text,
            })
            .expect("existing");
        let same = dir.path().join("same.exe");
        let other = dir.path().join("new.unknown");
        std::fs::write(&same, b"MZ").expect("same");
        std::fs::write(&other, [0, 255, 1]).expect("other");
        let report = upload_paths(&mut files, vec![same, other], request(false), |_| Ok(()))
            .expect("partial");
        assert_eq!(
            (
                report.progress.uploaded,
                report.progress.failed,
                report.progress.uploaded_bytes
            ),
            (1, 1, 3)
        );
        assert_eq!(
            report.items[0].error.as_ref().expect("failure").code,
            "cloud_document.name_conflict"
        );
        assert!(report.items[1].document.is_some());
        assert_eq!(files.catalog().expect("catalog").len(), 2);
    }

    #[test]
    fn failed_parent_never_moves_children_to_root() {
        let (dir, mut files) = setup();
        let source = dir.path().join("duplicate");
        std::fs::create_dir(&source).expect("directory");
        std::fs::write(source.join("child.txt"), "text").expect("child");
        files
            .create(CreateCloudDocumentRequest {
                parent_id: None,
                name: "duplicate".into(),
                kind: CloudDocumentKind::Folder,
            })
            .expect("existing");
        let report =
            upload_paths(&mut files, vec![source], request(true), |_| Ok(())).expect("partial");
        assert_eq!((report.progress.uploaded, report.progress.failed), (0, 2));
        assert_eq!(
            report.items[1].error.as_ref().expect("child failure").code,
            "cloud_document.upload_parent_failed"
        );
        assert_eq!(files.catalog().expect("catalog").len(), 1);
    }

    #[test]
    fn oversized_file_fails_individually_and_total_budget_rejects_before_publishing() {
        let (dir, mut files) = setup();
        let source = dir.path().join("large.bin");
        std::fs::File::create(&source)
            .expect("sparse")
            .set_len(MAX_SNAPSHOT_BYTES as u64 + 1)
            .expect("size");
        let report =
            upload_paths(&mut files, vec![source], request(false), |_| Ok(())).expect("report");
        assert_eq!(report.progress.failed, 1);
        assert!(files.catalog().expect("empty").is_empty());
        let source = dir.path().join("total");
        std::fs::create_dir(&source).expect("directory");
        for index in 0..7 {
            std::fs::File::create(source.join(format!("{index}.bin")))
                .expect("sparse")
                .set_len(MAX_SNAPSHOT_BYTES as u64)
                .expect("size");
        }
        let report = upload_paths(&mut files, vec![source], request(true), |_| Ok(()))
            .expect("automatic batches");
        assert_eq!(report.progress.failed, 0);
        assert_eq!(report.progress.uploaded, 8);
        assert!(report.progress.total_bytes > 64 * 1024 * 1024);
        assert_eq!(files.catalog().expect("all batches").len(), 8);
    }

    #[test]
    fn entry_budget_and_library_self_upload_reject_before_publishing() {
        let (dir, mut files) = setup();
        let source = dir.path().join("wide");
        std::fs::create_dir(&source).expect("directory");
        for index in 0..MAX_UPLOAD_ENTRIES {
            std::fs::write(source.join(format!("{index}.txt")), "").expect("empty file");
        }
        assert_eq!(
            upload_paths(&mut files, vec![source], request(true), |_| Ok(()))
                .expect_err("entry budget")
                .code,
            "cloud_document.upload_limit"
        );
        let library_root = files.root().to_owned();
        assert!(upload_paths(&mut files, vec![library_root], request(true), |_| Ok(())).is_err());
        assert!(files.catalog().expect("empty").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_inside_folder_rejects_entire_plan_without_following_it() {
        let (dir, mut files) = setup();
        let source = dir.path().join("links");
        std::fs::create_dir(&source).expect("directory");
        std::os::unix::fs::symlink(files.root(), source.join("escape")).expect("symlink");
        assert!(upload_paths(&mut files, vec![source], request(true), |_| Ok(())).is_err());
        assert!(files.catalog().expect("empty").is_empty());
    }

    #[test]
    fn consumer_disconnect_stops_after_last_committed_item() {
        let (dir, mut files) = setup();
        let first = dir.path().join("first.txt");
        let second = dir.path().join("second.txt");
        std::fs::write(&first, "first").expect("first");
        std::fs::write(&second, "second").expect("second");
        let result = upload_paths(
            &mut files,
            vec![first, second],
            request(false),
            |progress| {
                if progress.completed > 0 {
                    Err(cloud_error("upload_disconnected", "fixture"))
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(
            result.expect_err("disconnect").code,
            "cloud_document.upload_disconnected"
        );
        let catalog = files.catalog().expect("catalog");
        assert_eq!(catalog.len(), 1);
        assert_eq!(
            files
                .read(&catalog[0].id)
                .expect("committed readable")
                .content,
            "first"
        );
    }

    #[test]
    fn binary_validation_rejects_malformed_payload_and_copy_keeps_raw_bytes() {
        let (_dir, files) = setup();
        assert!(validate_content(CloudDocumentKind::Binary, "not base64!").is_err());
        let original = files
            .create_payload(
                CreateCloudDocumentRequest {
                    parent_id: None,
                    name: "archive.zip".into(),
                    kind: CloudDocumentKind::Binary,
                },
                Some((binary_content(&[0, 255, 254]), QuickDraftEncoding::Utf8)),
            )
            .expect("binary");
        let copy = files
            .copy_document(CopyCloudDocumentRequest {
                id: original.meta.id.clone(),
                expected_revision: original.meta.revision,
                copy_id: uuid::Uuid::new_v4().to_string(),
                parent_id: None,
            })
            .expect("copy");
        assert_eq!(transfer_content_bytes(&copy).expect("bytes"), [0, 255, 254]);
        assert_eq!(copy.meta.content_bytes, 3);
    }
}
