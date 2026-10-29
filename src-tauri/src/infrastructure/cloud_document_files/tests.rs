use super::*;

fn library() -> (tempfile::TempDir, CloudDocumentFiles) {
    let directory = tempfile::tempdir().expect("fixture");
    let store =
        CloudDocumentFiles::open(&directory.path().join("library"), CancellationToken::new())
            .expect("open");
    (directory, store)
}
fn create(
    store: &CloudDocumentFiles,
    name: &str,
    kind: CloudDocumentKind,
    parent_id: Option<String>,
) -> CloudDocument {
    store
        .create(CreateCloudDocumentRequest {
            parent_id,
            name: name.into(),
            kind,
        })
        .expect("create")
}
fn save(
    store: &CloudDocumentFiles,
    document: &CloudDocument,
    content: &str,
) -> AppResult<CloudDocument> {
    store.save(SaveCloudDocumentRequest {
        id: document.meta.id.clone(),
        expected_revision: document.meta.revision.clone(),
        content: content.into(),
    })
}
fn change(
    store: &CloudDocumentFiles,
    document: &CloudDocument,
    change: CloudDocumentChange,
) -> AppResult<CloudDocument> {
    store.change(ChangeCloudDocumentRequest {
        id: document.meta.id.clone(),
        expected_revision: document.meta.revision.clone(),
        change,
    })
}

#[test]
fn csv_revisions_save_in_place_and_other_binary_files_stay_read_only() {
    let (_directory, store) = library();
    let initial = store
        .create_payload(
            CreateCloudDocumentRequest {
                parent_id: None,
                name: "上传.CSV".into(),
                kind: CloudDocumentKind::Binary,
            },
            Some((
                binary_content(b"id,name\r\n00123,original\r\n"),
                QuickDraftEncoding::Utf8,
            )),
        )
        .expect("opaque CSV");
    let edited = "id,name\r\n00123,编辑后的中文\r\n".as_bytes();
    let saved = save(&store, &initial, &binary_content(edited)).expect("save CSV in place");
    assert_eq!(saved.meta.id, initial.meta.id);
    assert_eq!(saved.meta.name, initial.meta.name);
    assert_ne!(saved.meta.revision, initial.meta.revision);
    assert_eq!(transfer_content_bytes(&saved).expect("raw CSV"), edited);
    assert_eq!(store.catalog().expect("no duplicate").len(), 1);
    assert!(save(&store, &initial, &binary_content(b"stale")).is_err());
    assert!(save(&store, &saved, "invalid base64!").is_err());
    assert_eq!(
        transfer_content_bytes(&store.read(&saved.meta.id).expect("retained")).expect("bytes"),
        edited
    );
    let renamed = change(
        &store,
        &saved,
        CloudDocumentChange::Rename("archive.zip".into()),
    )
    .expect("rename");
    assert_eq!(
        save(&store, &renamed, &binary_content(b"zip bytes"))
            .expect_err("read only binary")
            .code,
        "cloud_document.unsupported_kind"
    );
}

#[test]
fn csv_text_edits_preserve_original_encoding_name_and_identity() {
    let (_directory, store) = library();
    let initial = store
        .create_payload(
            CreateCloudDocumentRequest {
                parent_id: None,
                name: "已有.csv".into(),
                kind: CloudDocumentKind::Text,
            },
            Some((
                "id,name\r\n00123,旧内容\r\n".into(),
                QuickDraftEncoding::Utf16Le,
            )),
        )
        .expect("existing text CSV");
    let content = "\"id\",\"name\"\r\n\"00123\",\"新内容😀\"\r\n";
    let saved = save(&store, &initial, content).expect("save text CSV");
    assert_eq!(saved.meta.id, initial.meta.id);
    assert_eq!(saved.meta.name, "已有.csv");
    assert_eq!(saved.meta.encoding, QuickDraftEncoding::Utf16Le);
    assert_eq!(
        transfer_content_bytes(&saved).expect("original encoding"),
        crate::modules::quick_drafts::service::encode_text(content, QuickDraftEncoding::Utf16Le)
    );
    assert_eq!(store.catalog().expect("no copy").len(), 1);
}

#[test]
fn text_roundtrip_and_restart_preserve_unicode_and_line_endings() {
    let (_directory, store) = library();
    let initial = create(&store, "任意.custom", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "你好\r\n世界\n").expect("save");
    let reopened =
        CloudDocumentFiles::open(store.root(), CancellationToken::new()).expect("restart");
    let read = reopened.read(&initial.meta.id).expect("read");
    assert_eq!(read.content, saved.content);
    assert_eq!(read.meta, saved.meta);
    assert_eq!(read.meta.name, "任意.custom");
}

