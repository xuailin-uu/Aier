//! One attachment catalog for the picker, the persistent chat and temporary chat.
//! File bytes and Base64 image payloads use different OpenAI request budgets.
use super::chat::AiChatAttachmentKind as Kind;
use crate::error::{AppErrorDto, AppResult};
use std::{collections::HashMap, sync::LazyLock};

pub(super) const FILE_BYTES: usize = 50 * 1024 * 1024;
pub(super) const PAYLOAD_BYTES: usize = 512 * 1024 * 1024;
pub(super) const IMAGE_COUNT: usize = 1500;
pub(super) const EDIT_COUNT: usize = 16;

type Types = HashMap<String, HashMap<String, String>>;
static TYPES: LazyLock<Result<Types, serde_json::Error>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../src/features/ai-chat/attachment-types.json"
    ))
});

fn group(mime: &str) -> Option<&'static str> {
    TYPES
        .as_ref()
        .ok()?
        .iter()
        .find_map(|(kind, types)| types.contains_key(mime).then_some(kind.as_str()))
}

pub(super) fn normalized_attachment_media_type(name: &str, mime: &str) -> String {
    let reported = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let inferred = name.rsplit_once('.').and_then(|(_, ext)| {
        TYPES
            .as_ref()
            .ok()?
            .values()
            .flat_map(|types| types.iter())
            .find_map(|(mime, suffixes)| {
                suffixes
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case(ext))
                    .then_some(mime)
            })
    });
    if let Some(mime) = inferred
        && (group(mime) == Some("file")
            || reported == "application/x-yaml"
            || group(&reported).is_none())
    {
        return mime.clone();
    }
    if reported.is_empty() {
        "application/octet-stream".into()
    } else {
        reported
    }
}

#[derive(Default)]
pub(super) struct Budget {
    images: usize,
    files: usize,
    encoded: usize,
}
impl Budget {
    pub(super) fn add(&mut self, kind: Kind, mime: &str, size: usize, edit: bool) -> AppResult<()> {
        if edit
            && (kind != Kind::Image || !matches!(mime, "image/png" | "image/jpeg" | "image/webp"))
        {
            return Err(AppErrorDto::new(
                "ai.image_edit_attachments_invalid",
                "图片编辑仅支持 PNG、JPEG 或 WebP 图片",
            ));
        }
        if (edit || kind != Kind::Image) && size >= FILE_BYTES {
            return Err(AppErrorDto::new(
                "ai.attachment_too_large",
                "单个文件或编辑参考图必须小于 50 MB",
            ));
        }
        if kind == Kind::Image {
            self.images += 1;
            if self.images > if edit { EDIT_COUNT } else { IMAGE_COUNT } {
                return Err(AppErrorDto::new(
                    "ai.attachment_count_limit",
                    if edit {
                        "图片编辑最多支持 16 张参考图"
                    } else {
                        "单次请求最多支持 1500 张图片"
                    },
                ));
            }
        } else {
            self.files = self.files.saturating_add(size);
            if self.files > FILE_BYTES {
                return Err(AppErrorDto::new(
                    "ai.attachment_total_limit",
                    "单次请求的文件总大小不能超过 50 MB",
                ));
            }
        }
        self.encoded = self
            .encoded
            .saturating_add(size.div_ceil(3).saturating_mul(4))
            .saturating_add(13 + mime.len());
        if !edit && self.images != 0 && self.encoded > PAYLOAD_BYTES {
            return Err(AppErrorDto::new(
                "ai.attachment_total_limit",
                "图片及文件编码后请求不能超过 512 MB",
            ));
        }
        Ok(())
    }
}

// Walk GIF data sub-blocks so a separator byte inside compressed pixels is not counted as a frame.
fn single_frame_gif(data: &[u8]) -> bool {
    let table = |flags: u8| {
        if flags & 128 == 0 {
            0
        } else {
            3usize << ((flags & 7) + 1)
        }
    };
    let Some(flags) = data.get(10) else {
        return false;
    };
    let mut pos = 13 + table(*flags);
    let mut found = false;
    loop {
        match data.get(pos) {
            Some(0x3b) => return found,
            Some(0x21) => pos += 2,
            Some(0x2c) if !found => {
                found = true;
                let Some(flags) = data.get(pos + 9) else {
                    return false;
                };
                pos += 11 + table(*flags);
            }
            _ => return false,
        }
        loop {
            let Some(&len) = data.get(pos) else {
                return false;
            };
            pos += 1 + usize::from(len);
            if len == 0 {
                break;
            }
        }
    }
}

