//! The host exports only task identity, step status and usage. Model prompts,
//! tool arguments, provider credentials and outputs never enter the exporter.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use parking_lot::Mutex;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::sync::{OnceCell, Semaphore, mpsc};
use uuid::Uuid;
use zeroize::Zeroizing;

const CAPACITY: usize = 256;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);

struct Destination {
    api_key: Zeroizing<String>,
    endpoint: String,
    project: String,
    tenant: Option<Uuid>,
    kind: &'static str,
}

impl Destination {
    fn load() -> Result<Option<Self>, ()> {
        let kind = if cfg!(test) {
            match std::env::var("TOOLS_DESKTOP_LANGSMITH_TEST_KIND").as_deref() {
                Ok("live-test") => "live-test",
                Ok("fixture") => "fixture",
                _ => return Ok(None),
            }
        } else {
            "product"
        };
        let mut config = BTreeMap::new();
        const KEYS: [&str; 5] = [
            "TRACE_TO_LANGSMITH",
            "LANGSMITH_CODEX_API_KEY",
            "LANGSMITH_CODEX_ENDPOINT",
            "LANGSMITH_CODEX_PROJECT",
            "LANGSMITH_CODEX_WORKSPACE_ID",
        ];
        // Development reads only the application's checkout, never the selected Agent project.
        #[cfg(debug_assertions)]
        {
            use std::io::Read;
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env");
            match std::fs::File::open(path) {
                Ok(file) => {
                    let mut bytes = Zeroizing::new(Vec::new());
                    file.take(65537).read_to_end(&mut bytes).map_err(|_| ())?;
                    if bytes.len() > 65536 {
                        return Err(());
                    }
                    for pair in dotenvy::from_read_iter(bytes.as_slice()) {
                        let (key, value) = pair.map_err(|_| ())?;
                        let value = Zeroizing::new(value);
                        if KEYS.contains(&key.as_str()) {
                            config.insert(key, value);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(()),
            }
        }
        for key in KEYS {
            if let Ok(v) = std::env::var(key) {
                config.insert(key.into(), Zeroizing::new(v));
            }
        }
        if config
            .get("TRACE_TO_LANGSMITH")
            .is_some_and(|v| !matches!(v.as_str(), "true" | "1"))
        {
            return Ok(None);
        }
        let Some(api_key) = config.remove("LANGSMITH_CODEX_API_KEY") else {
            return Ok(None);
        };
        let project = config
            .get("LANGSMITH_CODEX_PROJECT")
            .map(|v| v.trim())
            .unwrap_or("");
        let endpoint = config
            .get("LANGSMITH_CODEX_ENDPOINT")
            .map_or("https://api.smith.langchain.com", |v| {
                v.trim_end_matches('/')
            });
        if api_key.is_empty()
            || api_key.len() > 1024
            || project.is_empty()
            || project.len() > 256
            || !matches!(
                endpoint,
                "https://api.smith.langchain.com"
                    | "https://eu.api.smith.langchain.com"
                    | "https://apac.api.smith.langchain.com"
                    | "https://aws.api.smith.langchain.com"
            )
        {
            return Err(());
        }
        let tenant = config
            .get("LANGSMITH_CODEX_WORKSPACE_ID")
            .map(|v| Uuid::parse_str(v).map_err(|_| ()))
            .transpose()?;
        Ok(Some(Self {
            api_key,
            endpoint: endpoint.into(),
            project: project.into(),
            tenant,
            kind,
        }))
    }
}

struct Record {
    create: bool,
    body: Value,
}
struct Worker {
    stop: tokio_util::sync::CancellationToken,
    sender: Mutex<Option<mpsc::Sender<Record>>>,
    handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl Worker {
    async fn start(slots: Arc<Semaphore>) -> Option<Self> {
        let permit = slots.acquire_owned().await.ok()?;
        let loaded = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            Destination::load()
        })
        .await;
        let destination = match loaded {
            Ok(Ok(config)) => config?,
            _ => {
                tracing::warn!(target: "ai_agent::tracing", "LangSmith configuration unavailable");
                return None;
            }
        };
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .ok()?;
        let (sender, mut receiver) = mpsc::channel::<Record>(CAPACITY);
        let stop = tokio_util::sync::CancellationToken::new();
        let shutdown = stop.clone();
        let handle = tokio::spawn(async move {
            loop {
                let record = tokio::select! {
                    biased;
                    _ = shutdown.cancelled(), if !receiver.is_closed() => {
                        receiver.close();
                        continue;
                    }
                    record = receiver.recv() => record,
                };
                let Some(record) = record else { break };
                let mut batch = vec![record];
                while batch.len() < 128 {
                    let Ok(next) = receiver.try_recv() else { break };
                    batch.push(next);
                }
                destination.send(&client, batch).await;
            }
        });
        Some(Self {
            stop,
            sender: Mutex::new(Some(sender)),
            handle: Mutex::new(Some(handle)),
        })
    }
}

impl Destination {
    async fn send(&self, client: &Client, records: Vec<Record>) {
        let mut posts = Vec::new();
        let mut patches = Vec::new();
        for mut record in records {
            if record.create {
                record.body["session_name"] = json!(self.project);
                record.body["extra"]["metadata"]["runKind"] = json!(self.kind);
                posts.push(record.body);
            } else {
                patches.push(record.body);
            }
        }
        let payload = json!({"post":posts,"patch":patches});
        let url = format!("{}/runs/batch", self.endpoint);
        for attempt in 0..3 {
            let mut request = client.post(&url).header("x-api-key", self.api_key.as_str());
            if let Some(tenant) = self.tenant {
                request = request.header("x-tenant-id", tenant.to_string());
            }
            let result = request.json(&payload).send().await;
            let status = result.as_ref().ok().map(|r| r.status());
            if status.is_some_and(|s| s.is_success()) {
                return;
            }
            let retry =
                status.is_none_or(|s| s.is_server_error() || matches!(s.as_u16(), 429 | 408 | 404));
            if attempt == 2 || !retry {
                tracing::warn!(target: "ai_agent::tracing", creates=posts.len(), updates=patches.len(),
                    http_status=status.map(|s| s.as_u16()), "LangSmith record not acknowledged");
                return;
            }
            let retry_after = result
                .as_ref()
                .ok()
                .and_then(|response| response.headers().get(reqwest::header::RETRY_AFTER))
                .and_then(|header| header.to_str().ok()?.parse::<u64>().ok())
                .map(Duration::from_secs);
            if retry_after.is_some_and(|delay| delay > Duration::from_secs(60)) {
                tracing::warn!(target: "ai_agent::tracing", "LangSmith retry delay exceeds the export window");
                return;
            }
            tokio::time::sleep(retry_after.unwrap_or(Duration::from_millis(250 << attempt))).await;
        }
    }
}

#[derive(Default)]
pub(super) struct Exporter(OnceCell<Option<Worker>>);

impl Exporter {
    pub async fn start(
        &self,
        task: &str,
        thread: &str,
        slots: Arc<Semaphore>,
    ) -> Option<Arc<TaskTrace>> {
        let root = Uuid::parse_str(task).ok()?;
        let thread = Uuid::parse_str(thread).ok()?;
        let worker = self.0.get_or_init(|| Worker::start(slots)).await.as_ref()?;
        let sender = worker.sender.lock().as_ref()?.clone();
        let trace = Arc::new(TaskTrace {
            order: dotted_order(root),
            root,
            thread,
            sender,
            state: Mutex::new(State::default()),
        });
        trace.write(
            root,
            &trace.order,
            true,
            json!({
                "name": "Desktop Agent",
                "run_type": "chain",
                "start_time": Utc::now(),
                "inputs": {},
                "extra": {"metadata": {"taskId": root, "thread_id": thread}}
            }),
        );
        Some(trace)
    }

    pub async fn shutdown(&self) {
        if let Some(Some(worker)) = self.0.get() {
            worker.sender.lock().take();
            worker.stop.cancel();
            let handle = worker.handle.lock().take();
            if let Some(mut handle) = handle
                && tokio::time::timeout(Duration::from_secs(4), &mut handle)
                    .await
                    .is_err()
            {
                tracing::warn!(target:"ai_agent::tracing","LangSmith shutdown flush timed out");
                handle.abort();
                let _ = handle.await;
            }
        }
    }
}

#[derive(Default)]
struct State {
    open: BTreeMap<(&'static str, u32), (Uuid, String)>,
    finished: bool,
    model: Option<String>,
}
fn dotted_order(id: Uuid) -> String {
    format!("{}{id}", Utc::now().format("%Y%m%dT%H%M%S%6fZ"))
}

pub(super) struct TaskTrace {
    order: String,
    root: Uuid,
    thread: Uuid,
    sender: mpsc::Sender<Record>,
    state: Mutex<State>,
}
impl TaskTrace {
    fn write(&self, id: Uuid, order: &str, create: bool, mut body: Value) {
        body["id"] = json!(id);
        body["trace_id"] = json!(self.root);
        if id != self.root {
            // Batch ingestion validates ancestry independently for each PATCH.
            body["parent_run_id"] = json!(self.root);
        }
        body["dotted_order"] = json!(order);
        if self.sender.try_send(Record { create, body }).is_err() {
            tracing::warn!(target:"ai_agent::tracing",run_id=%id,"LangSmith queue unavailable");
        }
    }
    pub fn model(&self, model: &str) {
        self.state.lock().model = Some(model.chars().take(200).collect());
    }
    pub fn step(
        &self,
        kind: &'static str,
        step: u32,
        outcome: &super::agent::DiagnosticOutcome,
        usage: Option<(u32, u32)>,
        error: Option<&str>,
        name: Option<&str>,
    ) {
        use super::agent::DiagnosticOutcome::*;
        let mut state = self.state.lock();
        if state.finished || step == 0 || step > 32 {
            return;
        }
        match outcome {
            Started if !state.open.contains_key(&(kind, step)) => {
                let id = Uuid::new_v4();
                let order = format!("{}.{}", self.order, dotted_order(id));
                let mut data = json!({
                    "name": name.unwrap_or(kind),
                    "run_type": kind,
                    "start_time": Utc::now(),
                    "inputs": {},
                    "extra": {"metadata": {"thread_id": self.thread, "taskId": self.root, "step": step}}
                });
                if kind == "llm" {
                    data["extra"]["metadata"]["ls_model_name"] = json!(state.model);
                }
                self.write(id, &order, true, data);
                state.open.insert((kind, step), (id, order));
            }
            Completed | Failed => {
                if let Some((id, order)) = state.open.remove(&(kind, step)) {
                    let mut body = json!({"end_time":Utc::now(),"outputs":{}});
                    if matches!(outcome, Failed) {
                        body["error"] = json!(error.unwrap_or("ai.agent_step_failed"));
                    }
                    if let Some((input, output)) = usage {
                        body["outputs"]["usage_metadata"] = json!({"input_tokens":input,"output_tokens":output,"total_tokens":u64::from(input)+u64::from(output)});
                    }
                    self.write(id, &order, false, body);
                }
            }
            _ => {}
        }
    }
    pub fn finish(&self, status: &str, error: Option<&str>) {
        let mut state = self.state.lock();
        if state.finished {
            return;
        }
        state.finished = true;
        for (_, (id, order)) in std::mem::take(&mut state.open) {
            self.write(id,&order,false,json!({"end_time":Utc::now(),"error":error.unwrap_or("ai.agent_interrupted"),"outputs":{"status":"interrupted"}}));
        }
        let mut body = json!({"end_time":Utc::now(),"outputs":{"status":status}});
        if let Some(error) = error {
            body["error"] = json!(error);
        }
        self.write(self.root, &self.order, false, body);
    }
}
impl Drop for TaskTrace {
    fn drop(&mut self) {
        self.finish("interrupted", Some("ai.agent_interrupted"));
    }
}

#[cfg(all(test, windows))]
pub(super) async fn verify_live_task(task: &str, thread: &str, tools: usize) {
    let dest = Destination::load()
        .expect("valid tracing configuration")
        .expect("bound tracer");
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REQUEST_TIMEOUT)
        .build()
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    let read = |id: String| {
        let mut request = client
            .get(format!("{}/runs/{id}", dest.endpoint))
            .header("x-api-key", dest.api_key.as_str());
        if let Some(tenant) = dest.tenant {
            request = request.header("x-tenant-id", tenant.to_string());
        }
        async move {
            let response = request.send().await.expect("LangSmith readback");
            match response.status().as_u16() {
                200 => Some(response.json::<Value>().await.expect("run record")),
                404 | 429 | 502 | 503 | 504 => {
                    let delay = response
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(2)
                        .clamp(1, 90);
                    tokio::time::sleep_until(
                        deadline.min(tokio::time::Instant::now() + Duration::from_secs(delay)),
                    )
                    .await;
                    None
                }
                status => panic!("LangSmith readback HTTP {status}"),
            }
        }
    };
    loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "Hosted trace incomplete for {task}"
        );
        let Some(root) = read(task.to_owned()).await else {
            continue;
        };
        let ids = root["child_run_ids"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut rows = vec![root];
        if ids.len() == 1 + 2 * tools && rows[0]["status"] == "success" {
            for id in ids {
                if let Some(child) = read(id.as_str().expect("child run id").to_owned()).await {
                    rows.push(child);
                }
            }
        }
        if rows.len() == 2 + 2 * tools
            && rows
                .iter()
                .all(|r| r["status"] == "success" && !r["end_time"].is_null())
        {
            let leaves: Vec<_> = rows.iter().filter(|r| r["run_type"] == "llm").collect();
            assert_eq!(leaves.len(), 1 + tools);
            assert_eq!(
                rows.iter()
                    .filter(|r| r["run_type"] == "tool" && r["name"] == "current_datetime")
                    .count(),
                tools
            );
            for row in &rows {
                assert_eq!(row["trace_id"], task);
                assert_eq!(row["extra"]["metadata"]["thread_id"], thread);
                assert_eq!(row["extra"]["metadata"]["runKind"], "live-test");
                assert!(row["inputs"].is_null() || row["inputs"] == json!({}));
                if row["id"] != task {
                    assert_eq!(row["parent_run_id"], task);
                } else {
                    assert_eq!(row["outputs"]["status"], "completed");
                }
            }
            for leaf in leaves {
                let usage = &leaf["outputs"]["usage_metadata"];
                if !usage.is_null() {
                    assert_eq!(
                        leaf["total_tokens"], usage["total_tokens"],
                        "reported usage must reach LangSmith"
                    );
                }
            }
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Hosted trace incomplete for {task}: {} rows",
            rows.len()
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