#[test]
fn folder_color_survives_restart_and_rejects_files() {
    let (_directory, store) = library();
    let folder = create(&store, "彩色目录", CloudDocumentKind::Folder, None);
    let colored = change(
        &store,
        &folder,
        CloudDocumentChange::FolderColor(Some(CloudFolderColor::Blue)),
    )
    .expect("color folder");
    let reopened =
        CloudDocumentFiles::open(store.root(), CancellationToken::new()).expect("restart");
    assert_eq!(
        reopened
            .read(&colored.meta.id)
            .expect("read")
            .meta
            .folder_color,
        Some(CloudFolderColor::Blue)
    );
    let file = create(&store, "plain.txt", CloudDocumentKind::Text, None);
    assert!(
        change(
            &store,
            &file,
            CloudDocumentChange::FolderColor(Some(CloudFolderColor::Blue))
        )
        .is_err()
    );
}

#[test]
fn legacy_migration_is_idempotent_and_never_touches_external_file() {
    use crate::modules::quick_drafts::domain::{QuickDraftFileState, QuickDraftLineEnding};
    let (directory, mut store) = library();
    let source = directory.path().join("source.md");
    fs::write(&source, "external version").expect("fixture");
    let draft = QuickDraft {
        id: "old-draft-id".into(),
        name: "笔记.md".into(),
        content: "# 未保存的恢复内容\r\n".into(),
        file_path: Some(source.to_string_lossy().into_owned()),
        encoding: QuickDraftEncoding::Utf16Be,
        file_state: QuickDraftFileState::Dirty,
        line_ending: QuickDraftLineEnding::CrLf,
        created_at: "created".into(),
        updated_at: "updated".into(),
        saved_at: None,
    };
    store.interrupt_before_publish = true;
    assert!(store.migrate_draft(&draft).is_err());
    assert!(store.catalog().expect("catalog").is_empty());
    store.interrupt_before_publish = false;
    assert!(store.migrate_draft(&draft).expect("retry"));
    assert!(!store.migrate_draft(&draft).expect("idempotent retry"));
    let entries = store.catalog().expect("catalog");
    assert_eq!(entries.len(), 1);
    let migrated = store.read(&entries[0].id).expect("read");
    assert_eq!(migrated.content, draft.content);
    assert_eq!(migrated.meta.encoding, QuickDraftEncoding::Utf16Be);
    assert_eq!(migrated.meta.kind, CloudDocumentKind::Markdown);
    let edited = save(&store, &migrated, "new edits").expect("edit migrated");
    assert!(
        !store
            .migrate_draft(&draft)
            .expect("must not overwrite edits")
    );
    assert_eq!(
        store.read(&edited.meta.id).expect("read").content,
        "new edits"
    );
    assert_eq!(
        fs::read_to_string(source).expect("source"),
        "external version"
    );
}

#[test]
fn stale_write_is_rejected_without_overwriting_new_revision() {
    let (_directory, store) = library();
    let initial = create(&store, "README", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "winner").expect("save");
    assert_eq!(
        save(&store, &initial, "stale").expect_err("conflict").code,
        "cloud_document.revision_conflict"
    );
    assert_eq!(store.read(&initial.meta.id).expect("read").meta, saved.meta);
}

#[test]
fn copying_is_independent_idempotent_and_refuses_id_collision() {
    let (_directory, store) = library();
    let initial = create(&store, "name.custom", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "original").expect("save");
    let request = CopyCloudDocumentRequest {
        id: saved.meta.id.clone(),
        expected_revision: saved.meta.revision.clone(),
        copy_id: uuid::Uuid::new_v4().to_string(),
        parent_id: None,
    };
    let copy = store.copy_document(request.clone()).expect("copy");
    assert_ne!(copy.meta.id, saved.meta.id);
    assert!(copy.meta.name.ends_with(".custom"));
    assert_eq!(copy.content, "original");
    let edited = save(&store, &copy, "independent").expect("edit copy");
    assert_eq!(
        store.copy_document(request.clone()).expect("retry").meta,
        edited.meta
    );
    assert_eq!(
        store.read(&saved.meta.id).expect("original").content,
        "original"
    );
    assert_eq!(store.catalog().expect("catalog").len(), 2);
    let other = create(&store, "other", CloudDocumentKind::Text, None);
    assert!(
        store
            .copy_document(CopyCloudDocumentRequest {
                copy_id: other.meta.id,
                ..request
            })
            .is_err()
    );
}

