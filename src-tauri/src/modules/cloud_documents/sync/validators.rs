//! Bind DAV property validators to one exact resource, never a sibling or a
//! failed propstat. The caller revalidates the representation before using it.
use super::*;
use quick_xml::{NsReader, events::Event, name::ResolveResult};

pub(super) fn strong_etag(value: &str) -> Option<String> {
    // Keep Nutstore's bare tokens verbatim, but never admit a wildcard/list or
    // a weak validator as an If-Match precondition.
    if value.is_empty() || value.len() > 512 || value.starts_with("W/") {
        return None;
    }
    let valid = if let Some(opaque) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        opaque
            .bytes()
            .all(|b| b == 0x21 || (0x23..=0x7e).contains(&b))
    } else {
        value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
    };
    valid.then(|| value.to_owned())
}

pub(super) fn property_etag(data: &[u8], target: &Url) -> AppResult<Option<String>> {
    let invalid = || cloud_error("sync_protocol", "远端版本属性无效，未覆盖已有文件");
    let mut reader = NsReader::from_reader(data);
    let mut path: Vec<&str> = Vec::new();
    let mut roots = 0;
    let mut responses = 0;
    let mut href = None;
    let mut candidate = None;
    let mut successful = false;
    let mut result = None;
    let mut nodes = 0;
    loop {
        nodes += 1;
        if nodes > 4096 || path.len() > 16 {
            return Err(invalid());
        }
        let (namespace, event) = reader.read_resolved_event().map_err(|_| invalid())?;
        let dav = matches!(namespace, ResolveResult::Bound(ns) if ns.as_ref() == b"DAV:");
        match event {
            Event::Start(event) => {
                let name = if dav {
                    match event.local_name().as_ref() {
                        b"multistatus" => "multistatus",
                        b"response" => "response",
                        b"propstat" => "propstat",
                        b"prop" => "prop",
                        b"href" => "href",
                        b"status" => "status",
                        b"getetag" => "getetag",
                        _ => "unknown",
                    }
                } else {
                    "unknown"
                };
                if path.is_empty() {
                    roots += 1;
                    if roots != 1 || name != "multistatus" {
                        return Err(invalid());
                    }
                }
                if name == "response" {
                    if path != ["multistatus"] || responses != 0 {
                        return Err(invalid());
                    }
                    responses += 1;
                }
                if name == "propstat" {
                    if path != ["multistatus", "response"] {
                        return Err(invalid());
                    }
                    candidate = None;
                    successful = false;
                }
                if matches!(name, "href" | "status" | "getetag") {
                    let text = reader.read_text(event.name()).map_err(|_| invalid())?;
                    let text = text.decode().map_err(|_| invalid())?;
                    if text.contains('<') {
                        return Err(invalid());
                    }
                    let text = quick_xml::escape::unescape(&text).map_err(|_| invalid())?;
                    match (name, path.as_slice()) {
                        ("href", ["multistatus", "response"]) if href.is_none() => {
                            href = Some(target.join(text.trim()).map_err(|_| invalid())?);
                        }
                        ("status", ["multistatus", "response", "propstat"]) => {
                            let mut fields = text.split_whitespace();
                            let protocol = fields.next();
                            successful = matches!(protocol, Some("HTTP/1.1" | "HTTP/1.0"))
                                && fields.next() == Some("200");
                        }
                        ("getetag", ["multistatus", "response", "propstat", "prop"])
                            if candidate.is_none() =>
                        {
                            candidate = Some(text.into_owned());
                        }
                        _ => return Err(invalid()),
                    }
                } else {
                    path.push(name);
                }
            }
            Event::End(_) => {
                if path.pop() == Some("propstat")
                    && successful
                    && let Some(value) = candidate.take()
                {
                    if result.is_some() {
                        return Err(invalid());
                    }
                    result = strong_etag(value.trim());
                }
            }
            Event::DocType(_) => return Err(invalid()),
            Event::Eof => break,
            _ => {}
        }
    }
    if roots != 1 || responses != 1 || !path.is_empty() || href.as_ref() != Some(target) {
        return Err(invalid());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property(href: &str, status: &str, etag: &str) -> Vec<u8> {
        format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getetag>{etag}</d:getetag></d:prop><d:status>{status}</d:status></d:propstat></d:response></d:multistatus>"#).into_bytes()
    }

    #[test]
    fn accepts_only_strong_single_tokens() {
        for value in ["\"revision\"", "bare-revision", "\"\""] {
            assert_eq!(strong_etag(value).as_deref(), Some(value));
        }
        for value in [
            "",
            "*",
            "W/\"weak\"",
            "\"a\", \"b\"",
            "token\r\nHeader: value",
            "\"unclosed",
        ] {
            assert!(strong_etag(value).is_none(), "{value:?}");
        }
    }

    #[test]
    fn property_is_scoped_to_successful_exact_resource() {
        let url = Url::parse("https://example.test/dav/file%20name.txt").expect("url");
        let xml = property(
            "/dav/file%20name.txt",
            "HTTP/1.1 200 OK",
            "&quot;revision&quot;",
        );
        assert_eq!(
            property_etag(&xml, &url).expect("property").as_deref(),
            Some("\"revision\"")
        );
        for (status, etag) in [
            ("HTTP/1.1 404 Not Found", "&quot;revision&quot;"),
            ("HTTP/1.1 200 OK", "W/&quot;weak&quot;"),
            ("HTTP/1.1 200 OK", "*"),
        ] {
            assert!(
                property_etag(&property(url.path(), status, etag), &url)
                    .expect("unsupported")
                    .is_none()
            );
        }
        assert!(property_etag(&property("/dav/other", "HTTP/1.1 200 OK", "token"), &url).is_err());
        let wrong_namespace = String::from_utf8(xml)
            .expect("xml")
            .replace("DAV:", "foreign:");
        assert!(property_etag(wrong_namespace.as_bytes(), &url).is_err());
        assert!(property_etag(b"<!DOCTYPE x><x/>", &url).is_err());
    }
}
