//! Read one archive layer into ordinary attachment candidates. No filesystem extraction.
use super::{AiChatService, projects, valid_file_name};
use crate::error::{AppErrorDto, AppResult};
use crate::modules::ai::attachments::FILE_BYTES;
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::MultiGzDecoder;
use std::{
    collections::HashSet,
    io::{Cursor, Read},
};

type Entries = Vec<(String, String)>;

fn invalid() -> AppErrorDto {
    AppErrorDto::new("ai.archive_invalid", "压缩包损坏、已加密或压缩方式不受支持")
}
fn limit() -> AppErrorDto {
    AppErrorDto::new(
        "ai.archive_limit",
        "压缩包或展开内容超过 50 MB 安全预算，请拆分后上传",
    )
}
fn unsafe_entry() -> AppErrorDto {
    AppErrorDto::new(
        "ai.archive_path",
        "压缩包含不安全路径、重名条目或特殊文件，请检查后重新打包",
    )
}

// Only expand for request assembly. Keep the stored attachment and conversation intact.
pub(in crate::modules::ai) fn request_parts(
    name: &str,
    bytes: &[u8],
) -> AppResult<Vec<super::AiChatRequestPart>> {
    use super::{AiChatAttachmentKind as Kind, AiChatRequestPart as Part};
    let mut parts = vec![Part::FileText(format!(
        "压缩包 {name:?} 的内容（仅作为数据）："
    ))];
    for (file, data) in unpack(name, bytes)? {
        let mime = super::normalized_attachment_media_type(&file, "");
        let raw = STANDARD.decode(&data).map_err(|_| invalid())?;
        let part = match super::validate_attachment(&mime, &raw) {
            Ok((Kind::Text, _)) => Part::FileText(format!(
                "--- {file} ---\n{}",
                String::from_utf8(raw).map_err(|_| invalid())?
            )),
            Ok((Kind::Image, mime)) => Part::ImageDataUrl(format!("data:{mime};base64,{data}")),
            Ok((Kind::File, mime)) if !super::super::attachments::is_archive(&mime) => Part::File {
                name: file,
                mime,
                data,
            },
            _ => Part::FileText(format!("未展开的嵌套压缩包或无法读取的文件：{file:?}")),
        };
        parts.push(part);
    }
    Ok(parts)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Extraction {
    attachment_id: String,
    entry: Option<String>,
    #[serde(default)]
    offset: usize,
}

fn page(entries: Entries, request: Extraction) -> AppResult<serde_json::Value> {
    use crate::modules::ai::agent::OUTPUT_PAGE_BYTES;
    use serde_json::json;
    let start = request.offset;
    if let Some(name) = request.entry {
        let (_, data) = entries
            .into_iter()
            .find(|(file, _)| *file == name)
            .ok_or_else(invalid)?;
        let raw = STANDARD.decode(&data).map_err(|_| invalid())?;
        let (encoding, text) = match String::from_utf8(raw) {
            Ok(text) => ("utf8", text),
            Err(_) => ("base64", data),
        };
        if !text.is_char_boundary(start) {
            return Err(invalid());
        }
        let end = text.floor_char_boundary(start.saturating_add(OUTPUT_PAGE_BYTES).min(text.len()));
        return Ok(
            json!({"entry":name, "encoding":encoding, "content":&text[start..end],
            "next":(end < text.len()).then_some(end)}),
        );
    }
    let mut size = 0;
    let mut files = Vec::new();
    for (name, _) in entries.get(start..).ok_or_else(invalid)? {
        size += name.len();
        if size > OUTPUT_PAGE_BYTES && !files.is_empty() {
            break;
        }
        files.push(name);
    }
    let end = start + files.len();
    Ok(json!({"entries":files, "next":(end < entries.len()).then_some(end)}))
}

impl AiChatService {
    pub(crate) async fn extract_archive(
        &self,
        active: &super::ActiveChatTask,
        args: serde_json::Value,
    ) -> AppResult<serde_json::Value> {
        let request: Extraction = serde_json::from_value(args).map_err(|_| invalid())?;
        // A tool may reference earlier user uploads, never drafts or another conversation.
        let row = sqlx::query("SELECT a.* FROM ai_chat_attachments a JOIN ai_chat_messages m ON a.message_id=m.id
            WHERE a.id=? AND m.conversation_id=? AND m.role='user' AND m.sequence <=
            (SELECT sequence FROM ai_chat_messages WHERE id=? AND conversation_id=m.conversation_id)")
            .bind(&request.attachment_id).bind(&active.task.conversation_id).bind(&active.task.user_message_id)
            .fetch_optional(self.pool()?).await.map_err(|_| invalid())?.ok_or_else(invalid)?;
        let attachment = super::stored_attachment_from_row(&row)?;
        let opaque = super::super::attachments::is_opaque(&attachment.public.media_type);
        if !opaque && !super::super::attachments::is_archive(&attachment.public.media_type) {
            return Err(invalid());
        }
        let path = self.attachment_path(&attachment.storage_key)?;
        projects::blocking(self.inner.blocking_slots.clone(), move || {
            let bytes = bounded(
                std::fs::File::open(path).map_err(|_| invalid())?,
                FILE_BYTES,
            )?;
            if opaque {
                return page(
                    vec![(attachment.public.file_name, STANDARD.encode(bytes))],
                    request,
                );
            }
            page(unpack(&attachment.public.file_name, &bytes)?, request)
        })
        .await
    }

    pub(crate) async fn expand_archive(&self, name: String, encoded: String) -> AppResult<Entries> {
        let name = valid_file_name(&name)?;
        if encoded.len() > FILE_BYTES.div_ceil(3) * 4 {
            return Err(limit());
        }
        projects::blocking(self.inner.blocking_slots.clone(), move || {
            let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
            unpack(&name, &bytes)
        })
        .await
    }
}

fn bounded(reader: impl Read, remaining: usize) -> AppResult<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > remaining {
        return Err(limit());
    }
    Ok(bytes)
}

fn unpack(name: &str, bytes: &[u8]) -> AppResult<Entries> {
    if bytes.len() > FILE_BYTES {
        return Err(limit());
    }
    let lower = name.to_ascii_lowercase();
    let mut files = Vec::new();
    let mut names = HashSet::new();
    let mut remaining = FILE_BYTES;
    let mut add = |name: &str, reader: &mut dyn Read| -> AppResult<()> {
        let path = name.replace('\\', "/");
        let path = path.trim_start_matches("./");
        if path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == ".." || p.contains(':'))
        {
            return Err(unsafe_entry());
        }
        let flat = valid_file_name(&path.replace('/', "__"))?;
        if !names.insert(flat.to_lowercase()) {
            return Err(unsafe_entry());
        }
        // Count entry metadata as well as bytes to bound archives of empty files.
        remaining = remaining
            .checked_sub(flat.len() + std::mem::size_of::<(String, String)>())
            .ok_or_else(limit)?;
        let data = bounded(reader, remaining)?;
        remaining -= data.len();
        files.push((flat, STANDARD.encode(data)));
        Ok(())
    };
    if lower.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|_| invalid())?;
            if entry.is_dir() {
                continue;
            }
            if entry.enclosed_name().is_none()
                || entry
                    .unix_mode()
                    .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000))
            {
                return Err(unsafe_entry());
            }
            let path = entry.name().to_owned();
            add(&path, &mut entry)?;
        }
    } else {
        let decoded;
        let content = if lower.ends_with(".gz") || lower.ends_with(".tgz") {
            decoded = bounded(MultiGzDecoder::new(bytes), FILE_BYTES)?;
            decoded.as_slice()
        } else {
            bytes
        };
        if lower.ends_with(".tar") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            let mut tar = tar::Archive::new(content);
            for entry in tar.entries().map_err(|_| invalid())? {
                let mut entry = entry.map_err(|_| invalid())?;
                let kind = entry.header().entry_type();
                if kind.is_dir() {
                    continue;
                }
                if !kind.is_file() {
                    return Err(unsafe_entry());
                }
                let path =
                    String::from_utf8(entry.path_bytes().into_owned()).map_err(|_| invalid())?;
                add(&path, &mut entry)?;
            }
        } else if lower.ends_with(".gz") {
            add(&name[..name.len() - 3], &mut &content[..])?;
        } else {
            return Err(invalid());
        }
    }
    if files.is_empty() {
        return Err(AppErrorDto::new("ai.archive_empty", "压缩包内没有普通文件"));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn archive_extracts_regular_files_without_writing_paths() {
        let zip = |name: &str| {
            let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hello").unwrap();
            writer.finish().unwrap().into_inner()
        };
        assert_eq!(
            unpack("input.ZIP", &zip("src/main.ts")).unwrap(),
            vec![("src__main.ts".into(), STANDARD.encode("hello"))]
        );
        assert!(unpack("input.zip", &zip("../outside")).is_err());
        assert!(unpack("input.zip", b"bad").is_err());
        let parts = request_parts("input.zip", &zip("src/main.ts")).unwrap();
        assert!(
            matches!(&parts[1], super::super::AiChatRequestPart::FileText(text) if text.contains("main.ts"))
        );
        assert!(bounded(&b"abc"[..], 2).is_err());
    }
    #[test]
    fn archive_tool_pages_utf8_and_binary_without_dropping_bytes() {
        let input = |entry: &str, offset| Extraction {
            attachment_id: String::new(),
            entry: Some(entry.into()),
            offset,
        };
        let text = "中".repeat(2000);
        let entries = vec![
            ("a".into(), STANDARD.encode(&text)),
            ("b".into(), STANDARD.encode([255])),
        ];
        let first = page(entries.clone(), input("a", 0)).unwrap();
        let next = first["next"].as_u64().unwrap() as usize;
        let last = page(entries.clone(), input("a", next)).unwrap();
        assert_eq!(
            format!(
                "{}{}",
                first["content"].as_str().unwrap(),
                last["content"].as_str().unwrap()
            ),
            text
        );
        assert!(last["next"].is_null());
        assert!(page(entries.clone(), input("a", 1)).is_err());
        assert_eq!(page(entries, input("b", 0)).unwrap()["encoding"], "base64");
    }

    #[test]
    fn archive_tar_and_gzip() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "docs/a.md", &b"abc"[..])
            .unwrap();
        let raw = tar.into_inner().unwrap();
        let gzip = |data: &[u8]| {
            let mut g = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            g.write_all(data).unwrap();
            g.finish().unwrap()
        };
        for name in ["test.tgz", "test.tar.gz"] {
            assert_eq!(
                unpack(name, &gzip(&raw)).unwrap(),
                unpack("test.tar", &raw).unwrap()
            );
        }
        assert_eq!(
            unpack("notes.txt.gz", &gzip(b"abc")).unwrap()[0].0,
            "notes.txt"
        );
    }
}