#[test]
fn interruption_after_payload_keeps_previous_head_and_allows_retry() {
    let (_directory, mut store) = library();
    let initial = create(&store, "file.txt", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "previous").expect("save");
    store.interrupt_before_publish = true;
    assert!(save(&store, &saved, "interrupted").is_err());
    assert_eq!(
        store.read(&saved.meta.id).expect("read").content,
        "previous"
    );
    store.interrupt_before_publish = false;
    assert_eq!(
        save(&store, &saved, "retry").expect("retry").content,
        "retry"
    );
}

#[test]
fn incomplete_or_corrupt_remote_payload_falls_back_read_only() {
    let (_directory, store) = library();
    let initial = create(&store, "file.txt", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "previous").expect("save");
    let mut head = saved.meta.clone();
    advance_revision(&mut head);
    let pointer = store
        .root
        .join("documents")
        .join(&head.id)
        .join("meta.json");
    atomic_json(&pointer, &head).expect("simulate metadata before payload");
    let recovered = store.read(&head.id).expect("previous complete revision");
    assert!(recovered.waiting_for_sync);
    assert_eq!(recovered.content, "previous");
    assert_eq!(
        save(&store, &recovered, "unsafe")
            .expect_err("read only")
            .code,
        "cloud_document.incomplete_revision"
    );
}

#[test]
fn payload_tampering_is_detected_without_loading_corrupt_text() {
    let (_directory, store) = library();
    let initial = create(&store, "file.txt", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "safe").expect("save");
    let payload = store
        .root
        .join("documents")
        .join(&saved.meta.id)
        .join("revisions")
        .join(&saved.meta.revision)
        .join("content.txt");
    fs::write(payload, "evil").expect("tamper fixture");
    let read = store.read(&saved.meta.id).expect("fallback");
    assert!(read.waiting_for_sync);
    assert_eq!(read.content, "");
}

#[test]
fn delete_restore_rename_and_pin_preserve_content_and_kind() {
    let (_directory, store) = library();
    let initial = create(&store, "note.txt", CloudDocumentKind::Text, None);
    let saved = save(&store, &initial, "content").expect("save");
    let renamed = change(
        &store,
        &saved,
        CloudDocumentChange::Rename("note.md".into()),
    )
    .expect("rename");
    assert_eq!(renamed.meta.kind, CloudDocumentKind::Text);
    let pinned = change(&store, &renamed, CloudDocumentChange::Pin(true)).expect("pin");
    let trashed = change(&store, &pinned, CloudDocumentChange::Trash).expect("trash");
    assert!(save(&store, &trashed, "bad").is_err());
    let restored = change(&store, &trashed, CloudDocumentChange::Restore).expect("restore");
    assert_eq!(restored.content, "content");
    assert!(restored.meta.pinned);
    assert!(!restored.meta.deleted);
}

#[test]
fn parent_cycles_name_collisions_and_deleted_ancestors_are_rejected() {
    let (_directory, store) = library();
    let parent = create(&store, "folder", CloudDocumentKind::Folder, None);
    let child = create(
        &store,
        "child",
        CloudDocumentKind::Folder,
        Some(parent.meta.id.clone()),
    );
    assert!(
        change(
            &store,
            &parent,
            CloudDocumentChange::Move(Some(child.meta.id.clone()))
        )
        .is_err()
    );
    assert!(
        store
            .create(CreateCloudDocumentRequest {
                name: "FOLDER".into(),
                kind: CloudDocumentKind::Text,
                parent_id: None
            })
            .is_err()
    );
    let file = create(
        &store,
        "file",
        CloudDocumentKind::Text,
        Some(child.meta.id.clone()),
    );
    change(&store, &parent, CloudDocumentChange::Trash).expect("trash parent");
    assert!(save(&store, &file, "not writable").is_err());
}

#[test]
fn unknown_fields_and_versions_are_not_silently_downgraded() {
    let (_directory, store) = library();
    let file = create(&store, "file", CloudDocumentKind::Text, None);
    let path = store
        .root
        .join("documents")
        .join(&file.meta.id)
        .join("meta.json");
    let mut value = serde_json::to_value(&file.meta).expect("value");
    value["schemaVersion"] = 2.into();
    fs::write(&path, serde_json::to_vec(&value).expect("json")).expect("fixture");
    assert_eq!(
        store.read(&file.meta.id).expect_err("new version").code,
        "cloud_document.unsupported_version"
    );
    value["schemaVersion"] = 1.into();
    value["unknown"] = true.into();
    fs::write(&path, serde_json::to_vec(&value).expect("json")).expect("fixture");
    assert!(store.read(&file.meta.id).is_err());
}

