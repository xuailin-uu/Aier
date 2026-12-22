//! Immutable revisions are durable before the small head pointer is replaced.
//! This layer never accepts a relative path from WebView input.
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;
use crate::modules::quick_drafts::domain::{QuickDraft, QuickDraftEncoding};

const MAX_MANIFEST_BYTES: usize = 8 * 1024;
const MAX_FILES: usize = 200_000;

pub struct CloudDocumentFiles {
    root: PathBuf,
    pub library: CloudLibrary,
    cancellation: CancellationToken,
    deadline: Instant,
    #[cfg(test)]
    interrupt_before_publish: bool,
    #[cfg(test)]
    fail_copy_root: bool,
}

impl CloudDocumentFiles {
    /// Diagnostic readers must neither create a library nor repair directories.
    #[cfg(test)]
    pub(crate) fn open_read_only(root: &Path) -> AppResult<Self> {
        ensure_safe_path(root)?;
        let root = dunce::canonicalize(root).map_err(io_error)?;
        let library_path = root.join("library.json");
        ensure_safe_path(&library_path)?;
        let library: CloudLibrary = read_json(&library_path)?;
        if library.schema_version != SCHEMA_VERSION {
            return Err(cloud_error("unsupported_version", "文档库版本不受支持"));
        }
        validate_id(&library.id)?;
        for directory in ["documents", "folders", "assets", "tombstones", "operations"] {
            let path = root.join(directory);
            ensure_safe_path(&path)?;
            if !path.is_dir() {
                return Err(cloud_error(
                    "invalid_manifest",
                    "只读检查发现文档库目录缺失",
                ));
            }
        }
        Ok(Self {
            root,
            library,
            cancellation: CancellationToken::new(),
            deadline: Instant::now() + Duration::from_secs(10),
            interrupt_before_publish: false,
            fail_copy_root: false,
        })
    }

    /// Called only with an app-owned location or a path returned by the native picker.
    pub fn open(root: &Path, cancellation: CancellationToken) -> AppResult<Self> {
        Self::open_library(root, cancellation, true)
    }

    pub(crate) fn open_existing(root: &Path, cancellation: CancellationToken) -> AppResult<Self> {
        Self::open_library(root, cancellation, false)
    }

