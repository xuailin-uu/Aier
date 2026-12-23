use super::actions::Operation;
use super::*;
use crate::contracts::{FileSearchRequest, FileSearchResponse, FileSearchResult};
use crate::modules::windows_path::wsl_distribution_for_path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

static WSL_SEARCH: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "file.wsl_search_failed",
        "无法搜索 WSL，请检查发行版的 find、stdbuf、timeout 和目录访问权限",
    )
}

fn cancelled() -> AppErrorDto {
    AppErrorDto::new("file.operation_cancelled", "搜索已取消")
}

pub(super) fn search(
    scope: &DirectoryScopeState,
    op: &Operation,
    token: &CancellationToken,
    request: &FileSearchRequest,
    matcher: &regex::Regex,
    filter: Option<&str>,
) -> AppResult<FileSearchResponse> {
    let distribution = wsl_distribution_for_path(&scope.root).ok_or_else(unavailable)?;
    if scope.session_id != format!("file-manager:wsl:{distribution}") {
        return Err(unavailable());
    }
    // Already on the bounded file worker. Traverse inside the distribution to avoid
    // one UNC round trip per file. Never interpolate input into a shell expression.
    let started = Instant::now();
    let runtime = tokio::runtime::Handle::current();
    let work = async {
        let _permit = tokio::select! {
            result = WSL_SEARCH.acquire() => result.map_err(|_| cancelled())?,
            _ = token.cancelled() => return Err(cancelled()),
            _ = op.cancel.cancelled() => return Err(cancelled()),
        };
        op.check()?;
        if token.is_cancelled() || scope.cancellation.is_cancelled() {
            return Err(cancelled());
        }
        let mut command =
            crate::infrastructure::platform::windows::file_actions::wsl_find(&distribution);
        let term = request.query.trim();
        if !term.is_empty() && !request.regex && !term.contains(['[', ']', '*', '?', '\\', '\0']) {
            command
                .arg(if request.match_case {
                    "-name"
                } else {
                    "-iname"
                })
                .arg(format!("*{term}*"));
        }
        if let Some(extensions) = filter {
            command.args(["-type", "f", "("]);
            for (index, extension) in extensions.split(';').enumerate() {
                if index > 0 {
                    command.arg("-o");
                }
                command.arg("-iname").arg(format!("*.{extension}"));
            }
            command.arg(")");
        }
        let mut child = command
            .args(["-printf", r"%y%p\0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| unavailable())?;
        let mut results = FileSearchResponse {
            request_id: uuid::Uuid::new_v4().to_string(),
            items: vec![],
            total_count: 0,
            offset: request.offset,
            has_more: false,
            partial: false,
            elapsed_ms: 0,
        };
        let scan = async {
            let mut pipe = BufReader::new(child.stdout.take().ok_or_else(unavailable)?);
            let mut record = Vec::new();
            let mut budget = 384 * 1024 * 1024_u64;
            loop {
                record.clear();
                let n = (&mut pipe)
                    .take(8192)
                    .read_until(0, &mut record)
                    .await
                    .map_err(|_| unavailable())?;
                if n == 0 {
                    break;
                }
                if record.pop() != Some(0) || n as u64 > budget {
                    return Err(unavailable());
                }
                budget -= n as u64;
                let Ok(raw) = std::str::from_utf8(&record) else {
                    continue;
                };
                let Some((is_directory, relative)) = checked_record(raw) else {
                    continue;
                };
                let name = relative.rsplit('/').next().unwrap_or_default();
                if !matcher.is_match(name) {
                    continue;
                }
                if let Some(extensions) = filter {
                    let ext = Path::new(name)
                        .extension()
                        .and_then(OsStr::to_str)
                        .unwrap_or_default();
                    if is_directory || !extensions.split(';').any(|e| e.eq_ignore_ascii_case(ext)) {
                        continue;
                    }
                }
                results.total_count += 1;
                if results.total_count <= request.offset {
                    continue;
                }
                if results.items.len() == usize::from(request.limit) {
                    results.partial = true;
                    results.has_more = request.offset + (results.items.len() as u64) < 10240;
                    return Ok(false);
                }
                let path = scope.root.join(relative.replace('/', "\\"));
                ensure_lexically_within(&scope.root, &path)?;
                results.items.push(FileSearchResult {
                    drive_id: format!("wsl:{distribution}"),
                    name: name.into(),
                    parent_path: path
                        .parent()
                        .unwrap_or(&scope.root)
                        .to_string_lossy()
                        .into_owned(),
                    display_path: path.to_string_lossy().into_owned(),
                    is_directory,
                    is_symlink: false,
                    size_bytes: None,
                    modified_at: None,
                });
            }
            let status = child.wait().await.map_err(|_| unavailable())?;
            if !status.success() {
                if results.items.is_empty() {
                    return Err(match status.code() {
                        Some(124 | 137) => AppErrorDto::new(
                            "file.operation_timeout",
                            "WSL 搜索超时，请在更具体的文件夹中搜索",
                        ),
                        Some(1) => AppErrorDto::new(
                            "file.wsl_search_incomplete",
                            "部分目录无权访问，未在可读范围内找到匹配项",
                        ),
                        _ => unavailable(),
                    });
                }
                results.partial = true;
            }
            Ok(true)
        };
        let result = tokio::select! {
            result = scan => result,
            _ = token.cancelled() => Err(cancelled()),
            _ = scope.cancellation.cancelled() => Err(cancelled()),
            _ = op.cancel.cancelled() => Err(cancelled()),
            _ = tokio::time::sleep_until(op.deadline.into()) => Err(AppErrorDto::new("file.operation_timeout","WSL 搜索超时，请缩小范围")),
        };
        if !matches!(result, Ok(true)) {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        result?;
        results.elapsed_ms = elapsed_millis(started) as i64;
        Ok(results)
    };
    runtime.block_on(work)
}

fn checked_record(raw: &str) -> Option<(bool, &str)> {
    let (directory, relative) = if let Some(path) = raw.strip_prefix("d/") {
        (true, path)
    } else {
        (false, raw.strip_prefix("f/")?)
    };
    if relative.contains(['\\', ':'])
        || relative.chars().any(char::is_control)
        || relative
            .split('/')
            .any(|part| matches!(part, "" | "." | ".." | ".tools-desktop-recovery"))
    {
        return None;
    }
    Some((directory, relative))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "Windows with an explicitly selected running WSL distribution"]
    async fn file_manager_native_wsl_search() {
        let name = std::env::var("TOOLBOX_TEST_RUNNING_DISTRO").unwrap();
        let tasks = crate::tasks::TaskRegistry::default();
        let files = FileBrowserService::new(TerminalService::new(tasks.clone()).unwrap());
        let id = format!("wsl:{name}");
        let scope = files.open_computer_scope(&id).unwrap();
        assert!(files.action_path(&scope.root_ref).is_err());
        let dir = tempfile::Builder::new()
            .prefix("wsl-search-")
            .tempdir_in(format!(r"\\wsl.localhost\{name}\tmp"))
            .unwrap();
        let query = format!("WSL-查找-{}", uuid::Uuid::new_v4());
        for suffix in ["a.log", "b.log"] {
            fs::write(dir.path().join(format!("{query}-{suffix}")), b"").unwrap();
        }
        let result = files
            .search_folder(
                scope.root_ref,
                Some(FileSearchRequest {
                    query: query.clone(),
                    drive_ids: vec![],
                    regex: false,
                    match_case: false,
                    file_type: None,
                    limit: 1,
                    offset: 0,
                }),
                tasks,
                Arc::new(tokio::sync::Semaphore::new(1)),
            )
            .await
            .unwrap()
            .unwrap();
        assert!(result.has_more && result.partial);
        let item = result
            .items
            .iter()
            .find(|r| r.name.starts_with(&query))
            .unwrap();
        assert_eq!(item.drive_id, id);
        let dir = files
            .resolve_directory_path(&scope.initial_ref, &item.parent_path)
            .unwrap();
        assert!(
            files
                .list_entries(&dir.directory_ref)
                .unwrap()
                .entries
                .iter()
                .any(|e| e.name == item.name)
        );
    }

    #[test]
    fn accepts_only_normal_distribution_entries() {
        assert_eq!(
            checked_record("f/home/我/a b"),
            Some((false, "home/我/a b"))
        );
        for invalid in [
            "d//server",
            "f/../foo",
            "f/a:b",
            "l/link",
            r"f/C:\temp",
            "f/x/.tools-desktop-recovery/y",
        ] {
            assert!(checked_record(invalid).is_none());
        }
    }
}