#[test]
fn populated_non_library_and_unsafe_ids_are_rejected() {
    let (directory, store) = library();
    fs::write(directory.path().join("user.txt"), "untouched").expect("fixture");
    assert!(CloudDocumentFiles::open(directory.path(), CancellationToken::new()).is_err());
    assert!(store.read("../../user.txt").is_err());
    assert!(ensure_safe_path(Path::new("//server/share")).is_err());
    assert!(ensure_safe_path(Path::new("/tmp/../etc")).is_err());
}

#[cfg(unix)]
#[test]
fn symlink_root_and_replaced_payload_are_rejected() {
    use std::os::unix::fs::symlink;
    let (directory, store) = library();
    let link = directory.path().join("alias");
    symlink(store.root(), &link).expect("symlink fixture");
    assert!(CloudDocumentFiles::open(&link, CancellationToken::new()).is_err());
    let file = create(&store, "file", CloudDocumentKind::Text, None);
    let revision = store
        .root
        .join("documents")
        .join(&file.meta.id)
        .join("revisions")
        .join(&file.meta.revision);
    fs::rename(revision.join("content.txt"), revision.join("old.txt")).expect("fixture");
    symlink("old.txt", revision.join("content.txt")).expect("symlink fixture");
    assert_eq!(
        store.read(&file.meta.id).expect_err("reject link").code,
        "cloud_document.unsafe_path"
    );
}

#[test]
fn cancellation_and_quota_prevent_publishing() {
    let (_directory, store) = library();
    let file = create(&store, "file", CloudDocumentKind::Text, None);
    let sparse = File::create(store.root.join("assets").join("large")).expect("fixture");
    sparse
        .set_len(MAX_LIBRARY_BYTES)
        .expect("sparse quota fixture");
    assert_eq!(
        save(&store, &file, "too much").expect_err("quota").code,
        "cloud_document.library_limit"
    );
    assert_eq!(store.read(&file.meta.id).expect("old head").content, "");
    store.cancellation.cancel();
    assert_eq!(
        store.read(&file.meta.id).expect_err("cancelled").code,
        "cloud_document.cancelled"
    );
}

#[tokio::test]
async fn index_rebuild_pages_metadata_and_hides_deleted_subtrees() {
    use crate::infrastructure::cloud_document_repository::CloudDocumentRepository;
    let (_directory, store) = library();
    let folder = create(&store, "folder", CloudDocumentKind::Folder, None);
    let empty_folder = create(&store, "empty", CloudDocumentKind::Folder, None);
    create(
        &store,
        "child",
        CloudDocumentKind::Text,
        Some(folder.meta.id.clone()),
    );
    let mut entries = store.catalog().expect("catalog");
    let template = entries
        .iter()
        .find(|meta| meta.kind == CloudDocumentKind::Text)
        .expect("text")
        .clone();
    for number in 0..102 {
        let mut meta = template.clone();
        meta.id = uuid::Uuid::new_v4().to_string();
        meta.name = format!("entry-{number:03}");
        meta.parent_id = None;
        entries.push(meta);
    }
    let repository = CloudDocumentRepository::new().await.expect("index");
    repository.rebuild(&entries).await.expect("rebuild");
    let page = repository
        .list(CloudListRequest {
            all_documents: false,
            kind: None,
            expanded_ids: None,
            reveal_id: None,
            folders_only: false,
            pinned_only: false,
            parent_id: None,
            search: String::new(),
            deleted: false,
            offset: 0,
        })
        .await
        .expect("list");
    assert_eq!(page.entries.len(), 100);
    assert_eq!(page.next_offset, Some(100));
    assert_eq!(page.entries[0].kind, CloudDocumentKind::Folder);
    assert!(page.folders_with_children.contains(&folder.meta.id));
    assert!(!page.folders_with_children.contains(&empty_folder.meta.id));
    let page = repository
        .list(CloudListRequest {
            all_documents: false,
            kind: None,
            expanded_ids: None,
            reveal_id: None,
            folders_only: false,
            pinned_only: false,
            parent_id: None,
            search: "entry-".into(),
            deleted: false,
            offset: 100,
        })
        .await
        .expect("search");
    assert_eq!(page.entries.len(), 2);
    assert!(page.next_offset.is_none());
    entries
        .iter_mut()
        .find(|meta| meta.id == folder.meta.id)
        .expect("folder")
        .deleted = true;
    repository
        .rebuild(&entries)
        .await
        .expect("rebuild after trash");
    let children = repository
        .list(CloudListRequest {
            all_documents: false,
            kind: None,
            expanded_ids: None,
            reveal_id: None,
            folders_only: false,
            pinned_only: false,
            parent_id: Some(folder.meta.id),
            search: String::new(),
            deleted: false,
            offset: 0,
        })
        .await
        .expect("children");
    assert!(children.entries.is_empty());
    repository.close().await;
}