    fn open_library(root: &Path, cancellation: CancellationToken, create: bool) -> AppResult<Self> {
        ensure_safe_path(root)?;
        if create {
            fs::create_dir_all(root).map_err(io_error)?;
        } else if !root.try_exists().map_err(io_error)? {
            return Err(cloud_error(
                "library_location_missing",
                "原云文档库位置不可用，请恢复连接或重新选择现有文档库",
            ));
        }
        ensure_safe_path(root)?;
        let root = dunce::canonicalize(root).map_err(io_error)?;
        let library_path = root.join("library.json");
        let library = if library_path.try_exists().map_err(io_error)? {
            let value: CloudLibrary = read_json(&library_path)?;
            if value.schema_version != SCHEMA_VERSION {
                return Err(cloud_error("unsupported_version", "文档库版本不受支持"));
            }
            validate_id(&value.id)?;
            value
        } else {
            if !create {
                return Err(cloud_error(
                    "library_location_missing",
                    "原云文档库缺少清单，请恢复文件或重新选择现有文档库",
                ));
            }
            // Never adopt a populated arbitrary directory as a new library.
            if fs::read_dir(&root).map_err(io_error)?.next().is_some() {
                return Err(cloud_error("not_a_library", "请选择空目录或已有云文档库"));
            }
            let value = CloudLibrary {
                schema_version: SCHEMA_VERSION,
                id: uuid::Uuid::new_v4().to_string(),
            };
            atomic_json(&library_path, &value)?;
            value
        };
        for directory in ["documents", "folders", "assets", "tombstones", "operations"] {
            let path = root.join(directory);
            ensure_safe_path(&path)?;
            fs::create_dir_all(path).map_err(io_error)?;
        }
        Ok(Self {
            root,
            library,
            cancellation,
            deadline: Instant::now() + Duration::from_secs(10),
            #[cfg(test)]
            interrupt_before_publish: false,
            #[cfg(test)]
            fail_copy_root: false,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn set_upload_deadline(&mut self) {
        self.deadline = Instant::now() + Duration::from_secs(120);
    }

    pub fn check(&self) -> AppResult<()> {
        if self.cancellation.is_cancelled() {
            return Err(cloud_error("cancelled", "操作已取消，已提交的修订保持可读"));
        }
        if Instant::now() > self.deadline {
            return Err(cloud_error("timeout", "文档操作超时，原文档保持可读"));
        }
        ensure_safe_path(&self.root)
    }

    pub fn catalog(&self) -> AppResult<Vec<CloudDocumentMeta>> {
        let mut result = Vec::new();
        for directory in ["documents", "folders"] {
            let dir = self.root.join(directory);
            ensure_safe_path(&dir)?;
            for entry in fs::read_dir(dir).map_err(io_error)? {
                self.check()?;
                let entry = entry.map_err(io_error)?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let id = if directory == "folders" {
                    name.strip_suffix(".json").unwrap_or_default()
                } else {
                    &name
                };
                // Foreign files and incomplete newly-created directories are not heads.
                if validate_id(id).is_err() {
                    continue;
                }
                ensure_safe_path(&entry.path())?;
                let path = if directory == "folders" {
                    entry.path()
                } else {
                    entry.path().join("meta.json")
                };
                if !path.try_exists().map_err(io_error)? {
                    continue;
                }
                let meta = self.read_meta_path(&path, id)?;
                if (directory == "folders") != (meta.kind == CloudDocumentKind::Folder) {
                    return Err(cloud_error("invalid_manifest", "文档类型与存储位置不一致"));
                }
                if result.len() >= MAX_ENTITIES {
                    return Err(cloud_error("library_limit", "文档库最多支持 10,000 个实体"));
                }
                result.push(meta);
            }
        }
        Ok(result)
    }

    fn read_meta_path(&self, path: &Path, id: &str) -> AppResult<CloudDocumentMeta> {
        let meta: CloudDocumentMeta = read_json(path)?;
        meta.validate()?;
        if meta.id != id {
            return Err(cloud_error("invalid_manifest", "文档标识与存储位置不一致"));
        }
        Ok(meta)
    }

    pub fn meta(&self, id: &str) -> AppResult<CloudDocumentMeta> {
        self.check()?;
        validate_id(id)?;
        let folder = self.root.join("folders").join(format!("{id}.json"));
        let path = if folder.try_exists().map_err(io_error)? {
            folder
        } else {
            self.root.join("documents").join(id).join("meta.json")
        };
        self.read_meta_path(&path, id)
    }

    pub fn read(&self, id: &str) -> AppResult<CloudDocument> {
        let head = self.meta(id)?;
        match self.read_revision(id, &head.revision) {
            Ok(document) if document.meta == head => Ok(document),
            Ok(_) => Err(cloud_error("invalid_manifest", "文档头与不可变修订不一致")),
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "cloud_document.io" | "cloud_document.corrupt_revision"
                ) =>
            {
                if let Some(previous) = &head.base_revision {
                    let mut document = self.read_revision(id, previous)?;
                    document.waiting_for_sync = true;
                    Ok(document)
                } else {
                    Err(error)
                }
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn read_revision(&self, id: &str, revision: &str) -> AppResult<CloudDocument> {
        let meta = self.read_revision_meta(id, revision)?;
        let dir = self
            .root
            .join("documents")
            .join(id)
            .join("revisions")
            .join(revision);
        let bytes = read_bounded(&dir.join(payload_name(meta.kind)), content_limit(meta.kind))?;
        if bytes.len() != meta.content_bytes as usize || hash(&bytes) != meta.content_hash {
            return Err(cloud_error(
                "corrupt_revision",
                "修订内容尚未完整到达或校验失败",
            ));
        }
        let content = if meta.kind == CloudDocumentKind::Binary {
            binary_content(&bytes)
        } else {
            String::from_utf8(bytes)
                .map_err(|_| cloud_error("corrupt_revision", "修订内容编码无效"))?
        };
        validate_document_content(meta.kind, &meta.id, &content)?;
        Ok(CloudDocument {
            meta,
            content,
            waiting_for_sync: false,
        })
    }

    pub(crate) fn read_revision_meta(
        &self,
        id: &str,
        revision: &str,
    ) -> AppResult<CloudDocumentMeta> {
        validate_id(id)?;
        validate_id(revision)?;
        let dir = self
            .root
            .join("documents")
            .join(id)
            .join("revisions")
            .join(revision);
        let meta = self.read_meta_path(&dir.join("revision.json"), id)?;
        if meta.revision != revision {
            return Err(cloud_error("invalid_manifest", "修订标识无效"));
        }
        Ok(meta)
    }

    pub fn create(&self, request: CreateCloudDocumentRequest) -> AppResult<CloudDocument> {
        self.create_payload(request, None)
    }

    pub(crate) fn create_payload(
        &self,
        request: CreateCloudDocumentRequest,
        imported: Option<(String, QuickDraftEncoding)>,
    ) -> AppResult<CloudDocument> {
        self.check()?;
        validate_name(&request.name)?;
        let catalog = self.catalog()?;
        if catalog.len() >= MAX_ENTITIES {
            return Err(cloud_error("library_limit", "文档库最多支持 10,000 个实体"));
        }
        self.validate_parent(None, request.parent_id.as_deref())?;
        check_name_collision(&catalog, None, request.parent_id.as_deref(), &request.name)?;
        let now = chrono::Utc::now().to_rfc3339();
        let mut meta = CloudDocumentMeta {
            schema_version: SCHEMA_VERSION,
            id: uuid::Uuid::new_v4().to_string(),
            parent_id: request.parent_id,
            name: request.name,
            kind: request.kind,
            revision: uuid::Uuid::new_v4().to_string(),
            base_revision: None,
            content_hash: hash(b""),
            content_bytes: 0,
            encoding: QuickDraftEncoding::Utf8,
            copied_from: None,
            last_operation: None,
            pinned: false,
            folder_color: None,
            deleted: false,
            created_at: now.clone(),
            updated_at: now,
        };
        let content = if let Some((content, encoding)) = imported {
            meta.encoding = encoding;
            copy_content(meta.kind, &meta.id, &content)?
        } else {
            initial_content(meta.kind, &meta.id, &meta.name)?
        };
        self.publish(meta, &content)
    }

    /// The deterministic target is the migration journal: a published head
    /// means the entire original payload was committed. Never rewrite it on retry.
    pub fn migrate_draft(&self, draft: &QuickDraft) -> AppResult<bool> {
        self.check()?;
        let digest = Sha256::digest(format!("cloud-legacy-v1:{}:{}", self.library.id, draft.id));
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        let id = uuid::Uuid::from_bytes(bytes).to_string();
        let pointer = self.root.join("documents").join(&id).join("meta.json");
        if pointer.try_exists().map_err(io_error)? {
            let existing = self.read(&id)?;
            if existing.waiting_for_sync {
                return Err(cloud_error(
                    "incomplete_revision",
                    "迁移目标尚未完整，请稍后重试",
                ));
            }
            return Ok(false);
        }
        validate_name(&draft.name)?;
        let catalog = self.catalog()?;
        if catalog.len() >= MAX_ENTITIES {
            return Err(cloud_error("library_limit", "文档库数量已达上限"));
        }
        let kind = if draft.name.to_ascii_lowercase().ends_with(".md")
            || draft.name.to_ascii_lowercase().ends_with(".markdown")
        {
            CloudDocumentKind::Markdown
        } else {
            CloudDocumentKind::Text
        };
        validate_content(kind, &draft.content)?;
        // A colliding old name is kept readable in the fallback, not silently renamed.
        check_name_collision(&catalog, None, None, &draft.name)?;
        let meta = CloudDocumentMeta {
            schema_version: SCHEMA_VERSION,
            id: id.clone(),
            parent_id: None,
            name: draft.name.clone(),
            kind,
            revision: uuid::Uuid::new_v4().to_string(),
            base_revision: None,
            content_hash: hash(draft.content.as_bytes()),
            content_bytes: draft.content.len() as u32,
            encoding: draft.encoding,
            copied_from: None,
            last_operation: None,
            pinned: false,
            folder_color: None,
            deleted: false,
            created_at: draft.created_at.clone(),
            updated_at: draft.updated_at.clone(),
        };
        self.publish(meta, &draft.content)?;
        let verified = self.read(&id)?;
        if verified.content != draft.content
            || verified.meta.encoding != draft.encoding
            || verified.waiting_for_sync
        {
            return Err(cloud_error(
                "migration_verification",
                "迁移内容读回校验失败，旧草稿仍然保留",
            ));
        }
        Ok(true)
    }

    pub fn save(&self, request: SaveCloudDocumentRequest) -> AppResult<CloudDocument> {
        validate_id(&request.expected_revision)?;
        let mut document = self.read(&request.id)?;
        check_expected(&document, &request.expected_revision)?;
        if matches!(
            document.meta.kind,
            CloudDocumentKind::Document | CloudDocumentKind::Slides
        ) || (document.meta.kind == CloudDocumentKind::Binary
            && !document.meta.name.to_ascii_lowercase().ends_with(".csv"))
        {
            return Err(cloud_error(
                "unsupported_kind",
                "此文件类型不支持编辑保存，可导出原文件备份",
            ));
        }
        if document.meta.deleted {
            return Err(cloud_error("deleted", "请先从回收站恢复文档"));
        }
        self.validate_parent(Some(&document.meta.id), document.meta.parent_id.as_deref())?;
        validate_content(document.meta.kind, &request.content)?;
        if document.content == request.content {
            return Ok(document);
        }
        advance_revision(&mut document.meta);
        self.publish(document.meta, &request.content)
    }

    pub fn copy_document(&self, request: CopyCloudDocumentRequest) -> AppResult<CloudDocument> {
        self.check()?;
        validate_id(&request.id)?;
        validate_id(&request.copy_id)?;
        validate_id(&request.expected_revision)?;
        if let Some(parent) = &request.parent_id {
            validate_id(parent)?;
        }
        if request.id == request.copy_id {
            return Err(cloud_error("invalid_id", "副本必须使用独立标识"));
        }
        let source_key = CloudCopySource {
            id: request.id.clone(),
            revision: request.expected_revision.clone(),
        };
        let catalog = self.catalog()?;
        if let Some(existing) = catalog.iter().find(|meta| meta.id == request.copy_id) {
            if existing.copied_from.as_ref() == Some(&source_key) {
                return self.read(&existing.id);
            }
            return Err(cloud_error("id_conflict", "副本标识已经使用"));
        }
        if catalog.len() >= MAX_ENTITIES {
            return Err(cloud_error("library_limit", "文档库数量已达上限"));
        }
        let recovery = self
            .root
            .join("documents")
            .join(&request.copy_id)
            .join("copy-plan.json");
        ensure_safe_path(&recovery)?;
        if recovery.try_exists().map_err(io_error)? {
            let source = self.read_revision(&request.id, &request.expected_revision)?;
            return self.copy_folder(request, source, catalog);
        }
        let source = self.read(&request.id)?;
        check_expected(&source, &request.expected_revision)?;
        if source.meta.kind == CloudDocumentKind::Folder {
            return self.copy_folder(request, source, catalog);
        }
        if source.meta.deleted {
            return Err(cloud_error("invalid_source", "请选择未删除的文档创建副本"));
        }
        self.validate_parent(Some(&request.id), source.meta.parent_id.as_deref())?;
        self.validate_parent(None, request.parent_id.as_deref())?;
        let mut name = String::new();
        let (stem, extension) = source
            .meta
            .name
            .rsplit_once('.')
            .filter(|(stem, _)| !stem.is_empty())
            .map_or((source.meta.name.as_str(), String::new()), |(stem, ext)| {
                (stem, format!(".{ext}"))
            });
        for suffix in 1..=MAX_ENTITIES {
            let ending = format!(" - 副本 {suffix}{extension}");
            let available = 160usize.saturating_sub(ending.chars().count());
            let candidate = format!(
                "{}{}",
                stem.chars().take(available).collect::<String>(),
                ending
            );
            if validate_name(&candidate).is_ok()
                && check_name_collision(&catalog, None, request.parent_id.as_deref(), &candidate)
                    .is_ok()
            {
                name = candidate;
                break;
            }
        }
        if name.is_empty() {
            return Err(cloud_error("name_conflict", "无法生成可用的副本名称"));
        }
        let now = chrono::Utc::now().to_rfc3339();
        let mut meta = source.meta;
        meta.id = request.copy_id;
        meta.parent_id = request.parent_id;
        meta.name = name;
        meta.revision = uuid::Uuid::new_v4().to_string();
        meta.base_revision = None;
        meta.copied_from = Some(source_key);
        meta.pinned = false;
        meta.last_operation = None;
        meta.created_at = now.clone();
        meta.updated_at = now;
        let content = copy_content(meta.kind, &meta.id, &source.content)?;
        self.publish(meta, &content)
    }

    pub fn change(&self, request: ChangeCloudDocumentRequest) -> AppResult<CloudDocument> {
        self.change_with_operation(request, None)
    }

    fn change_with_operation(
        &self,
        request: ChangeCloudDocumentRequest,
        operation: Option<&str>,
    ) -> AppResult<CloudDocument> {
        validate_id(&request.expected_revision)?;
        let mut document = self.read(&request.id)?;
        if operation.is_some() && document.meta.last_operation.as_deref() == operation {
            return Ok(document);
        }
        check_expected(&document, &request.expected_revision)?;
        if document.meta.deleted && !matches!(&request.change, CloudDocumentChange::Restore) {
            return Err(cloud_error("deleted", "请先恢复文档"));
        }
        match request.change {
            CloudDocumentChange::Rename(name) => {
                validate_name(&name)?;
                document.meta.name = name;
            }
            CloudDocumentChange::Move(parent) => {
                self.validate_parent(Some(&request.id), parent.as_deref())?;
                // Bound the depth of every descendant after moving a folder.
                if document.meta.kind == CloudDocumentKind::Folder {
                    let catalog = self.catalog()?;
                    for child in &catalog {
                        let mut current = child.parent_id.clone();
                        let mut depth = 0;
                        while let Some(id) = current {
                            depth += 1;
                            if depth > MAX_DEPTH {
                                return Err(cloud_error(
                                    "invalid_parent",
                                    "目录层级过深或存在循环",
                                ));
                            }
                            if id == request.id {
                                let parent_depth =
                                    self.validate_parent(Some(&request.id), parent.as_deref())?;
                                if depth + parent_depth >= MAX_DEPTH {
                                    return Err(cloud_error(
                                        "depth_limit",
                                        "移动后目录层级超过 32 层",
                                    ));
                                }
                                break;
                            }
                            current = catalog
                                .iter()
                                .find(|item| item.id == id)
                                .and_then(|item| item.parent_id.clone());
                        }
                    }
                }
                document.meta.parent_id = parent;
            }
            CloudDocumentChange::Pin(value) => document.meta.pinned = value,
            CloudDocumentChange::FolderColor(value) => {
                if document.meta.kind != CloudDocumentKind::Folder {
                    return Err(cloud_error("invalid_change", "只有文件夹可以设置图标颜色"));
                }
                document.meta.folder_color = value;
            }
            CloudDocumentChange::Trash => document.meta.deleted = true,
            CloudDocumentChange::Restore => document.meta.deleted = false,
        }
        if !document.meta.deleted {
            self.validate_parent(Some(&request.id), document.meta.parent_id.as_deref())?;
            check_name_collision(
                &self.catalog()?,
                Some(&request.id),
                document.meta.parent_id.as_deref(),
                &document.meta.name,
            )?;
        }
        advance_revision(&mut document.meta);
        document.meta.last_operation = operation.map(str::to_owned);
        self.publish(document.meta, &document.content)
    }

    fn validate_parent(&self, moving: Option<&str>, parent: Option<&str>) -> AppResult<usize> {
        let mut current = parent.map(str::to_owned);
        let mut depth = 0;
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = current {
            if Some(id.as_str()) == moving || !seen.insert(id.clone()) {
                return Err(cloud_error("invalid_parent", "不能移动到自身或子目录"));
            }
            depth += 1;
            if depth >= MAX_DEPTH {
                return Err(cloud_error("depth_limit", "目录层级不能超过 32 层"));
            }
            let meta = self.meta(&id)?;
            if meta.kind != CloudDocumentKind::Folder || meta.deleted {
                return Err(cloud_error("invalid_parent", "目标目录不存在或已删除"));
            }
            current = meta.parent_id;
        }
        Ok(depth)
    }

    fn publish(&self, meta: CloudDocumentMeta, content: &str) -> AppResult<CloudDocument> {
        self.publish_inner(meta, content, true)
    }

    fn publish_inner(
        &self,
        mut meta: CloudDocumentMeta,
        content: &str,
        check_base: bool,
    ) -> AppResult<CloudDocument> {
        self.check()?;
        validate_document_content(meta.kind, &meta.id, content)?;
        let bytes = stored_content_bytes(meta.kind, content)?;
        meta.content_hash = hash(&bytes);
        meta.content_bytes = bytes.len() as u32;
        meta.validate()?;
        self.ensure_capacity(bytes.len() as u64 + (MAX_MANIFEST_BYTES * 3) as u64)?;
        let directory = self
            .root
            .join("documents")
            .join(&meta.id)
            .join("revisions")
            .join(&meta.revision);
        ensure_safe_path(&directory)?;
        fs::create_dir_all(&directory).map_err(io_error)?;
        // A UUID revision is never overwritten, even after interrupted publication.
        write_new(&directory.join(payload_name(meta.kind)), &bytes)?;
        atomic_json(&directory.join("revision.json"), &meta)?;
        sync_directory(&directory)?;
        self.check()?;
        #[cfg(test)]
        if self.interrupt_before_publish {
            return Err(cloud_error("io", "模拟发布前写入中断"));
        }
        if let Some(base) = &meta.base_revision
            && check_base
            && self.meta(&meta.id)?.revision != *base
        {
            return Err(cloud_error(
                "revision_conflict",
                "文档已被其他修改更新，请保留当前内容后重新打开",
            ));
        }
        let pointer = if meta.kind == CloudDocumentKind::Folder {
            self.root.join("folders").join(format!("{}.json", meta.id))
        } else {
            self.root.join("documents").join(&meta.id).join("meta.json")
        };
        atomic_json(&pointer, &meta)?;
        // No fallible operation after publication: callers receive the committed revision.
        Ok(CloudDocument {
            meta,
            content: content.to_owned(),
            waiting_for_sync: false,
        })
    }

    /// Remote data is validated like WebView input. A received immutable revision
    /// may reference an older revision that has not arrived on this device yet.
    pub(crate) fn receive_sync(
        &self,
        incoming: CloudDocument,
        protect_folder_delete: bool,
    ) -> AppResult<(bool, bool)> {
        self.check()?;
        incoming.meta.validate()?;
        if incoming.meta.created_at.len() > 64 || incoming.meta.updated_at.len() > 64 {
            return Err(cloud_error("invalid_sync_data", "远端修订时间字段过长"));
        }
        validate_document_content(incoming.meta.kind, &incoming.meta.id, &incoming.content)?;
        let bytes = stored_content_bytes(incoming.meta.kind, &incoming.content)?;
        if incoming.waiting_for_sync
            || incoming.meta.content_bytes as usize != bytes.len()
            || incoming.meta.content_hash != hash(&bytes)
        {
            return Err(cloud_error("invalid_sync_data", "远端修订内容校验失败"));
        }
        let mut parent = incoming.meta.parent_id.clone();
        let mut seen = std::collections::HashSet::new();
        seen.insert(incoming.meta.id.clone());
        while let Some(id) = parent {
            if seen.len() > MAX_DEPTH || !seen.insert(id.clone()) {
                return Err(cloud_error(
                    "invalid_parent",
                    "同步目录存在循环或超过深度限制",
                ));
            }
            let meta = self.meta(&id)?;
            if meta.kind != CloudDocumentKind::Folder {
                return Err(cloud_error("invalid_parent", "远端父目录无效"));
            }
            parent = meta.parent_id;
        }
        let folder_path = self
            .root
            .join("folders")
            .join(format!("{}.json", incoming.meta.id));
        let document_path = self
            .root
            .join("documents")
            .join(&incoming.meta.id)
            .join("meta.json");
        ensure_safe_path(&folder_path)?;
        ensure_safe_path(&document_path)?;
        let exists = folder_path.exists() || document_path.exists();
        if !exists {
            if self.catalog()?.len() >= MAX_ENTITIES {
                return Err(cloud_error("library_limit", "文档库最多 10,000 个实体"));
            }
            self.publish_inner(incoming.meta, &incoming.content, false)?;
            return Ok((true, false));
        }
        let current = self.read(&incoming.meta.id)?;
        if current.meta.kind != incoming.meta.kind {
            return Err(cloud_error("invalid_sync_data", "同步修订不能改变文档类型"));
        }
        if let Ok(known) = self.read_revision(&incoming.meta.id, &incoming.meta.revision) {
            if known.meta != incoming.meta || known.content != incoming.content {
                return Err(cloud_error("invalid_sync_data", "相同修订标识对应不同内容"));
            }
            return Ok((false, false));
        }
        if protect_folder_delete
            && incoming.meta.kind == CloudDocumentKind::Folder
            && incoming.meta.deleted
        {
            return Ok((false, true));
        }
        if incoming.meta.base_revision.as_deref() == Some(&current.meta.revision) {
            self.publish_inner(incoming.meta, &incoming.content, false)?;
            return Ok((true, false));
        }
        if current.meta.base_revision.as_deref() == Some(&incoming.meta.revision) {
            return Ok((false, false));
        }
        // Both devices choose the same winner and the same loser-copy identity.
        // No shared remote head is overwritten, so a stale scan cannot lose data.
        let incoming_wins = incoming.meta.revision > current.meta.revision;
        let loser = if incoming_wins { &current } else { &incoming };
        let key = format!(
            "cloud-sync-conflict:{}:{}",
            loser.meta.id, loser.meta.revision
        );
        let stable_id = |key: &str| {
            let digest = Sha256::digest(key);
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&digest[..16]);
            uuid::Uuid::from_bytes(bytes).to_string()
        };
        let copy_id = stable_id(&key);
        let copy_path = if loser.meta.kind == CloudDocumentKind::Folder {
            self.root.join("folders").join(format!("{copy_id}.json"))
        } else {
            self.root.join("documents").join(&copy_id).join("meta.json")
        };
        ensure_safe_path(&copy_path)?;
        if copy_path.exists() {
            let saved = self.read(&copy_id)?;
            let expected_content = copy_content(loser.meta.kind, &copy_id, &loser.content)?;
            if saved.waiting_for_sync
                || saved.meta.copied_from.as_ref()
                    != Some(&CloudCopySource {
                        id: loser.meta.id.clone(),
                        revision: loser.meta.revision.clone(),
                    })
                || saved.content != expected_content
            {
                return Err(cloud_error(
                    "sync_conflict_changed",
                    "已有冲突副本被修改或尚未完整到齐，未覆盖当前文档",
                ));
            }
        } else {
            if self.catalog()?.len() >= MAX_ENTITIES {
                return Err(cloud_error(
                    "library_limit",
                    "文档库已满，无法保留同步冲突副本",
                ));
            }
            let mut meta = loser.meta.clone();
            meta.id = copy_id;
            meta.revision = stable_id(&format!("{key}:revision"));
            meta.base_revision = None;
            meta.name = format!(
                "{}（同步冲突 {}）",
                loser.meta.name.chars().take(120).collect::<String>(),
                &loser.meta.revision[..8]
            );
            meta.copied_from = Some(CloudCopySource {
                id: loser.meta.id.clone(),
                revision: loser.meta.revision.clone(),
            });
            meta.last_operation = None;
            meta.deleted = false;
            let content = copy_content(meta.kind, &meta.id, &loser.content)?;
            self.publish(meta, &content)?;
        }
        if incoming_wins {
            self.publish_inner(incoming.meta, &incoming.content, false)?;
        }
        Ok((incoming_wins, true))
    }

    pub(crate) fn has_sync_source(
        &self,
        source: &crate::modules::cloud_documents::sync_domain::RemoteRevision,
    ) -> AppResult<bool> {
        use crate::modules::cloud_documents::sync_domain::RemoteRevision;
        self.check()?;
        if self
            .read_revision(&source.id, &source.revision)
            .is_ok_and(|doc| RemoteRevision::from_meta(&doc.meta) == *source)
        {
            return Ok(true);
        }
        let stable_id = |key: &str| {
            let digest = Sha256::digest(key);
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&digest[..16]);
            uuid::Uuid::from_bytes(bytes).to_string()
        };
        let key = format!("cloud-sync-conflict:{}:{}", source.id, source.revision);
        let id = stable_id(&key);
        let revision = stable_id(&format!("{key}:revision"));
        Ok(self.read_revision(&id, &revision).is_ok_and(|doc| {
            doc.meta.copied_from
                == Some(CloudCopySource {
                    id: source.id.clone(),
                    revision: source.revision.clone(),
                })
                && (doc.meta.kind == CloudDocumentKind::Folder) == source.folder
        }))
    }

    fn ensure_capacity(&self, incoming: u64) -> AppResult<()> {
        let mut pending = vec![self.root.clone()];
        let mut bytes = incoming;
        let mut count = 0;
        while let Some(directory) = pending.pop() {
            self.check()?;
            ensure_safe_path(&directory)?;
            for entry in fs::read_dir(directory).map_err(io_error)? {
                self.check()?;
                count += 1;
                if count > MAX_FILES {
                    return Err(cloud_error(
                        "library_limit",
                        "历史文件数量已达上限，请先备份文档库",
                    ));
                }
                let entry = entry.map_err(io_error)?;
                let path = entry.path();
                ensure_safe_path(&path)?;
                let metadata = fs::symlink_metadata(&path).map_err(io_error)?;
                if metadata.is_dir() {
                    pending.push(path);
                } else {
                    bytes = bytes.saturating_add(metadata.len());
                }
                if bytes > MAX_LIBRARY_BYTES {
                    return Err(cloud_error(
                        "library_limit",
                        "文档库已达 1 GiB 上限，请先备份或换库",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn advance_revision(meta: &mut CloudDocumentMeta) {
    meta.last_operation = None;
    meta.base_revision = Some(meta.revision.clone());
    meta.revision = uuid::Uuid::new_v4().to_string();
    meta.updated_at = chrono::Utc::now().to_rfc3339();
}

fn check_expected(document: &CloudDocument, expected: &str) -> AppResult<()> {
    if document.waiting_for_sync {
        return Err(cloud_error(
            "incomplete_revision",
            "等待同步文件到齐，当前完整版本暂为只读",
        ));
    }
    if document.meta.revision != expected {
        return Err(cloud_error(
            "revision_conflict",
            "文档已有新修订，当前修改未被覆盖",
        ));
    }
    Ok(())
}

fn check_name_collision(
    catalog: &[CloudDocumentMeta],
    own: Option<&str>,
    parent: Option<&str>,
    name: &str,
) -> AppResult<()> {
    if catalog.iter().any(|meta| {
        !meta.deleted
            && Some(meta.id.as_str()) != own
            && meta.parent_id.as_deref() == parent
            && meta.name.to_lowercase() == name.to_lowercase()
    }) {
        return Err(cloud_error("name_conflict", "同一目录已有同名项目"));
    }
    Ok(())
}

fn payload_name(kind: CloudDocumentKind) -> &'static str {
    match kind {
        CloudDocumentKind::Markdown => "content.md",
        CloudDocumentKind::Board => "board.drawnix",
        CloudDocumentKind::Sheet => "workbook.json",
        CloudDocumentKind::Document => "document.json",
        CloudDocumentKind::Slides => "slides.json",
        CloudDocumentKind::Binary => "content.bin",
        _ => "content.txt",
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn io_error(_: impl std::fmt::Display) -> crate::error::AppErrorDto {
    cloud_error("io", "无法读写文档库，请检查目录权限、磁盘空间及文件占用")
}

pub(crate) fn ensure_safe_path(path: &Path) -> AppResult<()> {
    if !path.is_absolute()
        || crate::modules::windows_path::is_unc_path(path)
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(cloud_error(
            "invalid_path",
            "文档库必须是本机绝对路径，不支持 UNC 或越界路径",
        ));
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if is_reparse(&metadata) => {
                return Err(cloud_error(
                    "unsafe_path",
                    "文档库不能经过符号链接或重解析点",
                ));
            }
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(io_error(error)),
        }
    }
    Ok(())
}
#[cfg(windows)]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x0400 != 0
}
#[cfg(not(windows))]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn read_bounded(path: &Path, limit: usize) -> AppResult<Vec<u8>> {
    ensure_safe_path(path)?;
    let file = File::open(path).map_err(io_error)?;
    if file.metadata().map_err(io_error)?.len() > limit as u64 {
        return Err(cloud_error("content_too_large", "文档文件超过大小限制"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > limit {
        return Err(cloud_error("content_too_large", "文档文件超过大小限制"));
    }
    Ok(bytes)
}
fn read_json<T: DeserializeOwned>(path: &Path) -> AppResult<T> {
    serde_json::from_slice(&read_bounded(path, MAX_MANIFEST_BYTES)?)
        .map_err(|_| cloud_error("invalid_manifest", "文档元数据格式无效，未修改原文件"))
}
fn write_new(path: &Path, bytes: &[u8]) -> AppResult<()> {
    ensure_safe_path(path)?;
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    file.sync_all().map_err(io_error)
}
pub(crate) fn atomic_json(path: &Path, value: &impl Serialize) -> AppResult<()> {
    ensure_safe_path(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| cloud_error("invalid_path", "保存位置无效"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
    serde_json::to_writer(temporary.as_file_mut(), value).map_err(io_error)?;
    temporary.as_file().sync_all().map_err(io_error)?;
    ensure_safe_path(path)?;
    // tempfile uses atomic replacement on Windows as well as Unix. Never remove
    // the old head first: a sharing violation must leave it readable.
    temporary.persist(path).map_err(io_error)?;
    // The publication has succeeded. Directory fsync is best effort afterwards;
    // reporting a failed save here would invite a stale retry after a commit.
    let _ = sync_directory(parent);
    Ok(())
}
#[cfg(unix)]
fn sync_directory(path: &Path) -> AppResult<()> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(io_error)
}
#[cfg(not(unix))]
fn sync_directory(_: &Path) -> AppResult<()> {
    Ok(())
}

#[cfg(test)]
mod tests;

mod batch;
