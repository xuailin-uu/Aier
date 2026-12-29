use super::{TeamFileModelInput as Input, TeamFilePreview as Preview};
use crate::{
    error::{AppErrorDto, AppResult},
    modules::{
        ai::{attachments, chat, service::AiChatRequestPart},
        file_browser::FileBrowserService,
        quick_drafts::service::decode_text,
    },
};
use quick_xml::{Reader, events::Event};
use std::io::{Cursor, Read};
use zip::ZipArchive;

pub(super) struct Content {
    pub mime_type: String,
    pub preview: Preview,
    pub model_input: Input,
    pub reason: Option<String>,
    pub text: Option<String>,
}

impl Content {
    fn unavailable(mime_type: String, reason: &str) -> Self {
        Self {
            mime_type,
            preview: Preview::Binary,
            model_input: Input::Unavailable,
            reason: Some(reason.into()),
            text: None,
        }
    }

    pub fn inspect(name: &str, bytes: Option<&[u8]>) -> Self {
        let ext = name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        let mime = match ext.as_str() {
            "mp3" => "audio/mpeg".into(),
            "wav" => "audio/wav".into(),
            "mp4" => "video/mp4".into(),
            "webm" => "video/webm".into(),
            _ => attachments::normalized_attachment_media_type(name, ""),
        };
        let Some(bytes) = bytes else {
            return Self::unavailable(mime, "原件已保留。文件超出聊天附件处理预算，可下载完整原件");
        };
        if imagesize::blob_size(bytes).is_ok()
            && let Ok((chat::AiChatAttachmentKind::Image, detected)) =
                chat::validate_attachment(&mime, bytes)
        {
            return Self {
                mime_type: detected,
                preview: Preview::Image,
                model_input: Input::Image,
                reason: None,
                text: None,
            };
        }
        if bytes.len() >= attachments::FILE_BYTES {
            return Self::unavailable(mime, "原件已保留。文件超出聊天附件处理预算，可下载完整原件");
        }
        if mime == "application/pdf" && bytes.starts_with(b"%PDF-") {
            return Self {
                mime_type: mime,
                preview: Preview::Binary,
                model_input: Input::File,
                reason: Some("PDF 原件需由支持文件及视觉输入的模型读取".into()),
                text: None,
            };
        }
        if mime.starts_with("image/") || mime == "application/pdf" {
            return Self::unavailable(mime, "图片或 PDF 的文件格式无法验证，原件已保留");
        }
        if mime.starts_with("audio/") || mime.starts_with("video/") {
            let preview = if mime.starts_with("audio/") {
                Preview::Audio
            } else {
                Preview::Video
            };
            return Self {
                preview,
                ..Self::unavailable(mime, "当前团队模型输入协议不支持音视频，原件已保留")
            };
        }
        if mime == "application/octet-stream" {
            return Self::unavailable(mime, "未知文件类型，已保留原件，无法作为文本发送");
        }
        let parsed = if attachments::is_archive(&mime) {
            archive_text(name, bytes)
        } else if matches!(ext.as_str(), "docx" | "pptx" | "odt" | "odp") {
            office_text(name, bytes)
        } else if ext == "xlsx" {
            workbook_text(bytes)
        } else if mime.starts_with("application/vnd.") || mime == "application/msword" {
            return Self::unavailable(mime, "此文档格式不支持本地解析，原件已保留");
        } else {
            decode_text(bytes).and_then(|(text, _)| {
                if text
                    .chars()
                    .any(|ch| ch.is_control() && !ch.is_whitespace())
                {
                    Err(AppErrorDto::new(
                        "ai.team_file_binary",
                        "二进制内容无法作为文本读取，原件已保留",
                    ))
                } else {
                    Ok(text)
                }
            })
        };
        match parsed {
            Ok(text) if text.len() < attachments::FILE_BYTES => Self {
                mime_type: mime,
                preview: Preview::Text,
                model_input: Input::Text,
                reason: None,
                text: Some(text),
            },
            Ok(_) => Self::unavailable(mime, "解析结果超出聊天附件处理预算，可下载完整原件"),
            Err(error) => Self::unavailable(mime, &error.message),
        }
    }
}

fn archive_text(name: &str, bytes: &[u8]) -> AppResult<String> {
    let mut text = String::new();
    for part in chat::archive_parts(name, bytes)? {
        let entry = match part {
            AiChatRequestPart::FileText(value) => value,
            AiChatRequestPart::ImageDataUrl(_) => "归档内图片未展开为文字。".into(),
            AiChatRequestPart::File { name, .. } => format!("归档内文件 {name:?} 未展开为文字。"),
            _ => return Err(invalid_document()),
        };
        if text.len().saturating_add(entry.len()) >= attachments::FILE_BYTES {
            return Err(invalid_document());
        }
        text.push_str(&entry);
        text.push('\n');
    }
    Ok(text)
}