#[tokio::test]
async fn index_searches_paths_literally_and_lists_pins_across_folders() {
    use crate::infrastructure::cloud_document_repository::CloudDocumentRepository;
    let (_directory, store) = library();
    let parent = create(&store, "中文%目录", CloudDocumentKind::Folder, None);
    let child = create(
        &store,
        "inside",
        CloudDocumentKind::Text,
        Some(parent.meta.id.clone()),
    );
    change(&store, &child, CloudDocumentChange::Pin(true)).expect("pin");
    let repository = CloudDocumentRepository::new().await.expect("index");
    repository
        .rebuild(&store.catalog().expect("catalog"))
        .await
        .expect("rebuild");
    let page = repository
        .list(CloudListRequest {
            all_documents: false,
            kind: None,
            expanded_ids: None,
            reveal_id: None,
            folders_only: false,
            parent_id: None,
            search: "中文%目录 / inside".into(),
            deleted: false,
            offset: 0,
            pinned_only: false,
        })
        .await
        .expect("path search");
    assert_eq!(page.entries.len(), 1);
    assert_eq!(
        page.paths.get(&child.meta.id).map(String::as_str),
        Some("中文%目录 / inside")
    );
    let pins = repository
        .list(CloudListRequest {
            all_documents: false,
            kind: None,
            expanded_ids: None,
            reveal_id: None,
            folders_only: false,
            parent_id: None,
            search: String::new(),
            deleted: false,
            offset: 0,
            pinned_only: true,
        })
        .await
        .expect("pins");
    assert_eq!(pins.entries.len(), 1);
    assert_eq!(pins.entries[0].id, child.meta.id);
    repository.close().await;
}

#[tokio::test]
async fn tree_pages_preorder_reveals_paths_and_bounds_expansion() {
    use crate::infrastructure::cloud_document_repository::CloudDocumentRepository;
    let (_directory, store) = library();
    let folder = create(&store, "目录", CloudDocumentKind::Folder, None);
    let child = create(
        &store,
        "子目录",
        CloudDocumentKind::Folder,
        Some(folder.meta.id.clone()),
    );
    let leaf = create(
        &store,
        "leaf",
        CloudDocumentKind::Text,
        Some(child.meta.id.clone()),
    );
    let mut entries = store.catalog().expect("catalog");
    for number in 0..997 {
        let mut meta = folder.meta.clone();
        meta.id = uuid::Uuid::new_v4().to_string();
        meta.name = format!("entry-{number:04}");
        entries.push(meta);
    }
    let repository = CloudDocumentRepository::new().await.expect("index");
    repository.rebuild(&entries).await.expect("rebuild");
    let mut request = CloudListRequest {
        all_documents: false,
        kind: None,
        parent_id: None,
        search: String::new(),
        deleted: false,
        offset: 0,
        pinned_only: false,
        expanded_ids: Some(vec![]),
        reveal_id: Some(leaf.meta.id.clone()),
        folders_only: false,
    };
    let collapsed = repository.list(request.clone()).await.expect("collapsed");
    assert_eq!(collapsed.offset, 0);
    assert!(!collapsed.entries.iter().any(|meta| meta.id == leaf.meta.id));
    request.expanded_ids = Some(vec![folder.meta.id.clone(), child.meta.id.clone()]);
    let revealed = repository
        .list(request.clone())
        .await
        .expect("reveal across pages");
    assert_eq!(revealed.offset, 900);
    assert_eq!(revealed.entries.last().expect("leaf").id, leaf.meta.id);
    assert_eq!(
        revealed.ancestors[&leaf.meta.id],
        vec![folder.meta.id.clone(), child.meta.id.clone()]
    );
    assert_eq!(revealed.entries[97].id, folder.meta.id);
    assert_eq!(revealed.entries[98].id, child.meta.id);
    request.expanded_ids = None;
    request.reveal_id = None;
    request.folders_only = true;
    let folders = repository.list(request.clone()).await.expect("folder menu");
    assert_eq!(folders.entries.len(), 40);
    assert_eq!(folders.next_offset, Some(40));
    request.expanded_ids = Some(vec![folder.meta.id.clone(); 2001]);
    assert_eq!(
        repository
            .list(request.clone())
            .await
            .expect_err("bound expansions")
            .code,
        "cloud_document.invalid_query"
    );
    request.expanded_ids = Some(vec!["../invalid".into()]);
    assert_eq!(
        repository.list(request).await.expect_err("invalid ID").code,
        "cloud_document.invalid_id"
    );
    repository.close().await;
}

