//! Serve an explicitly selected local web entry independently of a Bash lease.
use super::projects::{ProjectRun, blocking, browser};
use crate::{
    error::{AppErrorDto, AppResult, ResultExt},
    tasks::{TaskRegistry, TaskState},
};
use futures::StreamExt;
use http_body_util::{BodyExt, Empty, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Frame, Incoming},
    header::{CONTENT_LENGTH, CONTENT_TYPE, HOST},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use std::{convert::Infallible, io, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{Mutex, Semaphore},
    task::{JoinHandle, JoinSet},
};
use tokio_util::{io::ReaderStream, sync::CancellationToken};

type Body = UnsyncBoxBody<Bytes, io::Error>;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum PreviewRequest {
    Open {
        path: String,
        #[serde(default)]
        assets: bool,
    },
    Stop,
}

#[derive(Default)]
pub(super) struct PreviewService {
    active: Mutex<Option<PreviewRun>>,
}
struct PreviewRun {
    owner: String,
    path: String,
    assets: bool,
    target: Arc<Target>,
    url: String,
    ready: bool,
    stop: CancellationToken,
    join: JoinHandle<()>,
}
impl Drop for PreviewRun {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

struct Target {
    directory: browser::PreviewDirectory,
    token: String,
    host: String,
}

fn receipt(url: &str) -> serde_json::Value {
    serde_json::json!({ "status": "ready", "url": url })
}

fn unavailable() -> AppErrorDto {
    AppErrorDto::new("ai.web_preview_unavailable", "本地网页预览未就绪")
}

impl PreviewService {
    pub(super) async fn open(
        &self,
        owner: &str,
        project: Arc<ProjectRun>,
        path: String,
        assets: bool,
        tasks: &TaskRegistry,
        slots: Arc<Semaphore>,
    ) -> AppResult<serde_json::Value> {
        let source_path = path.clone();
        let directory = blocking(slots.clone(), move || {
            browser::PreviewDirectory::open(&project, &source_path, assets)
        })
        .await?;
        let mut active = self.active.lock().await;
        if let Some(current) = active.as_ref()
            && current.owner == owner
            && current.path == path
            && current.assets == assets
            && current.target.directory.same_source(&directory)
            && current.ready
            && !current.join.is_finished()
        {
            return Ok(receipt(&current.url));
        }
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .app_error("ai.web_preview_unavailable", "无法创建本地网页预览入口")?;
        let address = listener.local_addr().map_err(|_| unavailable())?;
        let target = Arc::new(Target {
            directory,
            token: uuid::Uuid::new_v4().to_string(),
            host: address.to_string(),
        });
        let url = format!("http://{address}/{}/", target.token);
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| unavailable())?;
        if let Some(mut previous) = active.take() {
            previous.stop.cancel();
            let _ = (&mut previous.join).await;
        }
        let registration = tasks.register(owner, "web_preview");
        let stop = registration.cancellation.clone();
        let opening = stop.clone().drop_guard();
        let task_stop = stop.clone();
        let task_target = target.clone();
        let registry = tasks.clone();
        let id = registration.id;
        let join = tokio::spawn(async move {
            registry.set_state(&id, TaskState::Running);
            serve(listener, task_target, slots, task_stop).await;
            registry.remove(&id);
        });
        *active = Some(PreviewRun {
            owner: owner.into(),
            path,
            assets,
            target,
            url: url.clone(),
            ready: false,
            stop,
            join,
        });
        let verified = client
            .head(&url)
            .send()
            .await
            .is_ok_and(|response| response.status() == StatusCode::OK);
        if !verified {
            if let Some(mut current) = active.take() {
                current.stop.cancel();
                let _ = (&mut current.join).await;
            }
            return Err(unavailable());
        }
        if let Some(current) = active.as_mut() {
            current.ready = true;
        }
        opening.disarm();
        Ok(receipt(&url))
    }

    pub(super) async fn stop(&self, owner: Option<&str>, url: Option<&str>) -> bool {
        let mut active = self.active.lock().await;
        if !active.as_ref().is_some_and(|entry| {
            owner.is_none_or(|expected| entry.owner == expected)
                && url.is_none_or(|expected| entry.url == expected)
        }) {
            return false;
        }
        if let Some(mut current) = active.take() {
            current.stop.cancel();
            let _ = (&mut current.join).await;
        }
        true
    }
}

async fn serve(
    listener: TcpListener,
    target: Arc<Target>,
    slots: Arc<Semaphore>,
    stop: CancellationToken,
) {
    // Only the existing companion preview is published. Keep its open HTTP
    // connections within the same four-way resource budget as file work.
    let mut connections = JoinSet::new();
    const MAX_CONNECTIONS: usize = 4;
    loop {
        tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            _ = connections.join_next(), if !connections.is_empty() => {},
            connection = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let Ok((stream, _)) = connection else { break };
                let target = target.clone();
                let slots = slots.clone();
                connections.spawn(async move {
                    let service = service_fn(move |req| respond(req, target.clone(), slots.clone()));
                    let _ = http1::Builder::new().max_buf_size(16 * 1024)
                        .timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(5))
                        .keep_alive(false).serve_connection(TokioIo::new(stream), service).await;
                });
            }
        }
    }
    drop(listener);
    connections.shutdown().await;
}

