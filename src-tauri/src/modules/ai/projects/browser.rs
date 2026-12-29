use super::{Directory, invalid_directory};
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_scope_repository::BoundDirectory;
use base64::Engine;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{fs, io::Read, path::Path};

#[derive(Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AiFileSource {
    Project {
        project_id: String,
        relative_path: Vec<String>,
    },
    Reply {
        conversation_id: String,
        path: String,
    },
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveAiFileSourceRequest {
    pub source: AiFileSource,
    pub expected_revision: String,
    pub content: String,
}

#[derive(Serialize, Type)]
pub struct AiReplyPreview {
    pub preview: crate::contracts::FilePreview,
    pub revision: Option<String>,
}

const MAX_ENTRIES: usize = 5_000;
const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SPREADSHEET_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiProjectPathRequest {
    pub project_id: String,
    pub relative_path: Vec<String>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProjectFileEntry {
    pub name: String,
    pub kind: AiProjectFileKind,
}

#[derive(Debug, Serialize, Type, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum AiProjectFileKind {
    Directory,
    File,
    Unavailable,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum AiProjectFileContent {
    Text { content: String, revision: String },
    Markdown { content: String, revision: String },
    Spreadsheet { content: String },
    Pdf { content: String },
}

fn open_root(binding: &BoundDirectory) -> AppResult<Directory> {
    let root = Directory::open(Path::new(&binding.path))?;
    match binding.identity.as_deref() {
        Some(identity) if root.identity()? == identity => {}
        Some(_) => return Err(invalid_directory()),
        None => root.verify_owner(&binding.group_id)?,
    }
    Ok(root)
}

pub(in crate::modules::ai) fn verify_root(binding: &BoundDirectory) -> AppResult<()> {
    open_root(binding).map(drop)
}

fn open_directory(root: Directory, parts: &[String]) -> AppResult<Directory> {
    parts.iter().try_fold(root, |directory, part| {
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{Mode, OFlags, openat};
            let handle = openat(
                &directory.handle,
                part.as_str(),
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| invalid_directory())?;
            Ok(Directory {
                path: directory.path.join(part),
                handle: handle.into(),
            })
        }
        #[cfg(windows)]
        {
            use crate::infrastructure::platform::windows::ai_project_files::pin_directory;
            let mut directory = directory;
            directory.path.push(part);
            directory
                ._ancestors
                .push(pin_directory(&directory.path).map_err(|_| invalid_directory())?);
            Ok(directory)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        Directory::open(&directory.path.join(part))
    })
}


/// A preview can read its entry and, when requested, ordinary web assets
/// in the same output directory. Keep the project's identity across requests.
pub(in crate::modules::ai) struct PreviewDirectory {
    binding: BoundDirectory,
    parent: Vec<String>,
    entry: String,
    assets: bool,
}

impl PreviewDirectory {
    pub(in crate::modules::ai) fn open(
        project: &super::ProjectRun,
        path: &str,
        assets: bool,
    ) -> AppResult<Self> {
        let path = path.strip_prefix("/project/").or_else(|| path.strip_prefix("./")).unwrap_or(path);
        let mut parent: Vec<_> = path.split('/').map(str::to_owned).collect();
        preview_path(&parent)?;
        let entry = parent.pop().ok_or_else(preview_error)?;
        if web_asset_type(&entry) != Some("text/html; charset=utf-8") || (assets && parent.is_empty()) {
            return Err(preview_error());
        }
        let directory = Self {
            binding: BoundDirectory {
                group_id: String::new(),
                path: project.directory().to_str().ok_or_else(preview_error)?.into(),
                identity: Some(project.memory_identity()?),
            },
            parent,
            entry,
            assets,
        };
        directory.file(&[])?;
        Ok(directory)
    }

    pub(in crate::modules::ai) fn same_source(&self, other: &Self) -> bool {
        self.binding == other.binding && self.parent == other.parent && self.entry == other.entry
            && self.assets == other.assets
    }

    pub(in crate::modules::ai) fn file(&self, path: &[String]) -> AppResult<(fs::File, u64, &'static str)> {
        if !path.is_empty() && !self.assets {
            return Err(preview_error());
        }
        preview_path(path)?;
        let mut parent = self.parent.clone();
        let name = if let Some((file, subfolders)) = path.split_last() {
            parent.extend_from_slice(subfolders);
            file
        } else {
            &self.entry
        };
        preview_path(&parent)?;
        let kind = web_asset_type(name).ok_or_else(preview_error)?;
        let directory = open_directory(open_root(&self.binding)?, &parent)?;
        let file = directory.open_verified_input(name, u64::MAX, true)?.ok_or_else(preview_error)?;
        let length = file.metadata().map_err(|_| preview_error())?.len();
        Ok((file, length, kind))
    }
}

fn preview_path(parts: &[String]) -> AppResult<()> {
    validate_path(parts)?;
    if parts.iter().any(|part| part.starts_with('.')) {
        return Err(preview_error());
    }
    Ok(())
}

fn preview_error() -> AppErrorDto {
    AppErrorDto::new("ai.web_preview_file_invalid", "请选择已提交的 HTML 预览入口，资源目录必须位于项目子目录")
}

fn web_asset_type(path: &str) -> Option<&'static str> {
    Some(match Path::new(path).extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "vtt" => "text/vtt; charset=utf-8",
        _ => return None,
    })
}