fn batch_rule(document: &CloudDocument, selected: bool) -> CloudSelectionRule {
    CloudSelectionRule {
        id: document.meta.id.clone(),
        expected_revision: document.meta.revision.clone(),
        selected,
    }
}

#[test]
fn batch_selection_deduplicates_subtrees_and_respects_excluded_children() {
    let (_directory, store) = library();
    let root = create(&store, "root", CloudDocumentKind::Folder, None);
    let a = create(
        &store,
        "a",
        CloudDocumentKind::Text,
        Some(root.meta.id.clone()),
    );
    let b = create(
        &store,
        "b",
        CloudDocumentKind::Text,
        Some(root.meta.id.clone()),
    );
    let report = store
        .batch(CloudBatchRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            rules: vec![batch_rule(&root, true), batch_rule(&a, false)],
            action: CloudBatchAction::Trash,
        })
        .expect("partial folder selection");
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id, b.meta.id);
    assert!(report.items[0].error.is_none());
    assert!(!store.read(&root.meta.id).expect("root").meta.deleted);
    assert!(!store.read(&a.meta.id).expect("excluded").meta.deleted);
    let request = CloudBatchRequest {
        operation_id: uuid::Uuid::new_v4().to_string(),
        rules: vec![batch_rule(&root, true), batch_rule(&a, true)],
        action: CloudBatchAction::Trash,
    };
    let report = store.batch(request.clone()).expect("deduplicated");
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id, root.meta.id);
    let revision = store.meta(&root.meta.id).expect("head").revision;
    let retried = store.batch(request).expect("lost response retry");
    assert!(retried.items[0].error.is_none());
    assert_eq!(store.meta(&root.meta.id).expect("head").revision, revision);
}

#[test]
fn batch_reports_partial_move_failures_and_retries_without_repeating_success() {
    let (_directory, store) = library();
    let destination = create(&store, "destination", CloudDocumentKind::Folder, None);
    create(
        &store,
        "collision",
        CloudDocumentKind::Text,
        Some(destination.meta.id.clone()),
    );
    let a = create(&store, "collision", CloudDocumentKind::Text, None);
    let b = create(&store, "unique", CloudDocumentKind::Text, None);
    let request = CloudBatchRequest {
        operation_id: uuid::Uuid::new_v4().to_string(),
        rules: vec![batch_rule(&a, true), batch_rule(&b, true)],
        action: CloudBatchAction::Move(Some(destination.meta.id.clone())),
    };
    let report = store.batch(request.clone()).expect("partial report");
    assert_eq!(
        report
            .items
            .iter()
            .filter(|item| item.error.is_some())
            .count(),
        1
    );
    assert_eq!(
        store
            .meta(&a.meta.id)
            .expect("collision retained")
            .parent_id,
        None
    );
    let revision = store.meta(&b.meta.id).expect("moved").revision;
    store.batch(request.clone()).expect("retry");
    assert_eq!(
        store.meta(&b.meta.id).expect("not moved twice").revision,
        revision
    );
    let changed = CloudBatchRequest {
        action: CloudBatchAction::Trash,
        ..request
    };
    assert_eq!(
        store.batch(changed).expect_err("reused key").code,
        "cloud_document.operation_conflict"
    );
}

