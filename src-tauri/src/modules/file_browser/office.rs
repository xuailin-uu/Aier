use super::*;
use quick_xml::{Reader, events::Event};
use std::io::Cursor;
use zip::ZipArchive;

const MAX_UNPACKED: u64 = 32 * 1024 * 1024;
const MAX_PAGES: usize = 200;
const MAX_TEXT: usize = 256 * 1024;

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "file.office_format",
        "无法读取 Office 内容，请检查文件格式、加密或损坏情况",
    )
}
fn too_large() -> AppErrorDto {
    AppErrorDto::new("file.office_limit", "Office 文件过大或解压内容超过预览限制")
}

pub(super) fn validate_workbook(bytes: &[u8], ext: &str) -> AppResult<()> {
    if ext == "xls" {
        if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") || bytes.first() == Some(&9) {
            return Ok(());
        }
        return Err(invalid());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    if archive.len() > 2048 {
        return Err(too_large());
    }
    let mut remaining = MAX_UNPACKED;
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(|_| invalid())?;
        remaining = remaining.checked_sub(entry.size()).ok_or_else(too_large)?;
    }
    let workbook = match ext {
        "ods" => "content.xml",
        "xlsb" => "xl/workbook.bin",
        _ => "xl/workbook.xml",
    };
    archive.by_name(workbook).map_err(|_| invalid())?;
    Ok(())
}

pub(super) fn preview(
    file: impl Read + std::io::Seek,
    ext: &str,
    size: u64,
    file_limit: u64,
) -> AppResult<FilePreview> {
    if size > file_limit {
        return Err(preview_too_large(file_limit));
    }
    let mut zip = ZipArchive::new(file).map_err(|_| invalid())?;
    if zip.len() > 4096 {
        return Err(too_large());
    }
    let slides = matches!(ext, "pptx" | "pptm" | "ppsx");
    let open_document = matches!(ext, "odt" | "odp");
    let mut parts = if slides {
        let mut numbers: Vec<u32> = zip
            .file_names()
            .filter_map(|name| {
                name.strip_prefix("ppt/slides/slide")?
                    .strip_suffix(".xml")?
                    .parse()
                    .ok()
            })
            .collect();
        numbers.sort_unstable();
        numbers
            .into_iter()
            .map(|n| format!("ppt/slides/slide{n}.xml"))
            .collect()
    } else if open_document {
        vec!["content.xml".to_string()]
    } else {
        vec!["word/document.xml".to_string()]
    };
    let mut truncated = parts.len() > MAX_PAGES;
    parts.truncate(MAX_PAGES);
    let mut text = String::new();
    let mut remaining = MAX_UNPACKED;
    for (index, name) in parts.iter().enumerate() {
        let entry = zip.by_name(name).map_err(|_| invalid())?;
        let mut xml = Vec::new();
        entry
            .take(remaining + 1)
            .read_to_end(&mut xml)
            .map_err(|_| invalid())?;
        remaining = remaining
            .checked_sub(xml.len() as u64)
            .ok_or_else(too_large)?;
        if slides {
            text.push_str(&format!("\n第 {} 张幻灯片\n", index + 1));
        }
        extract_text(&xml, open_document, &mut text)?;
        if text.len() >= MAX_TEXT {
            truncated = true;
            text.truncate(text.floor_char_boundary(MAX_TEXT));
            break;
        }
    }
    if text.trim().is_empty() || (slides && parts.is_empty()) {
        return Err(AppErrorDto::new(
            "file.office_empty",
            "未找到可预览的正文，图片和嵌入对象请在原应用中查看",
        ));
    }
    Ok(FilePreview {
        kind: FilePreviewKind::OfficeText,
        text: Some(text.trim().to_string()),
        data_url: None,
        mime_type: Some("text/plain".to_owned()),
        truncated,
    })
}

// Only read text runs. Never follow relationships, load external resources or execute macros.
fn extract_text(xml: &[u8], open_document: bool, text: &mut String) -> AppResult<()> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0u32;
    let mut run = None;
    while text.len() < MAX_TEXT {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(tag) => {
                depth += 1;
                if depth > 256 {
                    return Err(too_large());
                }
                let local = tag.local_name();
                if (open_document && matches!(local.as_ref(), b"p" | b"h"))
                    || (!open_document && local.as_ref() == b"t")
                {
                    run = Some(depth);
                }
            }
            Event::End(tag) => {
                if run == Some(depth) {
                    run = None;
                }
                depth = depth.checked_sub(1).ok_or_else(invalid)?;
                if matches!(tag.local_name().as_ref(), b"p" | b"h" | b"tr") {
                    text.push('\n');
                }
            }
            Event::Empty(tag) => match tag.local_name().as_ref() {
                b"tab" => text.push('\t'),
                b"br" | b"cr" | b"line-break" => text.push('\n'),
                b"s" if open_document => text.push(' '),
                _ => {}
            },
            Event::Text(value) if run.is_some() => {
                text.push_str(&value.decode().map_err(|_| invalid())?)
            }
            Event::CData(value) if run.is_some() => {
                text.push_str(&value.decode().map_err(|_| invalid())?)
            }
            Event::GeneralRef(reference) if run.is_some() => {
                if let Some(ch) = reference.resolve_char_ref().map_err(|_| invalid())? {
                    text.push(ch);
                } else {
                    let name = reference.decode().map_err(|_| invalid())?;
                    text.push_str(
                        quick_xml::escape::resolve_xml_entity(&name).ok_or_else(invalid)?,
                    );
                }
            }
            Event::DocType(_) => return Err(invalid()),
            Event::Eof if depth != 0 => return Err(invalid()),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_text_only_and_rejects_external_entities() {
        let mut output = String::new();
        extract_text(
            b"<w:p><w:instrText>skip</w:instrText><w:t>A&amp;B</w:t><w:br/><w:t>&#67;</w:t></w:p>",
            false,
            &mut output,
        )
        .unwrap();
        assert_eq!(output, "A&B\nC\n");
        assert!(extract_text(b"<!DOCTYPE x><x/>", false, &mut output).is_err());
        assert!(validate_workbook(b"not a workbook", "xlsx").is_err());
        assert!(validate_workbook(b"not a workbook", "xls").is_err());
    }
    #[test]
    fn previews_word_and_numeric_slide_order() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["docx", "pptx"] {
            let path = dir.path().join(format!("sample.{ext}"));
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for (name, content) in [
                ("word/document.xml", "<w:p><w:r><w:t>合同</w:t></w:r></w:p>"),
                ("ppt/slides/slide10.xml", "<a:p><a:t>结束</a:t></a:p>"),
                ("ppt/slides/slide2.xml", "<a:p><a:t>开始</a:t></a:p>"),
            ] {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            let data = preview(
                fs::File::open(&path).unwrap(),
                ext,
                fs::metadata(&path).unwrap().len(),
                MAX_BINARY_PREVIEW_BYTES,
            )
            .unwrap();
            assert_eq!(
                data.text.as_deref(),
                Some(if ext == "docx" {
                    "合同"
                } else {
                    "第 1 张幻灯片\n开始\n\n第 2 张幻灯片\n结束"
                })
            );
            assert!(
                preview(
                    fs::File::open(&path).unwrap(),
                    ext,
                    MAX_BINARY_PREVIEW_BYTES + 1,
                    MAX_BINARY_PREVIEW_BYTES,
                )
                .is_err()
            );
        }
    }
}