pub(in crate::modules::ai) fn valid_component(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !super::reserved_windows_name(name)
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '"' | '<' | '>' | '|' | '*' | '?'
                )
        })
}

pub(in crate::modules::ai) fn validate_path(parts: &[String]) -> AppResult<()> {
    if parts.len() > 64
        || parts
            .iter()
            .any(|part| part.len() > 1024 || !valid_component(part))
    {
        return Err(AppErrorDto::new(
            "ai.project_path_invalid",
            "项目相对路径无效",
        ));
    }
    Ok(())
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum AiProjectSearchHit {
    Match {
        name: String,
        line: u32,
        excerpt: String,
    },
    Skipped {
        name: String,
    },
}

// Each batch holds one pinned directory. Only return the first matching line per
// file, never the complete file or a path supplied by a different project.
pub(in crate::modules::ai) fn search(
    binding: &BoundDirectory,
    parts: &[String],
    names: &[String],
    term: &str,
) -> AppResult<Vec<AiProjectSearchHit>> {
    if names.len() > 32 || term.is_empty() {
        return Err(AppErrorDto::new(
            "ai.project_search_invalid",
            "搜索条件或文件批次无效",
        ));
    }
    let directory = open_directory(open_root(binding)?, parts)?;
    let needle = term.to_lowercase();
    let mut hits = Vec::new();
    let mut path = parts.to_vec();
    for name in names {
        path.push(name.clone());
        validate_path(&path)?;
        path.pop();
        let read_text = || -> Option<String> {
            let file = directory.open_input(name).ok()?;
            let meta = file.metadata().ok()?;
            if !meta.is_file() || meta.len() > MAX_TEXT_BYTES {
                return None;
            }
            let mut text = String::new();
            file.take(MAX_TEXT_BYTES + 1)
                .read_to_string(&mut text)
                .ok()?;
            (text.len() as u64 <= MAX_TEXT_BYTES && !text.contains('\0')).then_some(text)
        };
        let Some(text) = read_text() else {
            hits.push(AiProjectSearchHit::Skipped { name: name.clone() });
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            if let Some(pos) = lower.find(&needle) {
                let start = lower[..pos].chars().count().saturating_sub(36);
                let excerpt = line.chars().skip(start).take(160).collect();
                hits.push(AiProjectSearchHit::Match {
                    name: name.clone(),
                    line: index as u32 + 1,
                    excerpt,
                });
                break;
            }
        }
    }
    Ok(hits)
}

fn directory_entry(item: fs::DirEntry) -> Option<AiProjectFileEntry> {
    let name = item.file_name();
    let name = name.to_str()?;
    let kind = match item.metadata() {
        Ok(metadata) if valid_component(name) => {
            #[cfg(windows)]
            let linked = {
                use std::os::windows::fs::MetadataExt;
                use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            };
            #[cfg(not(windows))]
            let linked = metadata.file_type().is_symlink();
            if linked {
                AiProjectFileKind::Unavailable
            } else if metadata.is_dir() {
                AiProjectFileKind::Directory
            } else if metadata.is_file() {
                AiProjectFileKind::File
            } else {
                AiProjectFileKind::Unavailable
            }
        }
        _ => AiProjectFileKind::Unavailable,
    };
    Some(AiProjectFileEntry {
        name: name.to_owned(),
        kind,
    })
}

pub(in crate::modules::ai) fn team_page(
    binding: &BoundDirectory,
    parts: &[String],
    after: Option<&str>,
    cancel: &tokio_util::sync::CancellationToken,
) -> AppResult<(Vec<AiProjectFileEntry>, Option<String>)> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    const PAGE: usize = 128; // Transport and in-memory page size, never a directory limit.
    validate_path(parts)?;
    let directory = open_directory(open_root(binding)?, parts)?;
    let read_error = || AppErrorDto::new("ai.project_list_failed", "无法读取项目目录");
    let changed = || AppErrorDto::new("ai.team_file_changed", "项目目录已变化，请刷新列表");
    let stamp = || {
        fs::metadata(directory.base())
            .and_then(|meta| meta.modified())
            .map_err(|_| read_error())
    };
    let before = stamp()?;
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(&(binding, parts)).map_err(|_| read_error())?);
    digest.update(format!("{before:?}"));
    let prefix = format!("{:x}:", digest.finalize());
    let cursor = after
        .map(|token| token.strip_prefix(&prefix).ok_or_else(changed))
        .transpose()?;
    let mut entries = BTreeMap::new();
    let mut more = false;
    for item in fs::read_dir(directory.base()).map_err(|_| read_error())? {
        if cancel.is_cancelled() {
            return Err(AppErrorDto::new("ai.cancelled", "已停止读取项目目录"));
        }
        let Some(entry) = directory_entry(item.map_err(|_| read_error())?) else {
            continue;
        };
        let class = match entry.kind {
            AiProjectFileKind::Directory => '0',
            AiProjectFileKind::File => '1',
            AiProjectFileKind::Unavailable => '2',
        };
        let key = format!("{class}{}", entry.name);
        if cursor.is_some_and(|old| key.as_str() <= old) {
            continue;
        }
        entries.insert(key, entry);
        if entries.len() > PAGE {
            entries.pop_last();
            more = true;
        }
    }
    if stamp()? != before {
        return Err(changed());
    }
    let next = entries
        .last_key_value()
        .filter(|_| more)
        .map(|(key, _)| format!("{prefix}{key}"));
    Ok((entries.into_values().collect(), next))
}