#[test]
fn folder_copy_publishes_root_last_and_resumes_frozen_child_revisions() {
    let (_directory, mut store) = library();
    let root = create(&store, "root", CloudDocumentKind::Folder, None);
    let child = create(
        &store,
        "a.md",
        CloudDocumentKind::Markdown,
        Some(root.meta.id.clone()),
    );
    let child = save(&store, &child, "snapshot before interruption").expect("body");
    let nested = create(
        &store,
        "nested",
        CloudDocumentKind::Folder,
        Some(root.meta.id.clone()),
    );
    create(
        &store,
        "leaf",
        CloudDocumentKind::Text,
        Some(nested.meta.id.clone()),
    );
    let request = CopyCloudDocumentRequest {
        id: root.meta.id.clone(),
        expected_revision: root.meta.revision.clone(),
        copy_id: uuid::Uuid::new_v4().to_string(),
        parent_id: None,
    };
    store.fail_copy_root = true;
    assert_eq!(
        store
            .copy_document(request.clone())
            .expect_err("root interruption")
            .code,
        "cloud_document.copy_interrupted"
    );
    assert!(store.meta(&request.copy_id).is_err());
    assert!(
        store
            .catalog()
            .expect("partial children")
            .iter()
            .any(|meta| meta.copied_from.is_some())
    );
    save(&store, &child, "source changed after interruption").expect("source edit");
    store.fail_copy_root = false;
    let copy = store.copy_document(request.clone()).expect("resume");
    let entries = store.catalog().expect("complete tree");
    let child_copy = entries
        .iter()
        .find(|meta| {
            meta.parent_id.as_deref() == Some(&copy.meta.id)
                && meta.kind == CloudDocumentKind::Markdown
        })
        .expect("child copy");
    assert_eq!(
        store.read(&child_copy.id).expect("frozen revision").content,
        "snapshot before interruption"
    );
    assert_eq!(entries.len(), 8);
    assert_eq!(
        store
            .copy_document(request)
            .expect("idempotent retry")
            .meta
            .id,
        copy.meta.id
    );
    assert_eq!(store.catalog().expect("no duplicates").len(), 8);
}

#[test]
fn batch_whole_folder_ignores_hidden_trash_descendants_and_rejects_oversized_rules() {
    let (_directory, store) = library();
    let root = create(&store, "root", CloudDocumentKind::Folder, None);
    let deleted = create(
        &store,
        "deleted",
        CloudDocumentKind::Folder,
        Some(root.meta.id.clone()),
    );
    create(
        &store,
        "hidden",
        CloudDocumentKind::Text,
        Some(deleted.meta.id.clone()),
    );
    change(&store, &deleted, CloudDocumentChange::Trash).expect("trash subtree");
    let request = CloudBatchRequest {
        operation_id: uuid::Uuid::new_v4().to_string(),
        rules: vec![batch_rule(&root, true)],
        action: CloudBatchAction::Copy,
    };
    let report = store.batch(request.clone()).expect("whole root copy");
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id, root.meta.id);
    assert!(report.items[0].error.is_none());
    let oversized = CloudBatchRequest {
        operation_id: uuid::Uuid::new_v4().to_string(),
        rules: vec![batch_rule(&root, true); 201],
        ..request
    };
    assert_eq!(
        store.batch(oversized).expect_err("budget").code,
        "cloud_document.batch_limit"
    );
}

#[test]
fn actual_drawnix_snapshot_roundtrips_after_restart_and_copies_independently() {
    let (_directory, store) = library();
    let doc = create(&store, "画板.drawnix", CloudDocumentKind::Board, None);
    let fixture = include_str!("../../../../test/fixtures/cloud-documents/board.drawnix");
    let saved = save(&store, &doc, fixture).expect("real engine snapshot");
    let reopened =
        CloudDocumentFiles::open(store.root(), CancellationToken::new()).expect("restart");
    assert_eq!(
        reopened
            .read(&doc.meta.id)
            .expect("read after restart")
            .content,
        fixture
    );
    assert!(
        store
            .root()
            .join("documents")
            .join(&doc.meta.id)
            .join("revisions")
            .join(&saved.meta.revision)
            .join("board.drawnix")
            .is_file()
    );
    let renamed = change(
        &store,
        &saved,
        CloudDocumentChange::Rename("画板.custom".into()),
    )
    .expect("rename");
    assert_eq!(renamed.meta.kind, CloudDocumentKind::Board);
    let copy = store
        .copy_document(CopyCloudDocumentRequest {
            id: doc.meta.id.clone(),
            expected_revision: renamed.meta.revision.clone(),
            copy_id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
        })
        .expect("copy");
    assert_eq!(copy.content, fixture);
    save(
        &store,
        &copy,
        &initial_content(CloudDocumentKind::Board, &copy.meta.id, &copy.meta.name)
            .expect("empty board"),
    )
    .expect("clear copy");
    assert_eq!(
        store.read(&doc.meta.id).expect("source kept").content,
        fixture
    );
    assert!(save(&store, &renamed, "{broken").is_err());
    assert_eq!(
        store
            .read(&doc.meta.id)
            .expect("invalid save retained source")
            .content,
        fixture
    );
}