async fn respond(
    request: Request<Incoming>,
    target: Arc<Target>,
    slots: Arc<Semaphore>,
) -> Result<Response<Body>, Infallible> {
    let head = request.method() == Method::HEAD;
    if !head && request.method() != Method::GET {
        return Ok(empty(StatusCode::METHOD_NOT_ALLOWED));
    }
    if request.uri().authority().is_some()
        || request
            .headers()
            .get(HOST)
            .and_then(|value| value.to_str().ok())
            != Some(&target.host)
    {
        return Ok(empty(StatusCode::NOT_FOUND));
    }
    let Some(path) = request.uri().path().strip_prefix('/') else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    let prefix = format!("{}/", target.token);
    let path = if let Some(path) = path.strip_prefix(&prefix) {
        path
    } else if !path.is_empty()
        && request
            .headers()
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            == Some("same-origin")
    {
        // A browser's root-relative asset request can omit the capability
        // path after it has entered the page on this unique origin.
        path
    } else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    let path = if path.is_empty() {
        Some(Vec::new())
    } else {
        path.split('/')
            .map(decode_segment)
            .collect::<Option<Vec<_>>>()
    };
    let Some(path) = path else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    let Ok((file, length, mime)) = blocking(slots, move || target.directory.file(&path)).await
    else {
        return Ok(empty(StatusCode::NOT_FOUND));
    };
    let mut response = if head {
        empty(StatusCode::OK)
    } else {
        let file = tokio::fs::File::from_std(file);
        let body = StreamBody::new(ReaderStream::new(file).map(|chunk| chunk.map(Frame::data)));
        Response::new(body.boxed_unsync())
    };
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, http::HeaderValue::from_static(mime));
    headers.insert(CONTENT_LENGTH, http::HeaderValue::from(length));
    headers.insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        "x-content-type-options",
        http::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "referrer-policy",
        http::HeaderValue::from_static("no-referrer"),
    );
    Ok(response)
}

fn empty(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(
        Empty::<Bytes>::new()
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *response.status_mut() = status;
    response
}

fn decode_segment(value: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(value.len());
    let mut chars = value.bytes();
    while let Some(byte) = chars.next() {
        if byte == b'%' {
            let high = (chars.next()? as char).to_digit(16)?;
            let low = (chars.next()? as char).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preview_survives_the_tool_call_and_releases_its_listener_on_close() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path();
        std::fs::write(source.join(".toolbox-project"), "preview-fixture").unwrap();
        let out = source.join("dist");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(
            out.join("index.html"),
            r#"<script type="module" src="./main.js"></script>"#,
        )
        .unwrap();
        std::fs::write(out.join("main.js"), "document.body.textContent = 'loaded';").unwrap();
        std::fs::write(out.join(".hidden.json"), "{}").unwrap();
        std::fs::write(source.join("outside.js"), "outside").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(source.join("outside.js"), out.join("link.js")).unwrap();

        let project = Arc::new(ProjectRun::open(source, "preview-fixture").unwrap());
        let service = PreviewService::default();
        let tasks = TaskRegistry::default();
        let slots = Arc::new(Semaphore::new(4));
        let result = service
            .open(
                "conversation",
                project.clone(),
                "/project/dist/index.html".into(),
                true,
                &tasks,
                slots.clone(),
            )
            .await
            .unwrap();
        let url = result["url"].as_str().unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page = client.get(url).send().await.unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        assert!(page.text().await.unwrap().contains("./main.js"));
        let javascript = client.get(format!("{url}main.js")).send().await.unwrap();
        assert_eq!(javascript.status(), StatusCode::OK);
        assert!(javascript.text().await.unwrap().contains("loaded"));
        for path in [
            ".hidden.json",
            "%2e%2e%2foutside.js",
            "bad%GG",
            "not-found.js",
            "link.js",
        ] {
            let response = client.get(format!("{url}{path}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
        assert_eq!(
            client
                .get(url)
                .header(HOST, "unrelated.test")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            client.post(url).send().await.unwrap().status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
        let absolute_asset = reqwest::Url::parse(url).unwrap().join("/main.js").unwrap();
        assert_eq!(
            client
                .get(absolute_asset.clone())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            client
                .get(absolute_asset)
                .header("sec-fetch-site", "same-origin")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let restarted = service
            .open(
                "conversation",
                project,
                "/project/dist/index.html".into(),
                true,
                &tasks,
                slots,
            )
            .await
            .unwrap();
        assert_eq!(result, restarted);
        assert!(!service.stop(Some("other-conversation"), None).await);
        assert!(service.stop(None, Some(url)).await);
        assert!(client.get(url).send().await.is_err());
        assert!(!tasks.active_counts().contains_key("web_preview"));
    }
}