// Only the preview path inspects video containers. Agent inputs remain opaque files.
pub(super) fn is_video_container(name: &str, bytes: &[u8]) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    match ext.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "mov" => bytes.len() >= 12 && &bytes[4..8] == b"ftyp",
        "webm" | "mkv" => bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "avi" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI "),
        "ogv" => bytes.starts_with(b"OggS"),
        _ => false,
    }
}

pub(super) fn is_opaque(mime: &str) -> bool {
    mime == "application/x-toolbox-binary"
}

pub(super) fn is_archive(mime: &str) -> bool {
    matches!(
        mime,
        "application/zip" | "application/gzip" | "application/x-tar"
    )
}

pub(super) fn validate_file(mime: &str, bytes: &[u8]) -> AppResult<(Kind, String)> {
    if mime == "image/gif" {
        if single_frame_gif(bytes) {
            return Ok((Kind::Image, mime.into()));
        }
        return Err(AppErrorDto::new(
            "ai.attachment_invalid_type",
            "仅支持有效的静态 GIF 图片",
        ));
    }
    let utf8 = std::str::from_utf8(bytes).is_ok();
    if group(mime) == Some("text") && utf8 {
        return Ok((Kind::Text, mime.into()));
    }
    if group(mime) == Some("file") {
        let valid = match mime {
            value if is_opaque(value) => true,
            "application/zip" => {
                bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
            }
            "application/gzip" => bytes.starts_with(b"\x1f\x8b"),
            "application/x-tar" => bytes.get(257..262) == Some(b"ustar"),
            "application/pdf" => bytes.starts_with(b"%PDF-"),
            "application/msword" | "application/vnd.ms-powerpoint" | "application/vnd.ms-excel" => {
                bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1")
                    || (mime == "application/vnd.ms-excel" && bytes.starts_with(&[9, 8]))
            }
            "application/rtf" | "text/rtf" => bytes.starts_with(br"{\rtf"),
            "text/csv" | "application/csv" | "text/tsv" | "text/x-iif" | "application/x-iif" => {
                utf8
            }
            value if value.starts_with("application/vnd.google-apps.") => !bytes.is_empty(),
            _ => bytes.starts_with(b"PK\x03\x04"),
        };
        if valid {
            return Ok((Kind::File, mime.into()));
        }
    }
    Err(AppErrorDto::new(
        "ai.attachment_invalid_type",
        "附件 MIME、文件签名或 UTF-8 内容无效",
    ))
}

pub(super) fn check_format(
    format: super::domain::AiApiFormat,
    mime: &str,
    vision: bool,
) -> AppResult<()> {
    use super::domain::AiApiFormat;
    if is_opaque(mime)
        || format != AiApiFormat::Responses
            && !(format == AiApiFormat::ChatCompletions && mime == "application/pdf")
    {
        return Err(AppErrorDto::new(
            "ai.attachment_invalid_type",
            "当前接口不支持此文件，请使用 Responses 接口",
        ));
    }
    if mime == "application/pdf" && !vision {
        return Err(AppErrorDto::new(
            "ai.model_no_vision",
            "PDF 需要支持视觉输入的模型",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_limits_and_formats() {
        let file = |b: &mut Budget, n| b.add(Kind::File, "application/pdf", n, false);
        assert!(file(&mut Budget::default(), FILE_BYTES).is_err());
        let mut budget = Budget::default();
        file(&mut budget, FILE_BYTES - 1).unwrap();
        file(&mut budget, 1).unwrap();
        assert!(file(&mut budget, 1).is_err());
        for edit in [false, true] {
            let mut b = Budget::default();
            for _ in 0..if edit { 16 } else { 1500 } {
                b.add(Kind::Image, "image/png", 512, edit).unwrap();
            }
            assert!(b.add(Kind::Image, "image/png", 512, edit).is_err());
        }
        assert!(
            Budget::default()
                .add(Kind::Image, "image/jpeg", 384 * 1024 * 1024, false)
                .is_err()
        );
        assert!(validate_file("application/pdf", b"%PDF-1.7").is_ok());
        assert!(validate_file("application/pdf", b"fake").is_err());
        assert!(validate_file("application/octet-stream", b"abc").is_err());
        assert!(validate_file("application/x-toolbox-binary", &[0xff, 0]).is_ok());
        assert!(
            check_format(
                super::super::domain::AiApiFormat::Responses,
                "application/x-toolbox-binary",
                true
            )
            .is_err()
        );
        let one = b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        assert!(single_frame_gif(one));
        assert!(!single_frame_gif(
            &[&one[..one.len() - 1], &one[13..]].concat()
        ));
    }
}