#[test]
fn actual_univer_snapshot_restarts_and_copies_with_an_independent_workbook_id() {
    let (_directory, store) = library();
    let doc = create(&store, "表格.univer.json", CloudDocumentKind::Sheet, None);
    let mut value: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/cloud-documents/workbook.json"
    ))
    .expect("native workbook");
    value["id"] = doc.meta.id.clone().into();
    let body = value.to_string();
    let saved = save(&store, &doc, &body).expect("save native workbook");
    let reopened =
        CloudDocumentFiles::open(store.root(), CancellationToken::new()).expect("restart");
    assert_eq!(
        reopened.read(&doc.meta.id).expect("read workbook").content,
        body
    );
    assert!(
        store
            .root()
            .join("documents")
            .join(&doc.meta.id)
            .join("revisions")
            .join(&saved.meta.revision)
            .join("workbook.json")
            .is_file()
    );
    let copy = store
        .copy_document(CopyCloudDocumentRequest {
            id: doc.meta.id.clone(),
            expected_revision: saved.meta.revision.clone(),
            copy_id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
        })
        .expect("workbook copy");
    let mut copied: serde_json::Value =
        serde_json::from_str(&copy.content).expect("copied workbook");
    assert_eq!(copied["id"], copy.meta.id);
    assert_ne!(copied["id"], doc.meta.id);
    copied["id"] = doc.meta.id.clone().into();
    assert_eq!(copied, value);
    assert!(save(&store, &copy, &body).is_err());
    assert_eq!(
        store.read(&doc.meta.id).expect("source unchanged").content,
        body
    );
    let folder = create(&store, "folder", CloudDocumentKind::Folder, None);
    change(
        &store,
        &saved,
        CloudDocumentChange::Move(Some(folder.meta.id.clone())),
    )
    .expect("move workbook into folder");
    let folder_copy = store
        .copy_document(CopyCloudDocumentRequest {
            id: folder.meta.id,
            expected_revision: folder.meta.revision,
            copy_id: uuid::Uuid::new_v4().to_string(),
            parent_id: None,
        })
        .expect("recursive copy");
    let child = store
        .catalog()
        .expect("catalog")
        .into_iter()
        .find(|meta| meta.parent_id.as_deref() == Some(&folder_copy.meta.id))
        .expect("child copy");
    let child_data: serde_json::Value =
        serde_json::from_str(&store.read(&child.id).expect("recursive workbook").content)
            .expect("JSON");
    assert_eq!(child_data["id"], child.id);
}

#[test]
fn sheet_extension_resources_survive_save_restart_and_copy() {
    let (_directory, store) = library();
    let initial = create(
        &store,
        "扩展表格.univer.json",
        CloudDocumentKind::Sheet,
        None,
    );
    let mut snapshot: serde_json::Value = serde_json::from_str(&initial.content).expect("snapshot");
    let range = serde_json::json!({"startRow":0,"endRow":3,"startColumn":0,"endColumn":1});
    let resources = serde_json::json!([
        {"name":"SHEET_FILTER_PLUGIN","data":serde_json::json!({"sheet1":{"ref":range,"filterColumns":[{"colId":0,"filters":{"filters":["已完成"]}}]}}).to_string()},
        {"name":"SHEET_CONDITIONAL_FORMATTING_PLUGIN","data":serde_json::json!({"sheet1":[{"cfId":"progress","ranges":[range],"rule":{"type":"highlightCell","subType":"number","operator":"greaterThan","value":70,"style":{"bl":1}}}]}).to_string()}
    ]);
    snapshot["resources"] = resources.clone();
    snapshot["sheets"]["sheet1"]["cellData"] =
        serde_json::json!({"0":{"0":{"v":"状态"}},"1":{"0":{"v":"已完成"}}});
    let saved = save(&store, &initial, &snapshot.to_string()).expect("save resources");
    let reopened =
        CloudDocumentFiles::open(store.root(), CancellationToken::new()).expect("restart");
    let read = reopened.read(&saved.meta.id).expect("read");
    let restored: serde_json::Value = serde_json::from_str(&read.content).expect("restored");
    assert_eq!(restored["resources"], resources);
    let copied = reopened
        .copy_document(CopyCloudDocumentRequest {
            id: read.meta.id.clone(),
            expected_revision: read.meta.revision,
            parent_id: None,
            copy_id: uuid::Uuid::new_v4().to_string(),
        })
        .expect("copy");
    let copied: serde_json::Value = serde_json::from_str(&copied.content).expect("copied");
    assert_eq!(copied["resources"], resources);
    assert_eq!(copied["sheets"], snapshot["sheets"]);
}