pub(in crate::modules::ai) fn list(
    binding: &BoundDirectory,
    parts: &[String],
) -> AppResult<Vec<AiProjectFileEntry>> {
    let directory = open_directory(open_root(binding)?, parts)?;
    let read_error = || AppErrorDto::new("ai.project_list_failed", "无法读取项目目录");
    let items = fs::read_dir(directory.base()).map_err(|_| read_error())?;
    let mut entries = Vec::new();
    for (index, item) in items.enumerate() {
        if index == MAX_ENTRIES {
            return Err(AppErrorDto::new(
                "ai.project_entry_limit",
                "该目录超过 5000 项",
            ));
        }
        let item = item.map_err(|_| read_error())?;
        if let Some(entry) = directory_entry(item) {
            entries.push(entry);
        }
    }
    entries.sort_unstable_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(entries)
}

pub(in crate::modules::ai) fn reply_file_exists(
    binding: &BoundDirectory,
    parts: &[String],
) -> bool {
    if validate_path(parts).is_err() {
        return false;
    }
    let Some((name, parents)) = parts.split_last() else {
        return false;
    };
    open_root(binding)
        .and_then(|root| open_directory(root, parents))
        .ok()
        .and_then(|directory| directory.open_input(name).ok())
        .and_then(|file| file.metadata().ok())
        .is_some_and(|meta| meta.is_file())
}

