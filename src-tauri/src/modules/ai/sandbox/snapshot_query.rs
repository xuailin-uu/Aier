//! Fast path for the locked BaseSandbox text reader and literal grep. Keep the
//! SDK's output parser and MIME filtering. Only inspect the authorized snapshot,
//! never resolve a model-supplied path against the host filesystem.
use super::*;
use std::fmt::Write as _;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Query {
    Read {
        path: String,
        offset: usize,
        limit: usize,
    },
    Grep {
        path: String,
        pattern: String,
    },
}

fn utf8(encoded: &str) -> Option<String> {
    let text = String::from_utf8(decode(encoded).ok()?).ok()?;
    (!text.contains('\0')).then_some(text)
}

impl Query {
    fn output(&self, files: &Files, stop: &CancellationToken) -> Option<String> {
        let mut out = String::new();
        match self {
            Query::Read {
                path,
                offset,
                limit,
            } => {
                path_scope(path).ok()?;
                let text = utf8(files.get(path)?)?;
                if text.is_empty() {
                    return Some("System reminder: File exists but has empty contents\n".into());
                }
                let mut total = 0;
                let end = offset.saturating_add(*limit);
                for line in text.split_terminator('\n') {
                    if total % 1024 == 0 && stop.is_cancelled() {
                        return None;
                    }
                    total += 1;
                    if total > *offset && total <= end {
                        writeln!(out, "{total:6}\t{line}").ok()?;
                        if out.len() > crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES {
                            return None;
                        }
                    }
                }
                writeln!(out, "__DEEPAGENTS_READ_METADATA__\t{total}").ok()?;
            }
            Query::Grep { path, pattern } => {
                let path = path.trim_end_matches('/');
                if !(matches!(path, "/work" | "/project" | "/external") || path_scope(path).is_ok())
                    || pattern.is_empty()
                    || pattern.contains(['\r', '\n', '\0'])
                {
                    return None;
                }
                let prefix = format!("{path}/");
                let mut any = false;
                for (file, encoded) in files {
                    if file != path && !file.starts_with(&prefix) {
                        continue;
                    }
                    any = true;
                    let text = utf8(encoded)?;
                    for (idx, line) in text.split_terminator('\n').enumerate() {
                        if idx % 1024 == 0 && stop.is_cancelled() {
                            return None;
                        }
                        if line.contains(pattern) {
                            writeln!(out, "{file}:{}:{line}", idx + 1).ok()?;
                            if out.len() > crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES {
                                return None;
                            }
                        }
                    }
                }
                if !any {
                    return None;
                }
            }
        }
        Some(out)
    }
}

impl Sandbox {
    pub(super) async fn snapshot_query(
        &mut self,
        scope: &Scope<'_>,
        tool: &str,
        query: Query,
    ) -> AppResult<Option<Value>> {
        if !matches!(
            (tool, &query),
            ("read_file", Query::Read { .. }) | ("grep", Query::Grep { .. })
        ) {
            return Err(invalid());
        }
        let files = std::mem::take(&mut self.files);
        let cancel = scope.cancellation.clone();
        let (files, output) = file_workers::FileWorkers::new(&scope.slots)
            .run(cancel.clone(), move || {
                let result = query.output(&files, &cancel);
                Ok((files, result))
            })
            .await?;
        self.files = files;
        if scope.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("ai.cancelled", "任务已取消"));
        }
        Ok(output.map(|stdout| {
            Run {
                stdout,
                exit_code: Some(0),
                ..Run::default()
            }
            .response(self.partial, self.listing_truncated)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_query_matches_sdk_line_numbers_literal_search_and_boundaries() {
        let file = "/project/src/报告.txt";
        let files = Files::from([
            (
                file.into(),
                STANDARD.encode("first\r\na+b: 甲\r\nthird\nlast a+b"),
            ),
            ("/project/src-other/x".into(), STANDARD.encode("a+b")),
            ("/work/binary".into(), STANDARD.encode(b"bad\0")),
            ("/work/empty".into(), String::new()),
        ]);
        let token = CancellationToken::new();
        let read = |path: &str, offset, limit| {
            Query::Read {
                path: path.into(),
                offset,
                limit,
            }
            .output(&files, &token)
        };
        assert_eq!(
            read(file, 1, 2).unwrap(),
            "     2\ta+b: 甲\r\n     3\tthird\n__DEEPAGENTS_READ_METADATA__\t4\n"
        );
        assert_eq!(
            read(file, 4, 10).unwrap(),
            "__DEEPAGENTS_READ_METADATA__\t4\n"
        );
        assert!(
            read("/work/empty", 0, 20)
                .unwrap()
                .contains("empty contents")
        );
        for path in ["/project/../outside", "/work/missing", "/work/binary"] {
            assert!(read(path, 0, 10).is_none());
        }
        let grep = |pattern: &str| {
            Query::Grep {
                path: "/project/src".into(),
                pattern: pattern.into(),
            }
            .output(&files, &token)
        };
        assert_eq!(
            grep("a+b").unwrap(),
            format!("{file}:2:a+b: 甲\r\n{file}:4:last a+b\n")
        );
        assert_eq!(grep("absent").unwrap(), "");
        assert!(grep("multi\nline").is_none());
        token.cancel();
        assert!(grep("a+b").is_none());
    }
}
