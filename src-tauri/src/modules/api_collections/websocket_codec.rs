//! Decode on a reserved blocking slot, before admitting a message to the wire.
use super::{domain::error, websocket::*};
use crate::error::AppResult;
use base64::Engine;

pub(super) fn decode(
    format: CollectionWsFormat,
    content: String,
) -> AppResult<(CollectionWsFrame, Vec<u8>)> {
    if content.len() > MAX_WS_DRAFT_BYTES {
        return Err(error(
            "ws_message_limit",
            "WebSocket 编码内容最多 2 MiB，解码后最多 1 MiB",
        ));
    }
    let binary = matches!(
        format,
        CollectionWsFormat::BinaryBase64 | CollectionWsFormat::BinaryHex
    );
    let bytes = match format {
        CollectionWsFormat::Text => content.into_bytes(),
        CollectionWsFormat::Json => {
            serde_json::from_str::<serde::de::IgnoredAny>(&content)
                .map_err(|_| error("ws_invalid_json", "JSON 消息格式无效，请修正后发送"))?;
            content.into_bytes()
        }
        CollectionWsFormat::Xml => {
            validate_xml(&content)?;
            content.into_bytes()
        }
        CollectionWsFormat::BinaryBase64 => base64::engine::general_purpose::STANDARD
            .decode(content.as_bytes())
            .map_err(|_| error("ws_invalid_base64", "Base64 编码无效，请检查字符和补位"))?,
        CollectionWsFormat::BinaryHex => {
            let mut bytes = content.into_bytes();
            let mut high = None;
            let mut written = 0;
            for read in 0..bytes.len() {
                let byte = bytes[read];
                if byte.is_ascii_whitespace() {
                    continue;
                }
                let value = match byte {
                    b'0'..=b'9' => byte - b'0',
                    b'a'..=b'f' => byte - b'a' + 10,
                    b'A'..=b'F' => byte - b'A' + 10,
                    _ => return Err(error("ws_invalid_hex", "Hex 只能包含十六进制字符和空白")),
                };
                if let Some(first) = high.take() {
                    bytes[written] = (first << 4) | value;
                    written += 1;
                } else {
                    high = Some(value);
                }
            }
            if high.is_some() {
                return Err(error("ws_invalid_hex", "Hex 字符数必须为偶数"));
            }
            bytes.truncate(written);
            bytes
        }
        CollectionWsFormat::BinaryFile => {
            return Err(error(
                "ws_file_required",
                "请通过原生文件窗口选择二进制消息文件",
            ));
        }
    };
    if bytes.len() > MAX_WS_MESSAGE_BYTES {
        return Err(error("ws_message_limit", "单条 WebSocket 消息最多 1 MiB"));
    }
    Ok((
        if binary {
            CollectionWsFrame::Binary
        } else {
            CollectionWsFrame::Text
        },
        bytes,
    ))
}

fn validate_xml(text: &str) -> AppResult<()> {
    use quick_xml::{Reader, events::Event};
    let invalid = || {
        error(
            "ws_invalid_xml",
            "XML 消息必须是有效文档，最多 128 层且不包含 DTD",
        )
    };
    if text.chars().any(|c| {
        !matches!(c, '\t' | '\r' | '\n') && (c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}'))
    }) {
        return Err(invalid());
    }
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_comments = true;
    let mut depth = 0usize;
    let mut roots = 0usize;
    let mut events = 0;
    loop {
        events += 1;
        if events > 200_000 {
            return Err(invalid());
        }
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(element) => {
                if depth == 0 {
                    roots += 1;
                }
                depth += 1;
                if depth > 128 {
                    return Err(invalid());
                }
                let mut attributes = element.attributes();
                attributes.with_checks(false);
                let mut names = std::collections::HashSet::new();
                for (index, attr) in attributes.enumerate() {
                    if index >= 128 {
                        return Err(invalid());
                    }
                    let attr = attr.map_err(|_| invalid())?;
                    if !names.insert(attr.key.as_ref().to_vec()) {
                        return Err(invalid());
                    }
                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .map_err(|_| invalid())?;
                }
            }
            Event::Empty(element) => {
                if depth == 0 {
                    roots += 1;
                }
                let mut attributes = element.attributes();
                attributes.with_checks(false);
                let mut names = std::collections::HashSet::new();
                for (index, attr) in attributes.enumerate() {
                    if index >= 128 {
                        return Err(invalid());
                    }
                    let attr = attr.map_err(|_| invalid())?;
                    if !names.insert(attr.key.as_ref().to_vec()) {
                        return Err(invalid());
                    }
                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .map_err(|_| invalid())?;
                }
            }
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or_else(invalid)?;
            }
            Event::Text(value) => {
                let value = value.xml10_content().map_err(|_| invalid())?;
                quick_xml::escape::unescape(&value).map_err(|_| invalid())?;
                if depth == 0 && !value.trim().is_empty() {
                    return Err(invalid());
                }
            }
            Event::CData(_) => {
                if depth == 0 {
                    return Err(invalid());
                }
            }
            Event::DocType(_) => return Err(invalid()),
            Event::GeneralRef(value) => {
                if let Some(c) = value.resolve_char_ref().map_err(|_| invalid())? {
                    if !matches!(c, '\t' | '\r' | '\n')
                        && (c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}'))
                    {
                        return Err(invalid());
                    }
                } else if !matches!(
                    value.decode().map_err(|_| invalid())?.as_ref(),
                    "lt" | "gt" | "amp" | "apos" | "quot"
                ) {
                    return Err(invalid());
                }
                if depth == 0 {
                    return Err(invalid());
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if roots > 1 {
            return Err(invalid());
        }
    }
    if roots != 1 || depth != 0 {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats_preserve_real_bytes_and_reject_invalid_or_excess_data() {
        for (format, input, expected) in [
            (CollectionWsFormat::Text, "中文", "中文".as_bytes()),
            (CollectionWsFormat::Json, "{\"a\":1}", b"{\"a\":1}"),
            (CollectionWsFormat::Xml, "<a/>", b"<a/>"),
            (CollectionWsFormat::BinaryBase64, "AAH/", &[0, 1, 255]),
            (CollectionWsFormat::BinaryHex, "00 01\nFF", &[0, 1, 255]),
        ] {
            assert_eq!(decode(format, input.into()).unwrap().1, expected);
        }
        for (format, input) in [
            (CollectionWsFormat::Json, "bad"),
            (CollectionWsFormat::BinaryBase64, "AB=="),
            (CollectionWsFormat::BinaryBase64, "a"),
            (CollectionWsFormat::BinaryHex, "0"),
            (CollectionWsFormat::BinaryHex, "gg"),
            (CollectionWsFormat::Xml, "<a><b></a>"),
            (CollectionWsFormat::Xml, "<a/><b/>"),
            (CollectionWsFormat::Xml, "<!DOCTYPE a><a/>"),
            (CollectionWsFormat::Xml, "<a>&undefined;</a>"),
        ] {
            assert!(decode(format, input.into()).is_err(), "{input}");
        }
        assert!(
            decode(
                CollectionWsFormat::Text,
                "x".repeat(MAX_WS_MESSAGE_BYTES + 1)
            )
            .is_err()
        );
        assert_eq!(
            decode(
                CollectionWsFormat::BinaryHex,
                "aa".repeat(MAX_WS_MESSAGE_BYTES)
            )
            .unwrap()
            .1
            .len(),
            MAX_WS_MESSAGE_BYTES
        );
    }
}