pub(in crate::modules::ai) fn open_reply_file(
    binding: &BoundDirectory,
    parts: &[String],
    target: crate::modules::ai::message_links::ReplyFileTarget,
) -> AppResult<Option<AiReplyPreview>> {
    use crate::modules::ai::message_links::{ReplyFileTarget, preview_extension};
    validate_path(parts)?;
    let (name, parents) = parts.split_last().ok_or_else(invalid_directory)?;
    let directory = open_directory(open_root(binding)?, parents)?;
    let denied = || {
        AppErrorDto::new(
            "ai.reply_file_unavailable",
            "文件不存在、已移动或不是可访问的普通文件",
        )
    };
    let file = directory.open_input(name).map_err(|_| denied())?;
    if !file.metadata().map_err(|_| denied())?.is_file() {
        return Err(denied());
    }
    if matches!(target, ReplyFileTarget::Preview) {
        let preview = crate::modules::file_browser::FileBrowserService::preview_scoped_file(
            Path::new(name),
            file,
        )?;
        let revision = preview
            .text
            .as_deref()
            .filter(|_| {
                !preview.truncated
                    && preview.kind == crate::contracts::FilePreviewKind::Text
                    && matches!(
                        name.rsplit_once('.')
                            .map(|(_, ext)| ext.to_ascii_lowercase())
                            .as_deref(),
                        Some("html" | "htm" | "md" | "markdown" | "mdown" | "mkd")
                    )
            })
            .map(|content| source_revision(binding, parts, content));
        return Ok(Some(AiReplyPreview { preview, revision }));
    }
    if matches!(target, ReplyFileTarget::DefaultApp) && !preview_extension(name) {
        return Err(AppErrorDto::new(
            "ai.reply_file_unsupported",
            "此类型不能用默认应用打开，请在右键菜单中选择「在资源管理器中打开」",
        ));
    }
    #[cfg(windows)]
    return crate::infrastructure::platform::windows::file_shell::open_reply_file(
        &directory.path.join(name),
        matches!(target, ReplyFileTarget::FileExplorer),
    )
    .map(|()| None);
    #[cfg(not(windows))]
    Err(AppErrorDto::new(
        "ai.reply_file_unsupported",
        "仅 Windows 桌面端支持打开文件",
    ))
}

pub(in crate::modules::ai) fn open_attachment(
    binding: &BoundDirectory,
    parts: &[String],
) -> AppResult<fs::File> {
    validate_path(parts)?;
    let (name, parents) = parts.split_last().ok_or_else(invalid_directory)?;
    let directory = open_directory(open_root(binding)?, parents)?;
    let failed = || AppErrorDto::new("ai.project_read_failed", "无法读取所选项目文件");
    let file = directory.open_input(name).map_err(|_| failed())?;
    if !file.metadata().map_err(|_| failed())?.is_file() {
        return Err(failed());
    }
    Ok(file)
}

pub(in crate::modules::ai) fn attachment_bytes(
    binding: &BoundDirectory,
    parts: &[String],
) -> AppResult<String> {
    let file = open_attachment(binding, parts)?;
    let name = parts.last().ok_or_else(invalid_directory)?;
    let failed = || AppErrorDto::new("ai.project_read_failed", "无法读取拖入的文件");
    let meta = file.metadata().map_err(|_| failed())?;
    use crate::modules::ai::attachments::{FILE_BYTES, PAYLOAD_BYTES};
    let image = matches!(
        name.rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif"
    );
    let limit = if image {
        PAYLOAD_BYTES / 4 * 3
    } else {
        FILE_BYTES - 1
    } as u64;
    let too_large = || AppErrorDto::new("ai.attachment_too_large", "文件超过聊天附件预算");
    if meta.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failed())?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

