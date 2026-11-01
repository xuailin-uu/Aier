//! Bounded, ID-scoped operations on the in-memory capture ring.
use super::*;
use base64::Engine;
use std::{collections::HashSet, net::SocketAddr};

const MAX_EXPORT: usize = 4 * 1024 * 1024;
fn ids_set(ids: &[u32]) -> AppResult<HashSet<u32>> {
    if ids.is_empty() || ids.len() > store::MAX_RECORDS || ids.contains(&0) {
        return Err(error("invalid_selection", "请选择 1–300 条有效捕获记录"));
    }
    Ok(ids.iter().copied().collect())
}
fn replay_count(selected: usize, options: CaptureReplayOptions) -> AppResult<u32> {
    if selected == 0 || selected > store::MAX_RECORDS {
        return Err(error("invalid_selection", "请选择 1–300 条有效捕获记录"));
    }
    if !(1..=1500).contains(&options.times) {
        return Err(error("invalid_repeat", "重发次数必须为 1–1500 的整数"));
    }
    let count = selected as u32 * u32::from(options.times);
    if count > 1500 {
        return Err(error(
            "invalid_repeat",
            "选中记录的重发总次数不能超过 1500 次",
        ));
    }
    if options.delay_ms > 60_000 || options.interval_ms > 60_000 {
        return Err(error(
            "invalid_replay_timing",
            "延时和间隔必须为 0–60000ms 的整数",
        ));
    }
    let waiting =
        u64::from(options.delay_ms) + u64::from(options.interval_ms) * u64::from(count - 1);
    if waiting >= 120_000 {
        return Err(error(
            "invalid_replay_timing",
            "延时与间隔的总等待时间须小于 120000ms",
        ));
    }
    Ok(count)
}
fn target(value: &str) -> AppResult<reqwest::Url> {
    let invalid = || error("invalid_target", "捕获记录不是可访问的 HTTP/HTTPS 地址");
    if value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(value).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn retained_header(name: &str) -> bool {
    !matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "connection"
            | "proxy-connection"
            | "proxy-authorization"
            | "transfer-encoding"
            | "upgrade"
            | "keep-alive"
            | "te"
            | "trailer"
    )
}
struct RequestCopy {
    method: reqwest::Method,
    url: reqwest::Url,
    headers: reqwest::header::HeaderMap,
    body: Vec<u8>,
}
impl CaptureService {
    pub fn mutate(&self, request: CaptureMutationRequest) -> AppResult<()> {
        let ids = ids_set(&request.ids)?;
        let mut store = self.inner.store.lock();
        let retained: HashSet<u32> = store
            .records
            .iter()
            .map(|r| r.lock().data.summary.id)
            .collect();
        if !ids.is_subset(&retained) {
            return Err(error("not_found", "部分记录已被清除或淘汰，请重新选择"));
        }
        match request.action {
            CaptureMutation::Delete => store
                .records
                .retain(|r| !ids.contains(&r.lock().data.summary.id)),
            action => {
                for record in &store.records {
                    let mut record = record.lock();
                    if ids.contains(&record.data.summary.id) {
                        match action {
                            CaptureMutation::Favorite(value) => {
                                record.data.summary.favorite = value
                            }
                            CaptureMutation::Highlight(value) => {
                                record.data.summary.highlight = value
                            }
                            CaptureMutation::Delete => {}
                        }
                    }
                }
            }
        }
        store.changed();
        self.inner.changed.notify_one();
        Ok(())
    }
    fn request_copies(&self, ids: &[u32], public: bool) -> AppResult<Vec<RequestCopy>> {
        let wanted = ids_set(ids)?;
        let store = self.inner.store.lock();
        let mut result = Vec::with_capacity(wanted.len());
        for id in ids
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
        {
            let record = store
                .records
                .iter()
                .find(|r| r.lock().data.summary.id == id)
                .ok_or_else(|| error("not_found", "部分记录已被清除或淘汰，请重新选择"))?
                .lock();
            if !record.request_complete
                || record.data.request_truncated
                || record.data.summary.state != "completed"
                || record.data.summary.method == "CONNECT"
                || record.data.summary.protocol == "WebSocket"
                || record
                    .data
                    .summary
                    .content_type
                    .starts_with("text/event-stream")
            {
                return Err(error(
                    "incomplete_request",
                    "仅支持已完成且请求正文完整的普通 HTTP/HTTPS 记录",
                ));
            }
            if !public && (record.protected || record.redactor.is_some()) {
                return Err(error(
                    "collection_replay_required",
                    "此记录来自含受保护配置的集合接口，请在集合中重新发送",
                ));
            }
            let data = if public {
                record.snapshot()
            } else {
                record.data.clone()
            };
            let hop_names: HashSet<String> = data
                .request_headers
                .iter()
                .filter(|header| header.name.eq_ignore_ascii_case("connection"))
                .flat_map(|header| {
                    header
                        .value
                        .split(',')
                        .map(|name| name.trim().to_ascii_lowercase())
                })
                .collect();
            let mut headers = reqwest::header::HeaderMap::new();
            for header in &data.request_headers {
                if !retained_header(&header.name)
                    || hop_names.contains(&header.name.to_ascii_lowercase())
                {
                    continue;
                }
                let name = reqwest::header::HeaderName::from_bytes(header.name.as_bytes())
                    .map_err(|_| error("invalid_header", "请求头无法安全重建"))?;
                let value = reqwest::header::HeaderValue::from_str(&header.value)
                    .map_err(|_| error("invalid_header", "请求头无法安全重建"))?;
                headers.append(name, value);
            }
            result.push(RequestCopy {
                method: reqwest::Method::from_bytes(data.summary.method.as_bytes())
                    .map_err(|_| error("invalid_method", "请求方法无效"))?,
                url: target(&data.summary.url)?,
                headers,
                body: if public && data.summary.collection_source.is_some() {
                    crate::modules::api_collections::http_transport::redact(
                        &record.request,
                        record.redactor.as_deref(),
                        super::store::MAX_PREVIEW,
                    )
                    .0
                } else {
                    record.request.clone()
                },
            });
        }
        Ok(result)
    }
    pub fn export_curl(&self, ids: Vec<u32>) -> AppResult<String> {
        let _gate = self
            .replay_gate
            .try_acquire()
            .map_err(|_| error("replay_busy", "已有导出或重发任务，请稍后再试"))?;
        let requests = self.request_copies(&ids, true)?;
        let mut output = String::new();
        for request in requests {
            let mut command = format!(
                "curl --globoff --request {} --url {}",
                quote(request.method.as_str()),
                quote(request.url.as_str())
            );
            for (name, value) in &request.headers {
                let value = value
                    .to_str()
                    .map_err(|_| error("invalid_header", "请求头无法安全导出"))?;
                command.push_str(&format!(" --header {}", quote(&format!("{name}: {value}"))));
            }
            if !request.body.is_empty() {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&request.body);
                if !request.headers.contains_key(reqwest::header::CONTENT_TYPE) {
                    command.push_str(" --header 'Content-Type:'");
                }
                command = format!(
                    "printf '%s' {} | base64 --decode | {command} --data-binary @-",
                    quote(&encoded)
                );
            }
            if output.len() + command.len() + 2 > MAX_EXPORT {
                return Err(error(
                    "export_limit",
                    "复制内容超过 4 MiB，请减少选择的记录",
                ));
            }
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str(&command);
        }
        Ok(output)
    }
    pub async fn open_browser(&self, id: u32) -> AppResult<()> {
        let url = target(&self.detail(id)?.summary.url)?;
        self.blocking(move || {
            crate::infrastructure::platform::windows::port_processes::open_url(url.as_str())
        })
        .await
    }
    pub async fn replay(&self, ids: Vec<u32>, options: CaptureReplayOptions) -> AppResult<u32> {
        replay_count(ids_set(&ids)?.len(), options)?;
        let gate = self
            .replay_gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("replay_busy", "已有重发任务，请等待完成或停止捕获"))?;
        let requests = self.request_copies(&ids, false)?;
        let running = self.running.lock().await;
        let run = running
            .as_ref()
            .filter(|r| !r.cancel.is_cancelled() && !r.task.is_finished())
            .ok_or_else(|| error("not_running", "请先启动捕获后重发"))?;
        let address: SocketAddr = self
            .status()
            .address
            .parse()
            .map_err(|_| error("not_running", "捕获监听尚未就绪"))?;
        if requests
            .iter()
            .any(|r| r.url.port_or_known_default() == Some(address.port()))
        {
            return Err(error("invalid_target", "不能重发到捕获器自身端口"));
        }
        let stopped = run.cancel.clone();
        let registration = self.tasks.register("api-capture", "capture-replay");
        self.tasks.set_state(&registration.id, TaskState::Running);
        let service = self.clone();
        let task = self.inner.tls_jobs.spawn(async move {
            let _gate = gate;
            let work = replay_requests(&service, requests, options, address);
            let outcome = std::panic::AssertUnwindSafe(async {
                tokio::select! {
                    biased;
                    _ = stopped.cancelled() => Err(error("cancelled", "捕获已停止，重发任务已取消")),
                    _ = service.inner.shutdown.cancelled() => Err(error("cancelled", "应用正在退出，重发任务已取消")),
                    _ = registration.cancellation.cancelled() => Err(error("cancelled", "重发任务已取消")),
                    result = tokio::time::timeout(Duration::from_secs(120), work) => result.unwrap_or_else(|_| Err(error("replay_timeout", "重发任务超过 120 秒，未完成部分已取消"))),
                }
            }).catch_unwind().await.unwrap_or_else(|_| Err(error("worker_failed", "重发任务异常结束")));
            service.tasks.set_state(&registration.id, if outcome.is_ok() { TaskState::Completed } else if outcome.as_ref().is_err_and(|e| e.code == "capture.cancelled") { TaskState::Cancelled } else { TaskState::Failed });
            service.tasks.remove(&registration.id);
            outcome
        });
        drop(running);
        task.await
            .map_err(|_| error("worker_failed", "重发任务未能完成"))?
    }
}
async fn replay_requests(
    service: &CaptureService,
    requests: Vec<RequestCopy>,
    options: CaptureReplayOptions,
    address: SocketAddr,
) -> AppResult<u32> {
    let permit = service
        .inner
        .blocking
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| error("closing", "应用正在退出"))?;
    let path = service.certificate_path.clone();
    let client = service
        .inner
        .tls_jobs
        .spawn_blocking(move || {
            let _permit = permit;
            let proxy = reqwest::Proxy::all(format!("http://{address}"))
                .map_err(|_| error("client_failed", "无法配置重发代理"))?;
            // A batch is sequential; never retain per-origin idle connections.
            let mut builder = reqwest::Client::builder()
                .no_proxy()
                .proxy(proxy)
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(15))
                .pool_max_idle_per_host(0)
                .pool_idle_timeout(Duration::from_secs(15));
            if let Some(ca) = Authority::load(&path, false)? {
                builder = builder.add_root_certificate(
                    reqwest::Certificate::from_der(&ca.der)
                        .map_err(|_| error("certificate_failed", "无法读取捕获证书"))?,
                );
            }
            builder
                .build()
                .map_err(|_| error("client_failed", "无法初始化重发客户端"))
        })
        .await
        .map_err(|_| error("worker_failed", "无法初始化重发客户端"))??;
    let mut sent = 0u32;
    let mut total = 0usize;
    if options.delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(u64::from(options.delay_ms))).await;
    }
    for request in requests {
        for _ in 0..options.times {
            if sent > 0 && options.interval_ms > 0 {
                tokio::time::sleep(Duration::from_millis(u64::from(options.interval_ms))).await;
            }
            let mut response = client
                .request(request.method.clone(), request.url.clone())
                .headers(request.headers.clone())
                .body(request.body.clone())
                .send()
                .await
                .map_err(|_| error("replay_failed", "重发请求失败或超时，未完成部分已停止"))?;
            let mut size = 0usize;
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| error("replay_failed", "重发响应读取失败，未完成部分已停止"))?
            {
                size += chunk.len();
                total += chunk.len();
                if size > 8 * 1024 * 1024 || total > 64 * 1024 * 1024 {
                    return Err(error(
                        "replay_limit",
                        "重发响应超过单次 8 MiB 或批次 64 MiB 上限",
                    ));
                }
            }
            sent += 1;
        }
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn options(times: u16) -> CaptureReplayOptions {
        CaptureReplayOptions {
            times,
            delay_ms: 0,
            interval_ms: 0,
        }
    }
    fn service() -> (tempfile::TempDir, CaptureService) {
        let directory = tempfile::tempdir().unwrap();
        let service = CaptureService::new(
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        );
        (directory, service)
    }
    fn record(service: &CaptureService, url: String, body: &[u8]) -> u32 {
        let entry = service.inner.store.lock().insert(CaptureRecord {
            summary: CaptureSummary {
                collection_source: None,
                id: 0,
                method: "POST".into(),
                url,
                protocol: "HTTP/1.1".into(),
                status: Some(200),
                state: "completed".into(),
                server_address: String::new(),
                application: None,
                duration_ms: 0,
                size: 0,
                content_type: "text/plain".into(),
                started_at: chrono::Utc::now().to_rfc3339(),
                favorite: false,
                highlight: CaptureHighlight::None,
            },
            request_protocol: "HTTP/1.1".into(),
            request_headers: vec![
                CaptureHeader {
                    name: "X-Test".into(),
                    value: "a'$(echo unsafe)".into(),
                },
                CaptureHeader {
                    name: "Proxy-Authorization".into(),
                    value: "must-not-export".into(),
                },
            ],
            response_headers: vec![],
            request_body: String::new(),
            response_body: String::new(),
            request_truncated: false,
            response_truncated: false,
            request_binary: false,
            response_binary: false,
            error: None,
        });
        let mut entry = entry.lock();
        entry.request = body.to_vec();
        entry.request_complete = true;
        entry.data.summary.id
    }
    async fn start(service: &CaptureService) -> (String, SocketAddr) {
        let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = probe.local_addr().unwrap();
        drop(probe);
        let acknowledge = service.clone();
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                let notice: serde_json::Value = serde_json::from_str(&json).unwrap();
                let id = notice["sessionId"].as_str().unwrap().to_owned();
                let sequence = notice["sequence"].as_u64().unwrap() as u32;
                let acknowledge = acknowledge.clone();
                tokio::spawn(async move {
                    let _ = acknowledge.acknowledge(&id, sequence).await;
                });
            }
            Ok(())
        });
        let id = service.subscribe(channel).await.unwrap();
        service
            .start(CaptureListenRequest {
                ip: "127.0.0.1".into(),
                port: address.port(),
                system_proxy: false,
            })
            .await
            .unwrap();
        (id, address)
    }
    #[test]
    fn custom_options_validate_aggregate_and_timer_budgets() {
        assert_eq!(
            replay_count(
                2,
                CaptureReplayOptions {
                    times: 10,
                    delay_ms: 50,
                    interval_ms: 20
                }
            )
            .unwrap(),
            20
        );
        assert_eq!(replay_count(1, options(1500)).unwrap(), 1500);
        for (selected, value) in [
            (300, options(6)),
            (1, options(0)),
            (1, options(1501)),
            (
                1,
                CaptureReplayOptions {
                    times: 2,
                    delay_ms: 60001,
                    interval_ms: 0,
                },
            ),
            (
                1,
                CaptureReplayOptions {
                    times: 2,
                    delay_ms: 60000,
                    interval_ms: 60000,
                },
            ),
        ] {
            assert!(replay_count(selected, value).is_err());
        }
        assert!(
            serde_json::from_value::<CaptureReplayOptions>(
                serde_json::json!({"times":1,"delayMs":0,"intervalMs":0,"extra":true})
            )
            .is_err()
        );
    }
    #[tokio::test]
    async fn cancelling_during_initial_delay_sends_nothing_and_releases_gate() {
        let (_dir, service) = service();
        let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let id = record(
            &service,
            format!("http://{}/delay", source.local_addr().unwrap()),
            b"",
        );
        let (session, address) = start(&service).await;
        let replay = service.clone();
        let task = tokio::spawn(async move {
            replay
                .replay(
                    vec![id],
                    CaptureReplayOptions {
                        times: 2,
                        delay_ms: 60000,
                        interval_ms: 0,
                    },
                )
                .await
        });
        for _ in 0..100 {
            if service.replay_gate.available_permits() == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(service.replay_gate.available_permits(), 0);
        tokio::time::timeout(Duration::from_secs(5), service.stop())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(task.await.unwrap().unwrap_err().code, "capture.cancelled");
        assert!(
            tokio::time::timeout(Duration::from_millis(30), source.accept())
                .await
                .is_err()
        );
        assert_eq!(service.replay_gate.available_permits(), 1);
        assert!(tokio::net::TcpListener::bind(address).await.is_ok());
        service.disconnect(&session).await;
    }
    #[test]
    fn mutations_are_atomic_and_deleted_records_cannot_reappear() {
        let (_dir, service) = service();
        let a = record(&service, "http://localhost/a".into(), b"");
        let b = record(&service, "http://localhost/b".into(), b"");
        assert!(
            service
                .mutate(CaptureMutationRequest {
                    ids: vec![a, 999],
                    action: CaptureMutation::Favorite(true)
                })
                .is_err()
        );
        assert!(!service.detail(a).unwrap().summary.favorite);
        service
            .mutate(CaptureMutationRequest {
                ids: vec![a, b],
                action: CaptureMutation::Highlight(CaptureHighlight::Blue),
            })
            .unwrap();
        assert!(
            service
                .list()
                .iter()
                .all(|r| r.highlight == CaptureHighlight::Blue)
        );
        service
            .mutate(CaptureMutationRequest {
                ids: vec![a, b],
                action: CaptureMutation::Favorite(true),
            })
            .unwrap();
        let in_flight = service.inner.store.lock().records[0].clone();
        service
            .mutate(CaptureMutationRequest {
                ids: vec![a],
                action: CaptureMutation::Delete,
            })
            .unwrap();
        in_flight.lock().append(true, b"late response");
        assert_eq!(service.list().len(), 1);
        assert_eq!(service.status().count, 1);
        assert!(service.detail(a).is_err());
        assert!(service.detail(b).unwrap().summary.favorite);
    }
    #[test]
    fn curl_preserves_binary_body_and_quotes_shell_text_without_proxy_credentials() {
        let (_dir, service) = service();
        let id = record(
            &service,
            "https://example.test/a?x=1&b=2".into(),
            &[0, 255, 39, 10],
        );
        let command = service.export_curl(vec![id]).unwrap();
        assert!(command.contains("AP8nCg=="));
        assert!(command.contains("a'\\''$(echo unsafe)"));
        assert!(command.contains("--data-binary @-"));
        assert!(!command.contains("must-not-export"));
        assert!(command.contains("https://example.test/a?x=1&b=2"));
        service.inner.store.lock().records[0]
            .lock()
            .request_complete = false;
        assert_eq!(
            service.export_curl(vec![id]).unwrap_err().code,
            "capture.incomplete_request"
        );
        service.inner.store.lock().records[0]
            .lock()
            .request_complete = true;
        service.inner.store.lock().records[0]
            .lock()
            .data
            .request_truncated = true;
        assert_eq!(
            service.export_curl(vec![id]).unwrap_err().code,
            "capture.incomplete_request"
        );
    }
    #[test]
    fn rejects_unsafe_targets_selections_and_unknown_mutation_fields() {
        for url in [
            "file:///C:/Windows",
            "javascript:alert(1)",
            "https://user:pass@example.test/",
            "https://example.test/\n",
        ] {
            assert!(target(url).is_err());
        }
        assert!(ids_set(&[]).is_err());
        assert!(ids_set(&[0]).is_err());
        assert!(ids_set(&vec![1; 301]).is_err());
        assert!(
            serde_json::from_value::<CaptureMutationRequest>(
                serde_json::json!({"ids":[1],"action":{"kind":"highlight","value":"unknown"}})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<CaptureMutationRequest>(
                serde_json::json!({"ids":[1],"action":{"kind":"delete"},"extra":true})
            )
            .is_err()
        );
    }
    #[tokio::test]
    async fn replay_validates_repeat_and_requires_an_active_capture() {
        let (_dir, service) = service();
        let id = record(&service, "http://localhost/".into(), b"");
        for times in [0, 1501] {
            assert_eq!(
                service
                    .replay(vec![id], options(times))
                    .await
                    .unwrap_err()
                    .code,
                "capture.invalid_repeat"
            );
        }
        assert_eq!(
            service.replay(vec![id], options(1)).await.unwrap_err().code,
            "capture.not_running"
        );
    }
    #[tokio::test]
    async fn replays_five_binary_requests_through_capture_and_releases_resources() {
        let (_dir, service) = service();
        let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = source.local_addr().unwrap();
        let worker = tokio::spawn(async move {
            let mut arrivals = Vec::new();
            for _ in 0..5 {
                let (mut socket, _) = source.accept().await.unwrap();
                arrivals.push(std::time::Instant::now());
                let mut header = Vec::new();
                let mut byte = [0];
                while !header.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut byte).await.unwrap();
                    header.push(byte[0]);
                }
                assert!(String::from_utf8_lossy(&header).starts_with("POST /replay "));
                let mut body = [0; 3];
                socket.read_exact(&mut body).await.unwrap();
                assert_eq!(body, [0, 255, 39]);
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await
                    .unwrap();
            }
            arrivals
        });
        let id = record(&service, format!("http://{target}/replay"), &[0, 255, 39]);
        let (session, address) = start(&service).await;
        let began = std::time::Instant::now();
        assert_eq!(
            service
                .replay(
                    vec![id],
                    CaptureReplayOptions {
                        times: 5,
                        delay_ms: 40,
                        interval_ms: 25
                    }
                )
                .await
                .unwrap(),
            5
        );
        let arrivals = worker.await.unwrap();
        assert!(arrivals[0].duration_since(began) >= Duration::from_millis(35));
        assert!(
            arrivals
                .windows(2)
                .all(|pair| pair[1].duration_since(pair[0]) >= Duration::from_millis(20))
        );
        assert_eq!(service.list().len(), 6);
        let replayed = service.list().last().unwrap().id;
        assert!(
            service
                .export_curl(vec![replayed])
                .unwrap()
                .contains("AP8n")
        );
        assert_eq!(service.replay_gate.available_permits(), 1);
        service.disconnect(&session).await;
        assert!(tokio::net::TcpListener::bind(address).await.is_ok());
    }
    #[tokio::test]
    async fn stop_cancels_replay_waits_for_release_and_rejects_overlapping_batches() {
        let (_dir, service) = service();
        let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = source.local_addr().unwrap();
        let (ready, received) = tokio::sync::oneshot::channel();
        let worker = tokio::spawn(async move {
            let (mut socket, _) = source.accept().await.unwrap();
            ready.send(()).unwrap();
            let mut bytes = Vec::new();
            let _ = socket.read_to_end(&mut bytes).await;
        });
        let id = record(&service, format!("http://{target}/wait"), b"");
        let (session, address) = start(&service).await;
        let replay = service.clone();
        let handle = tokio::spawn(async move { replay.replay(vec![id], options(5)).await });
        tokio::time::timeout(Duration::from_secs(5), received)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            service.replay(vec![id], options(1)).await.unwrap_err().code,
            "capture.replay_busy"
        );
        tokio::time::timeout(Duration::from_secs(5), service.stop())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(handle.await.unwrap().unwrap_err().code, "capture.cancelled");
        worker.await.unwrap();
        assert_eq!(service.replay_gate.available_permits(), 1);
        assert!(tokio::net::TcpListener::bind(address).await.is_ok());
        service.disconnect(&session).await;
    }
}
