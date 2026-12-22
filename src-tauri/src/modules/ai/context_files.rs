use super::{agent_trace::redact_credentials, projects::blocking, sandbox::Scope};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ai_agent_repository::context_files::{ContextFile, evidence_file},
};
use serde_json::{Value, json};

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "会话原文路径或分页参数无效",
    )
}

fn scope_path(path: &str) -> AppResult<&str> {
    let path = path.trim_end_matches('/');
    if path.len() > 384
        || !path.split('/').skip(1).all(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        })
        || !(path == "/conversation" || path.starts_with("/conversation/"))
    {
        return Err(invalid());
    }
    Ok(path)
}

fn clipped(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max.saturating_sub(3);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

async fn with_text<T: Send + 'static>(
    scope: &Scope<'_>,
    file: ContextFile,
    operation: impl FnOnce(&str) -> T + Send + 'static,
) -> AppResult<T> {
    let text = scope.store.context_text(&file).await?;
    let directory = scope.store.archive_directory()?;
    blocking(scope.slots.clone(), move || {
        // Reapply the current redaction rules when materializing receipts from an older build.
        let mut data = Value::String(text);
        redact_credentials(&mut data, 0);
        let Value::String(text) = data else {
            return Err(invalid());
        };
        if let Some(call) = file.call {
            return Ok(operation(&evidence_file(
                &directory, &file.id, &call, text,
            )?));
        }
        Ok(operation(&text))
    })
    .await
}

pub(super) async fn read(
    scope: &Scope<'_>,
    path: &str,
    offset: u32,
    limit: u32,
) -> AppResult<Value> {
    let path = scope_path(path)?;
    let (path, line, byte) = if let Some((original, cursor)) = path.split_once(".txt.part-") {
        let (line, byte) = cursor
            .strip_suffix(".txt")
            .and_then(|cursor| cursor.split_once('-'))
            .ok_or_else(invalid)?;
        if offset != 0 || byte == "0" {
            return Err(invalid());
        }
        (
            format!("{original}.txt"),
            line.parse::<usize>().map_err(|_| invalid())?,
            byte.parse::<usize>().map_err(|_| invalid())?,
        )
    } else {
        (path.to_owned(), offset as usize, 0)
    };
    if !path.ends_with(".txt") || !(1..=8).contains(&limit) {
        return Err(invalid());
    }
    let Some(file) = scope.store.context_paths(&path, "", "*", 1).await?.pop() else {
        return Ok(json!({"error":"File unavailable in this conversation."}));
    };
    with_text(scope, file, move |text| {
        text_page(text, &path, line, byte, limit as usize)
    })
    .await?
}

fn text_page(text: &str, path: &str, line: usize, byte: usize, limit: usize) -> AppResult<Value> {
    const PAGE_BYTES: usize = 1800;
    let total = text.split('\n').count();
    let start = line.min(total);
    let mut lines = Vec::new();
    let mut size = 0;
    for (index, source) in text.split('\n').enumerate().skip(start).take(limit) {
        let from = if index == start { byte } else { 0 };
        let remaining = source.get(from..).ok_or_else(invalid)?;
        if size + remaining.len() > PAGE_BYTES {
            if !lines.is_empty() {
                break;
            }
            let cut = remaining.floor_char_boundary(PAGE_BYTES);
            let root = path.strip_suffix(".txt").ok_or_else(invalid)?;
            let next = format!("{root}.txt.part-{index}-{}.txt", from + cut);
            return Ok(
                json!({"content":&remaining[..cut],"startLine":index+1,"endLine":index+1,
                "totalLines":total,"nextPath":next}),
            );
        }
        size += remaining.len() + 1;
        lines.push(remaining);
    }
    let end = start + lines.len();
    let mut page =
        json!({"content":lines.join("\n"),"startLine":start+1,"endLine":end,"totalLines":total});
    if end < total {
        page["nextOffset"] = json!(end);
    }
    Ok(page)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchCursor {
    path: String,
    line: u32,
}

pub(super) async fn grep(
    scope: &Scope<'_>,
    path: &str,
    pattern: String,
    glob: Option<String>,
    limit: u32,
    cursor: Option<SearchCursor>,
) -> AppResult<Value> {
    let path = scope_path(path)?;
    let glob = glob.as_deref().unwrap_or("*");
    if pattern.is_empty()
        || pattern.len() > 192
        || pattern.contains(['\0', '\n', '\r'])
        || glob.len() > 260
        || glob.contains(['/', '\\', '\0'])
        || !(1..=8).contains(&limit)
    {
        return Err(invalid());
    }
    let from = cursor
        .as_ref().map(|cursor| scope_path(&cursor.path))
        .transpose()?;
    if cursor.as_ref().is_some_and(|cursor| Some(cursor.path.as_str()) != from) {
        return Err(invalid());
    }
    let files = scope
        .store
        .context_paths_from(path, &pattern, glob, limit + 1, from)
        .await?;
    if let Some(from) = from
        && files.first().is_none_or(|file| file.path != from)
    {
        return Err(invalid());
    }
    let next_file = files.get(limit as usize).map(|file| file.path.clone());
    let mut matches = Vec::new();
    let mut length = 2;
    for file in files.into_iter().take(limit as usize) {
        let pattern = pattern.clone();
        let start = cursor.as_ref().filter(|cursor| cursor.path == file.path)
            .map_or(0, |cursor| cursor.line as usize);
        let name = file.path.clone();
        let remaining = limit as usize - matches.len();
        let hits = with_text(scope, file, move |text| {
            text.split('\n')
                .enumerate()
                .skip(start)
                .filter_map(|(index, line)| {
                    let pos = line.find(&pattern)?;
                    let mut from = pos.saturating_sub(40);
                    while !line.is_char_boundary(from) {
                        from += 1;
                    }
                    Some((index, json!({"path":name,"line":index+1,"text":clipped(&line[from..],256)})))
                })
                .take(remaining + 1)
                .collect::<Vec<_>>()
        })
        .await?;
        for (line, hit) in hits {
            let bytes = hit.to_string().len() + 1;
            if matches.len() == limit as usize || length + bytes > 1900 {
                return Ok(json!({"matches":matches,"truncated":true,
                    "nextCursor":{"path":hit["path"],"line":line}}));
            }
            length += bytes;
            matches.push(hit);
        }
    }
    Ok(match next_file {
        Some(path) => json!({"matches":matches,"truncated":true,"nextCursor":{"path":path,"line":0}}),
        None => json!({"matches":matches,"truncated":false}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_long_context_line_has_lossless_utf8_pages() {
        let text = "x".repeat(1799) + &"中文".repeat(601) + "尾";
        let mut byte = 0;
        let mut joined = String::new();
        loop {
            let page = text_page(&text, "/conversation/messages/17.txt", 0, byte, 8).unwrap();
            joined.push_str(page["content"].as_str().unwrap());
            let Some(path) = page["nextPath"].as_str() else {
                break;
            };
            byte = path
                .trim_end_matches(".txt")
                .rsplit_once('-')
                .unwrap()
                .1
                .parse()
                .unwrap();
            assert!(text.is_char_boundary(byte));
            assert_eq!(byte, joined.len());
        }
        assert_eq!(joined, text);
    }
}