pub(in crate::modules::ai) fn read(
    binding: &BoundDirectory,
    parts: &[String],
) -> AppResult<AiProjectFileContent> {
    let (name, parents) = parts.split_last().ok_or_else(invalid_directory)?;
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let spreadsheet = matches!(
        extension.as_str(),
        "csv" | "tsv" | "xls" | "xlsx" | "xlsm" | "xlsb" | "ods"
    );
    let limit = if spreadsheet {
        MAX_SPREADSHEET_BYTES
    } else {
        MAX_TEXT_BYTES
    };
    let directory = open_directory(open_root(binding)?, parents)?;
    let read_error = || {
        AppErrorDto::new(
            "ai.project_read_failed",
            "无法读取文件，或此文件不是普通文件",
        )
    };
    let too_large = || {
        AppErrorDto::new(
            "ai.project_preview_limit",
            format!("文件超过 {} MiB 的预览上限", limit / (1024 * 1024)),
        )
    };
    let file = directory.open_input(name).map_err(|_| read_error())?;
    if extension == "pdf" {
        let preview = crate::modules::file_browser::FileBrowserService::preview_scoped_file(
            Path::new(name),
            file,
        )?;
        return Ok(AiProjectFileContent::Pdf {
            content: preview.data_url.ok_or_else(read_error)?,
        });
    }
    let metadata = file.metadata().map_err(|_| read_error())?;
    if !metadata.is_file() {
        return Err(read_error());
    }
    if metadata.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| read_error())?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    if spreadsheet {
        return Ok(AiProjectFileContent::Spreadsheet {
            content: base64::engine::general_purpose::STANDARD.encode(bytes),
        });
    }
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        bytes.drain(..3);
    }
    let unsupported = || {
        AppErrorDto::new(
            "ai.project_preview_unsupported",
            "此格式无法预览，文本文件需使用 UTF-8 编码",
        )
    };
    if bytes.contains(&0) {
        return Err(unsupported());
    }
    let content = String::from_utf8(bytes).map_err(|_| unsupported())?;
    let revision = source_revision(binding, parts, &content);
    if matches!(extension.as_str(), "md" | "markdown" | "mdown" | "mkd") {
        Ok(AiProjectFileContent::Markdown { content, revision })
    } else {
        Ok(AiProjectFileContent::Text { content, revision })
    }
}

// Issue revisions only for complete source reads. A re-bound directory invalidates old drafts.
fn source_revision(binding: &BoundDirectory, parts: &[String], content: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::sync::LazyLock;
    static SESSION: LazyLock<uuid::Uuid> = LazyLock::new(uuid::Uuid::new_v4);
    let mut hash = Sha256::new();
    hash.update(SESSION.as_bytes());
    for field in [
        &binding.group_id,
        &binding.path,
        binding.identity.as_ref().unwrap_or(&binding.path),
    ]
    .into_iter()
    .chain(parts)
    {
        hash.update(field.as_bytes());
        hash.update([0]);
    }
    hash.update(content.as_bytes());
    format!("{:x}", hash.finalize())
}

