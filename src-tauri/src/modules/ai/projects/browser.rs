use super::{Directory, invalid_directory};
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_scope_repository::BoundDirectory;
use base64::Engine;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{fs, io::Read, path::Path};

const MAX_ENTRIES: usize = 5_000;
const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SPREADSHEET_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiProjectPathRequest {
    pub project_id: String,
    pub relative_path: Vec<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProjectFileEntry {
    pub name: String,
    pub kind: AiProjectFileKind,
}

#[derive(Serialize, Type, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum AiProjectFileKind {
    Directory,
    File,
    Unavailable,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum AiProjectFileContent {
    Text { content: String },
    Markdown { content: String },
    Spreadsheet { content: String },
}

fn open_root(binding: &BoundDirectory) -> AppResult<Directory> {
    let root = Directory::open_for_browsing(Path::new(&binding.path))?;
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
        Directory::open_for_browsing(&directory.path.join(part))
    })
}

fn valid_component(name: &str) -> bool {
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
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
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
        entries.push(AiProjectFileEntry {
            name: name.to_owned(),
            kind,
        });
    }
    entries.sort_unstable_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(entries)
}

pub(in crate::modules::ai) fn open_reply_file(
    binding: &BoundDirectory,
    parts: &[String],
    target: crate::modules::ai::message_links::ReplyFileTarget,
) -> AppResult<()> {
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
    if matches!(target, ReplyFileTarget::DefaultApp) && !preview_extension(name) {
        return Err(AppErrorDto::new(
            "ai.reply_file_unsupported",
            "此类型不能直接预览，请在 AI 通用设置中选择 File Explorer 定位文件",
        ));
    }
    #[cfg(windows)]
    return crate::infrastructure::platform::windows::file_shell::open_reply_file(
        &directory.path.join(name),
        matches!(target, ReplyFileTarget::FileExplorer),
    );
    #[cfg(not(windows))]
    Err(AppErrorDto::new(
        "ai.reply_file_unsupported",
        "仅 Windows 桌面端支持打开文件",
    ))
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
    if matches!(extension.as_str(), "md" | "markdown" | "mdown" | "mkd") {
        Ok(AiProjectFileContent::Markdown { content })
    } else {
        Ok(AiProjectFileContent::Text { content })
    }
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
        let source = read(&scope, &["src".into(), "main.ts".into()]).unwrap();
        assert!(
            matches!(source, AiProjectFileContent::Text { content } if content == "export {};")
        );
        let markdown = read(&scope, &["README.md".into()]).unwrap();
        assert!(
            matches!(markdown, AiProjectFileContent::Markdown { content } if content == "# 项目")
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
