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
    if !path.ends_with(".txt") || !(1..=8).contains(&limit) {
        return Err(invalid());
    }
    let Some(file) = scope.store.context_paths(path, "", "*", 1).await?.pop() else {
        return Ok(json!({"error":"File unavailable in this conversation."}));
    };
    with_text(scope, file, move |text| {
        let total = text.split('\n').count();
        let start = (offset as usize).min(total);
        let mut lines = Vec::new();
        let mut size = 0;
        for line in text.split('\n').skip(start).take(limit as usize) {
            if !lines.is_empty() && size + 1 + line.len() > 1800 { break; }
            let line = clipped(line, 1800);
            size += line.len() + 1;
            lines.push(line);
        }
        let end = start + lines.len();
        let mut page = json!({"content":lines.join("\n"),"startLine":start+1,"endLine":end,"totalLines":total});
        if end < total { page["nextOffset"] = json!(end); }
        page
    }).await
}

pub(super) async fn grep(
    scope: &Scope<'_>,
    path: &str,
    pattern: String,
    glob: Option<String>,
    limit: u32,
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
    let files = scope
        .store
        .context_paths(path, &pattern, glob, limit + 1)
        .await?;
    let mut matches = Vec::new();
    let mut length = 2;
    let truncated = files.len() > limit as usize;
    for file in files.into_iter().take(limit as usize) {
        let pattern = pattern.clone();
        let name = file.path.clone();
        let remaining = limit as usize - matches.len();
        let hits = with_text(scope, file, move |text| {
            text.split('\n')
                .enumerate()
                .filter_map(|(index, line)| {
                    let pos = line.find(&pattern)?;
                    let mut from = pos.saturating_sub(40);
                    while !line.is_char_boundary(from) {
                        from += 1;
                    }
                    Some(json!({"path":name,"line":index+1,"text":clipped(&line[from..],256)}))
                })
                .take(remaining + 1)
                .collect::<Vec<_>>()
        })
        .await?;
        for hit in hits {
            let bytes = hit.to_string().len() + 1;
            if matches.len() == limit as usize || length + bytes > 1900 {
                return Ok(json!({"matches":matches,"truncated":true}));
            }
            length += bytes;
            matches.push(hit);
        }
    }
    Ok(json!({"matches":matches,"truncated":truncated}))
}