fn office_text(name: &str, bytes: &[u8]) -> AppResult<String> {
    let preview = FileBrowserService::preview_snapshot(name, bytes.to_vec())?;
    if preview.truncated {
        return Err(AppErrorDto::new(
            "ai.team_file_partial",
            "文档超过完整解析预算，未使用部分正文，请下载原件",
        ));
    }
    preview.text.ok_or_else(invalid_document)
}

fn invalid_document() -> AppErrorDto {
    AppErrorDto::new(
        "ai.team_file_parse",
        "文件损坏、格式不支持或超出解析预算，原件已保留",
    )
}

fn workbook_text(bytes: &[u8]) -> AppResult<String> {
    FileBrowserService::preview_snapshot("sheet.xlsx", bytes.to_owned())?;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid_document())?;
    let mut sheets: Vec<_> = zip
        .file_names()
        .filter_map(|entry| {
            entry
                .strip_prefix("xl/worksheets/sheet")?
                .strip_suffix(".xml")?
                .parse::<u32>()
                .ok()
        })
        .collect();
    sheets.sort_unstable();
    if sheets.is_empty() {
        return Err(invalid_document());
    }
    let mut remaining = 32 * 1024 * 1024u64; // Same unpacked XML budget as file_browser::office.
    let has_shared = zip.index_for_name("xl/sharedStrings.xml").is_some();
    let mut part = |name: &str| -> AppResult<Vec<u8>> {
        let mut xml = Vec::new();
        zip.by_name(name)
            .map_err(|_| invalid_document())?
            .take(remaining + 1)
            .read_to_end(&mut xml)
            .map_err(|_| invalid_document())?;
        remaining = remaining
            .checked_sub(xml.len() as u64)
            .ok_or_else(invalid_document)?;
        Ok(xml)
    };
    let mut shared = Vec::new();
    let mut out = String::new();
    if has_shared {
        read_cells(&part("xl/sharedStrings.xml")?, true, &mut shared, &mut out)?;
    }
    for sheet in sheets {
        out.push_str(&format!("工作表 {sheet}\n"));
        read_cells(
            &part(&format!("xl/worksheets/sheet{sheet}.xml"))?,
            false,
            &mut shared,
            &mut out,
        )?;
    }
    Ok(out)
}

fn read_cells(
    xml: &[u8],
    strings: bool,
    shared: &mut Vec<String>,
    out: &mut String,
) -> AppResult<()> {
    let mut reader = Reader::from_reader(xml);
    let mut value = String::new();
    let mut content = false;
    let mut reference = false;
    loop {
        match reader.read_event().map_err(|_| invalid_document())? {
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"c" | b"si" => {
                    reference = tag
                        .try_get_attribute("t")
                        .map_err(|_| invalid_document())?
                        .is_some_and(|v| v.value.as_ref() == b"s");
                    value.clear();
                }
                b"t" | b"v" => content = true,
                _ => {}
            },
            Event::Text(t) if content => {
                value.push_str(&t.decode().map_err(|_| invalid_document())?)
            }
            Event::CData(t) if content => {
                value.push_str(&t.decode().map_err(|_| invalid_document())?)
            }
            Event::GeneralRef(r) if content => {
                if let Some(ch) = r.resolve_char_ref().map_err(|_| invalid_document())? {
                    value.push(ch);
                } else {
                    let name = r.decode().map_err(|_| invalid_document())?;
                    value.push_str(
                        quick_xml::escape::resolve_xml_entity(&name)
                            .ok_or_else(invalid_document)?,
                    );
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"t" | b"v" => content = false,
                b"si" if strings => shared.push(std::mem::take(&mut value)),
                b"c" if !strings => {
                    let cell = if reference {
                        shared
                            .get(value.parse::<usize>().map_err(|_| invalid_document())?)
                            .ok_or_else(invalid_document)?
                    } else {
                        &value
                    };
                    if out.len().saturating_add(cell.len()) >= attachments::FILE_BYTES {
                        return Err(invalid_document());
                    }
                    out.push_str(cell);
                    out.push('\t');
                }
                b"row" => out.push('\n'),
                _ => {}
            },
            Event::DocType(_) => return Err(invalid_document()),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}