pub(in crate::modules::ai) fn save(
    binding: &BoundDirectory,
    parts: &[String],
    expected: &str,
    content: &str,
) -> AppResult<String> {
    use std::io::{Seek, Write};
    validate_path(parts)?;
    let (name, parents) = parts.split_last().ok_or_else(invalid_directory)?;
    if name.eq_ignore_ascii_case(super::MARKER) {
        return Err(AppErrorDto::new(
            "ai.project_marker_readonly",
            "项目目录标识文件为只读",
        ));
    }
    let directory = open_directory(open_root(binding)?, parents)?;
    let failed = || {
        AppErrorDto::new(
            "ai.project_save_failed",
            "无法保存文件，请检查权限或文件占用情况",
        )
    };
    let conflict = || {
        AppErrorDto::new(
            "ai.project_save_conflict",
            "文件或项目目录已变化，请保留修改并重新打开文件",
        )
    };
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    // Verify and write the very same existing handle, preserving ACLs and WSL mode bits.
    let mut file = options
        .open(directory.base().join(name))
        .map_err(|_| failed())?;
    let meta = file.metadata().map_err(|_| failed())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || !crate::infrastructure::platform::windows::ai_project_files::single_link(&file)
                .map_err(|_| failed())?
        {
            return Err(failed());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(failed());
        }
        file.try_lock().map_err(|_| failed())?;
    }
    if !meta.is_file() || meta.len() > MAX_TEXT_BYTES {
        return Err(conflict());
    }
    let mut original = Vec::new();
    (&file)
        .take(MAX_TEXT_BYTES + 1)
        .read_to_end(&mut original)
        .map_err(|_| failed())?;
    let bom = b"\xef\xbb\xbf";
    let source = original.strip_prefix(bom).unwrap_or(&original);
    if original.len() as u64 > MAX_TEXT_BYTES
        || source.contains(&0)
        || source_revision(
            binding,
            parts,
            std::str::from_utf8(source).map_err(|_| conflict())?,
        ) != expected
    {
        return Err(conflict());
    }
    let prefix = &original[..original.len() - source.len()];
    if content.contains('\0') || (content.len() + prefix.len()) as u64 > MAX_TEXT_BYTES {
        return Err(AppErrorDto::new(
            "ai.project_source_invalid",
            "仅可保存不含空字符且不超过 4 MiB 的 UTF-8 文本",
        ));
    }
    let mut write = |prefix: &[u8], bytes: &[u8]| -> std::io::Result<()> {
        file.rewind()?;
        file.write_all(prefix)?;
        file.write_all(bytes)?;
        file.set_len((prefix.len() + bytes.len()) as u64)?;
        file.sync_all()
    };
    if write(prefix, content.as_bytes()).is_err() {
        if write(&[], &original).is_err() {
            return Err(AppErrorDto::new(
                "ai.project_restore_failed",
                "保存失败且未能恢复原文件，请保留草稿并检查磁盘",
            ));
        }
        return Err(failed());
    }
    Ok(source_revision(binding, parts, content))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(path: &Path) -> BoundDirectory {
        let directory = super::super::Selection::open_project(path).unwrap();
        BoundDirectory {
            path: directory.path,
            identity: Some(directory.identity),
            group_id: "project".into(),
        }
    }

    #[test]
    fn protected_marker_and_incomplete_reply_previews_are_read_only() {
        use crate::modules::ai::message_links::ReplyFileTarget;
        let dir = tempfile::tempdir().unwrap();
        let root = binding(dir.path());
        let marker = [super::super::MARKER.to_string()];
        fs::write(dir.path().join(&marker[0]), "project").unwrap();
        let revision = source_revision(&root, &marker, "project");
        assert!(save(&root, &marker, &revision, "changed").is_err());
        for (name, length) in [("notes.txt", 10), ("report.md", MAX_TEXT_BYTES + 1)] {
            fs::write(dir.path().join(name), vec![b'a'; length as usize]).unwrap();
            let file = open_reply_file(&root, &[name.into()], ReplyFileTarget::Preview)
                .unwrap()
                .unwrap();
            assert!(file.revision.is_none());
        }
    }

    #[test]
    fn save_checks_scope_and_revision_preserving_bom_and_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let root = binding(dir.path());
        let parts = ["notes.md".to_string()];
        let path = dir.path().join("notes.md");
        fs::write(&path, "\u{feff}# before\r\n").unwrap();
        let AiProjectFileContent::Markdown { revision, .. } = read(&root, &parts).unwrap() else {
            panic!()
        };
        let new = save(&root, &parts, &revision, "# after\r\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "\u{feff}# after\r\n");
        assert!(save(&root, &parts, &revision, "stale").is_err());
        assert!(save(&root, &parts, &new, "bad\0").is_err());
        assert!(save(&root, &["../notes.md".into()], &new, "bad").is_err());
        assert!(save(&root, &parts, &new, &"x".repeat(MAX_TEXT_BYTES as usize)).is_err());
        fs::write(&path, "external").unwrap();
        assert!(save(&root, &parts, &new, "stale").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "external");
    }

    #[test]
    fn reply_revision_only_edits_the_authorized_source() {
        use crate::modules::ai::message_links::ReplyFileTarget;
        let dir = tempfile::tempdir().unwrap();
        let root = binding(dir.path());
        let parts = ["index.html".to_string()];
        let path = dir.path().join("index.html");
        fs::write(&path, "old").unwrap();
        fs::write(dir.path().join("other.html"), "old").unwrap();
        let revision = open_reply_file(&root, &parts, ReplyFileTarget::Preview)
            .unwrap()
            .unwrap()
            .revision
            .unwrap();
        assert!(save(&root, &["other.html".into()], &revision, "bad").is_err());
        let next = save(&root, &parts, &revision, "new").unwrap();
        let latest = save(&root, &parts, &next, "").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"");
        fs::hard_link(&path, dir.path().join("link.html")).unwrap();
        assert!(save(&root, &parts, &latest, "bad").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"");
    }

    #[test]
    fn reply_preview_reads_only_pinned_regular_files() {
        use crate::contracts::FilePreviewKind;
        use crate::modules::ai::message_links::ReplyFileTarget;
        let dir = tempfile::tempdir().unwrap();
        let root = binding(dir.path());
        let preview = |name: &str| {
            open_reply_file(&root, &[name.into()], ReplyFileTarget::Preview)
                .map(|result| result.map(|r| r.preview))
        };
        fs::write(dir.path().join("sample.py"), "print('你好')").unwrap();
        assert!(reply_file_exists(&root, &["sample.py".into()]));
        assert!(!reply_file_exists(&root, &["missing.py".into()]));
        assert!(!reply_file_exists(
            &root,
            &["..".into(), "sample.py".into()]
        ));
        let text = preview("sample.py").unwrap().unwrap();
        assert_eq!(text.kind, FilePreviewKind::Text);
        assert_eq!(text.text.as_deref(), Some("print('你好')"));
        for (name, kind) in [
            ("page.pdf", FilePreviewKind::Pdf),
            ("image.png", FilePreviewKind::Image),
            ("voice.wav", FilePreviewKind::Audio),
            ("clip.mp4", FilePreviewKind::Video),
        ] {
            fs::write(dir.path().join(name), b"sample").unwrap();
            let data = preview(name).unwrap().unwrap();
            assert_eq!(data.kind, kind);
            assert!(data.data_url.unwrap().ends_with(";base64,c2FtcGxl"));
        }
        fs::write(
            dir.path().join("test.xlsx"),
            include_bytes!("../../../../../test/fixtures/cloud-documents/spreadsheets/sample.xlsx"),
        )
        .unwrap();
        assert_eq!(
            preview("test.xlsx").unwrap().unwrap().kind,
            FilePreviewKind::Spreadsheet
        );
        assert!(preview("../outside.txt").is_err());
        assert!(preview("absent.txt").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("sample.py"), dir.path().join("link.py"))
                .unwrap();
            assert!(preview("link.py").is_err());
        }
    }

    #[test]
    fn search_matches_utf8_in_scope_and_reports_unreadable_files() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.md"), "intro\r\n项目Title").unwrap();
        fs::write(root.path().join("b.bin"), [0, 1]).unwrap();
        let scope = binding(root.path());
        let names = ["a.md".into(), "b.bin".into()];
        let hits = search(&scope, &[], &names, "项目title").unwrap();
        assert!(
            matches!(&hits[0], AiProjectSearchHit::Match { line: 2, excerpt, .. } if excerpt == "项目Title")
        );
        assert!(matches!(&hits[1], AiProjectSearchHit::Skipped { .. }));
        assert!(search(&scope, &[], &["../escape".into()], "title").is_err());
        assert!(search(&scope, &[], &names, "").is_err());
    }

    #[test]
    fn lists_and_reads_selected_text_markdown_and_spreadsheets() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(root.path().join("src/main.ts"), "export {};").unwrap();
        fs::write(root.path().join("README.md"), "# 项目").unwrap();
        fs::write(root.path().join("表格.csv"), "id,value\n1,7").unwrap();
        fs::write(
            root.path().join("表格.xlsx"),
            include_bytes!("../../../../../test/fixtures/cloud-documents/spreadsheets/sample.xlsx"),
        )
        .unwrap();

        let scope = binding(root.path());
        let listing = list(&scope, &[]).unwrap();
        assert_eq!(listing.len(), 4);
        assert_eq!(listing[0].name, "src");
        assert!(matches!(&listing[0].kind, AiProjectFileKind::Directory));
        let pdf = b"%PDF-1.7\n\xff\x00\n%%EOF";
        fs::write(root.path().join("src/报告.PDF"), pdf).unwrap();
        assert_eq!(
            attachment_bytes(&scope, &["src".into(), "报告.PDF".into()]).unwrap(),
            base64::engine::general_purpose::STANDARD.encode(pdf)
        );
        assert!(attachment_bytes(&scope, &["..".into(), "报告.PDF".into()]).is_err());
        assert!(attachment_bytes(&scope, &["src".into()]).is_err());
        let document = read(&scope, &["src".into(), "报告.PDF".into()]).unwrap();
        assert!(matches!(document, AiProjectFileContent::Pdf { content }
            if content == format!("data:application/pdf;base64,{}", base64::engine::general_purpose::STANDARD.encode(pdf))));
        let source = read(&scope, &["src".into(), "main.ts".into()]).unwrap();
        assert!(
            matches!(source, AiProjectFileContent::Text { content, .. } if content == "export {};")
        );
        let markdown = read(&scope, &["README.md".into()]).unwrap();
        assert!(
            matches!(markdown, AiProjectFileContent::Markdown { content, .. } if content == "# 项目")
        );
        for file in ["表格.csv", "表格.xlsx"] {
            let spreadsheet = read(&scope, &[file.into()]).unwrap();
            assert!(
                matches!(spreadsheet, AiProjectFileContent::Spreadsheet { content } if !content.is_empty())
            );
        }
    }

    #[test]
    fn rejects_unsafe_components_and_replaced_roots() {
        for name in ["..", "C:", "/home", "x/y", r"x\y", "NUL.txt", "trailing."] {
            assert!(validate_path(&[name.into()]).is_err(), "{name}");
        }
        let first = tempfile::tempdir().unwrap();
        let replacement = tempfile::tempdir().unwrap();
        let mut scope = binding(first.path());
        scope.path = replacement.path().to_string_lossy().into_owned();
        assert!(list(&scope, &[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn does_not_traverse_symlinks_even_when_they_point_at_regular_files() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "outside").unwrap();
        symlink(outside.path(), root.path().join("junction")).unwrap();
        symlink(
            outside.path().join("secret.txt"),
            root.path().join("link.txt"),
        )
        .unwrap();
        let scope = binding(root.path());
        assert!(
            list(&scope, &[])
                .unwrap()
                .iter()
                .all(|entry| entry.kind == AiProjectFileKind::Unavailable)
        );
        assert!(list(&scope, &["junction".into()]).is_err());
        assert!(read(&scope, &["link.txt".into()]).is_err());
    }
}
