use super::*;
use http::{Method, Request, Response, StatusCode, header};
#[cfg(feature = "desktop")]
use tauri::Manager;

const CHUNK: u64 = 2 * 1024 * 1024;
type Reply = Response<Vec<u8>>;

fn error(status: StatusCode) -> Reply {
    let mut response = Response::new(Vec::new());
    *response.status_mut() = status;
    response
}

#[cfg(feature = "desktop")]
pub(crate) fn register<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol(
        "toolboxmedia",
        |context, request, responder| {
            let state = context.app_handle().try_state::<crate::app::AppState>();
            let Some(state) = state.filter(|_| context.webview_label() == "main") else {
                responder.respond(error(StatusCode::FORBIDDEN));
                return;
            };
            let files = state.files.clone();
            let slots = state.blocking_slots.clone();
            tauri::async_runtime::spawn(async move {
                let Ok(permit) = slots.acquire_owned().await else {
                    responder.respond(error(StatusCode::SERVICE_UNAVAILABLE));
                    return;
                };
                let answer = tauri::async_runtime::spawn_blocking(move || {
                    let _permit = permit;
                    serve(&files, &request).unwrap_or_else(|| error(StatusCode::NOT_FOUND))
                })
                .await;
                responder
                    .respond(answer.unwrap_or_else(|_| error(StatusCode::INTERNAL_SERVER_ERROR)));
            });
        },
    )
}

fn serve(files: &FileBrowserService, request: &Request<Vec<u8>>) -> Option<Reply> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return Some(error(StatusCode::METHOD_NOT_ALLOWED));
    }
    let entry = request.uri().path().strip_prefix('/')?;
    uuid::Uuid::parse_str(entry).ok()?;
    let (handle, scope) = files.resolve(entry).ok()?;
    if !scope.session_id.starts_with("file-manager:") || scope.cancellation.is_cancelled() {
        return None;
    }
    let (path, metadata) = validate_in_scope_with_metadata(&scope, &handle.path, false).ok()?;
    let (kind, mime) = preview_format(&path.extension()?.to_str()?.to_ascii_lowercase());
    if !metadata.is_file() || !matches!(kind, FilePreviewKind::Video | FilePreviewKind::Audio) {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, mime?)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if request.method() == Method::HEAD {
        return response
            .header(header::CONTENT_LENGTH, size)
            .body(Vec::new())
            .ok();
    }
    let range = request.headers().get(header::RANGE);
    let Some((start, end)) = byte_range(range.map(|v| v.to_str().unwrap_or_default()), size) else {
        return response
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{size}"))
            .body(Vec::new())
            .ok();
    };
    let mut bytes = vec![0; usize::try_from(end - start + 1).ok()?];
    file.seek(SeekFrom::Start(start)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    let response = if range.is_some() || size > CHUNK {
        response
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))
    } else {
        response
    };
    response
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(bytes)
        .ok()
}

fn byte_range(range: Option<&str>, size: u64) -> Option<(u64, u64)> {
    let last = size.checked_sub(1)?;
    let (from, to) = range
        .unwrap_or("bytes=0-")
        .strip_prefix("bytes=")?
        .split_once('-')?;
    let (start, end) = if from.is_empty() {
        let suffix = to.parse::<u64>().ok()?;
        (size.saturating_sub(suffix.min(CHUNK)), last)
    } else {
        let start = from.parse::<u64>().ok()?;
        (
            start,
            if to.is_empty() {
                last
            } else {
                to.parse::<u64>().ok()?.min(last)
            },
        )
    };
    (start <= end).then_some((start, end.min(start.saturating_add(CHUNK - 1))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supports_bounded_seek_suffix_and_invalid_ranges() {
        assert_eq!(byte_range(Some("bytes=0-"), u64::MAX), Some((0, CHUNK - 1)));
        assert_eq!(byte_range(Some("bytes=4-7"), 6), Some((4, 5)));
        assert_eq!(byte_range(Some("bytes=-2"), 601), Some((599, 600)));
        for bad in [
            "bytes=2-1",
            "bytes=1-2,6-9",
            "bytes=-0",
            "bytes=9-",
            "other=0-",
        ] {
            assert_eq!(byte_range(Some(bad), 9), None);
        }
        assert_eq!(byte_range(None, 0), None);
    }

    #[test]
    fn large_video_is_streamed_only_by_scoped_media_handle() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let terminal = TerminalService::new(crate::tasks::TaskRegistry::default()).unwrap();
        let files = FileBrowserService::new(terminal.clone());
        let scope = files
            .open_rooted_scope(
                "file-manager:D",
                root.clone(),
                root.clone(),
                root.clone(),
                FileProviderKind::Windows,
                false,
            )
            .unwrap();
        let mut file = fs::File::create(root.join("a.mp4")).unwrap();
        file.seek(SeekFrom::Start(MAX_BINARY_PREVIEW_BYTES + 5))
            .unwrap();
        file.write_all(b"test").unwrap();
        let entry = files.describe(&scope.id, root.join("a.mp4")).unwrap();
        let preview = files.read_preview(&entry.entry_ref).unwrap();
        assert_eq!(preview.kind, FilePreviewKind::Video);
        assert!(preview.data_url.is_none());
        let request = |id: &str| {
            Request::builder()
                .uri(format!("/{id}"))
                .header(header::RANGE, "bytes=-4")
                .body(Vec::new())
                .unwrap()
        };
        let result = serve(&files, &request(&entry.entry_ref)).unwrap();
        assert_eq!(result.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(result.body(), b"test");
        let text = files.create_file(&scope.root_ref, "x.html").unwrap();
        assert!(serve(&files, &request(&text.entry_ref)).is_none());
        assert!(serve(&files, &request("a.mp4")).is_none());
        files.shutdown();
        assert!(serve(&files, &request(&entry.entry_ref)).is_none());
        terminal.shutdown();
    }
}
