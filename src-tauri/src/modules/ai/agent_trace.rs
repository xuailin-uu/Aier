//! The private trace sink carries conversation content to the configured workspace.
//! Application logs and the WebView diagnostic channel never receive these records.
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use parking_lot::Mutex;
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{OnceCell, Semaphore, mpsc};
use uuid::Uuid;
use zeroize::Zeroizing;

const CAPACITY: usize = 256;
const QUEUE_BYTES: usize = 128 * 1024 * 1024;
const BATCH_BYTES: usize = 20 * 1024 * 1024;
use super::agent::{AgentToolCall, AgentToolStatus, TraceField};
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
        let mut config = BTreeMap::<String, Zeroizing<String>>::new();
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

fn sensitive_field(key: &str) -> bool {
    super::service::is_sensitive_request_key(key)
        || matches!(
            key.to_ascii_lowercase().as_str(),
            "headers"
                | "cookie"
                | "set-cookie"
                | "proxy-authorization"
                | "private_key"
                | "privatekey"
                | "auth_token"
                | "session_token"
                | "id_token"
                | "bearer_token"
        )
}

// Tools can return plaintext .env files or header lines as well as structured JSON.
fn redact_assignments(text: &str) -> Option<String> {
    let mut result = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        if let Some(separator) = body.find(['=', ':']) {
            let key = body[..separator]
                .trim()
                .trim_start_matches("export ")
                .trim();
            if key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                && sensitive_field(key)
            {
                let out = result.get_or_insert_with(|| text[..start].to_owned());
                out.push_str(&line[..separator + 1]);
                out.push_str("[redacted]");
                out.push_str(&line[body.len()..]);
                start += line.len();
                continue;
            }
        }
        if let Some(out) = &mut result {
            out.push_str(line);
        }
        start += line.len();
    }
    result
}

// Tool results and function-call arguments are sometimes JSON encoded inside a message string.
pub(super) fn redact_credentials(value: &mut Value, encoded_depth: u8) -> bool {
    match value {
        Value::Object(fields) => {
            let mut changed = false;
            for (key, child) in fields {
                if sensitive_field(key) {
                    *child = json!("[redacted]");
                    changed = true;
                } else {
                    changed |= redact_credentials(child, encoded_depth);
                }
            }
            changed
        }
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            redact_credentials(item, encoded_depth) | changed
        }),
        Value::String(text) => {
            if encoded_depth < 3
                && text.trim_start().starts_with(['{', '['])
                && let Ok(mut embedded) = serde_json::from_str::<Value>(text)
                && redact_credentials(&mut embedded, encoded_depth + 1)
            {
                *text = embedded.to_string();
                return true;
            }
            if let Some(cleaned) = redact_assignments(text) {
                *text = cleaned;
                return true;
            }
            false
        }
        _ => false,
    }
}

fn json_fragments(mut data: &str, max_bytes: usize) -> Vec<&str> {
    let mut parts = Vec::new();
    while data.len() > max_bytes {
        let mut end = max_bytes;
        while !data.is_char_boundary(end) {
            end -= 1;
        }
        let (part, rest) = data.split_at(end);
        parts.push(part);
        data = rest;
    }
    parts.push(data);
    parts
}

struct Record {
    create: bool,
    body: Vec<u8>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
struct Worker {
    byte_budget: Arc<Semaphore>,
    project: Arc<str>,
    kind: &'static str,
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
        let project = Arc::from(destination.project.as_str());
        let kind = destination.kind;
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
                let mut size = record.body.len() + 32;
                let mut batch = vec![record];
                while batch.len() < 100 {
                    let Ok(next) = receiver.try_recv() else { break };
                    if size + next.body.len() + 1 > BATCH_BYTES {
                        destination.send(&client, &batch).await;
                        batch.clear();
                        size = 32;
                    }
                    size += next.body.len() + 1;
                    batch.push(next);
                }
                destination.send(&client, &batch).await;
            }
        });
        Some(Self {
            byte_budget: Arc::new(Semaphore::new(QUEUE_BYTES)),
            project,
            kind,
            stop,
            sender: Mutex::new(Some(sender)),
            handle: Mutex::new(Some(handle)),
        })
    }
}

impl Destination {
    async fn send(&self, client: &Client, records: &[Record]) {
        // Each record is already encoded, so the byte permits cover queued and in-flight data.
        let mut payload = Vec::new();
        for (create, prefix) in [
            (true, br#"{"post":["#.as_slice()),
            (false, br#"],"patch":["#.as_slice()),
        ] {
            payload.extend_from_slice(prefix);
            for (index, record) in records.iter().filter(|r| r.create == create).enumerate() {
                if index != 0 {
                    payload.push(b',');
                }
                payload.extend_from_slice(&record.body);
            }
        }
        payload.extend_from_slice(b"]}");
        let payload = bytes::Bytes::from(payload);
        let url = format!("{}/runs/batch", self.endpoint);
        for attempt in 0..3 {
            let mut request = client.post(&url).header("x-api-key", self.api_key.as_str());
            if let Some(tenant) = self.tenant {
                request = request.header("x-tenant-id", tenant.to_string());
            }
            let result = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(payload.clone())
                .send()
                .await;
            let status = result.as_ref().ok().map(|r| r.status());
            if status.is_some_and(|s| s.is_success()) {
                return;
            }
            let retry =
                status.is_none_or(|s| s.is_server_error() || matches!(s.as_u16(), 429 | 408 | 404));
            if attempt == 2 || !retry {
                #[cfg(test)]
                eprintln!(
                    "LangSmith ingestion failed: status={:?}, records={}",
                    status.map(|s| s.as_u16()),
                    records.len()
                );
                tracing::warn!(target: "ai_agent::tracing", records=records.len(),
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
        question: &str,
        regeneration: bool,
        slots: Arc<Semaphore>,
    ) -> Option<Arc<TaskTrace>> {
        let root = Uuid::parse_str(task).ok()?;
        let thread = Uuid::parse_str(thread).ok()?;
        let root_create = json!({
            "name": "Desktop Agent", "run_type": "chain", "start_time": Utc::now(),
            "inputs": {"question": question},
            "extra": {"metadata": {"taskId": root, "thread_id": thread, "traceContent": "full",
                "regeneration": regeneration}}
        });
        self.attach(root, thread, dotted_order(root), Some(root_create), slots)
            .await
    }

    pub async fn resume(
        &self,
        task: &str,
        thread: &str,
        order: String,
        slots: Arc<Semaphore>,
    ) -> Option<Arc<TaskTrace>> {
        let root = Uuid::parse_str(task).ok()?;
        if order.len() > 100 || !order.ends_with(task) {
            return None;
        }
        self.attach(root, Uuid::parse_str(thread).ok()?, order, None, slots)
            .await
    }

    async fn attach(
        &self,
        root: Uuid,
        thread: Uuid,
        order: String,
        root_create: Option<Value>,
        slots: Arc<Semaphore>,
    ) -> Option<Arc<TaskTrace>> {
        let worker = self.0.get_or_init(|| Worker::start(slots)).await.as_ref()?;
        let sender = worker.sender.lock().as_ref()?.clone();
        Some(Arc::new(TaskTrace {
            order,
            root,
            thread,
            sender,
            byte_budget: worker.byte_budget.clone(),
            project: worker.project.clone(),
            kind: worker.kind,
            state: Mutex::new(State {
                root_create,
                ..State::default()
            }),
        }))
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

struct OpenStep {
    create: Option<Value>,
    id: Uuid,
    order: String,
    outputs: Value,
    partial_text: String,
}
impl OpenStep {
    fn preserve_partial(&mut self) {
        if !self.partial_text.is_empty() && self.outputs.get("message").is_none() {
            self.outputs["message"] =
                json!({"role": "assistant", "content": std::mem::take(&mut self.partial_text)});
        }
    }
    fn publish(&mut self, trace: &TaskTrace, inputs: Option<Value>) {
        if let Some(mut body) = self.create.take() {
            if let Some(inputs) = inputs {
                body["inputs"] = inputs;
            }
            trace.write(self.id, &self.order, true, body);
        }
    }
}
#[derive(Default)]
struct State {
    root_create: Option<Value>,
    open: BTreeMap<(&'static str, u32), OpenStep>,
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
    byte_budget: Arc<Semaphore>,
    project: Arc<str>,
    kind: &'static str,
    state: Mutex<State>,
}
impl TaskTrace {
    pub fn order(&self) -> &str {
        &self.order
    }

    fn write(&self, id: Uuid, order: &str, create: bool, mut body: Value) {
        body["id"] = json!(id);
        body["trace_id"] = json!(self.root);
        if id != self.root && body.get("parent_run_id").is_none() {
            // Batch ingestion validates ancestry independently for each PATCH.
            body["parent_run_id"] = json!(self.root);
        }
        body["dotted_order"] = json!(order);
        if create {
            body["session_name"] = json!(self.project.as_ref());
            body["extra"]["metadata"]["runKind"] = json!(self.kind);
        }
        for field in ["inputs", "outputs"] {
            if let Some(value) = body.get_mut(field) {
                redact_credentials(value, 0);
            }
        }
        let Ok(encoded) = serde_json::to_vec(&body) else {
            return;
        };
        if encoded.len() + 32 > BATCH_BYTES {
            drop(encoded);
            self.write_large(id, order, create, body);
            return;
        }
        self.enqueue(id, create, encoded);
    }

    // Hosted batch ingestion advertises 20 MiB per request. Keep the full, ordered
    // JSON of an oversized field in child runs; the original span links every part.
    fn write_large(&self, id: Uuid, order: &str, create: bool, mut body: Value) {
        let mut fields = Vec::new();
        for key in ["inputs", "outputs"] {
            if let Some(value) = body.get_mut(key) {
                let full = value.take();
                let data = full.to_string();
                let chunks = json_fragments(&data, 2 * 1024 * 1024);
                let ids: Vec<_> = chunks.iter().map(|_| Uuid::new_v4()).collect();
                *value = json!({"encoding": "json", "bytes": data.len(), "part_run_ids": ids});
                if let Some(usage) = full.get("usage_metadata") {
                    value["usage_metadata"] = usage.clone();
                }
                fields.push((key, data, ids));
            }
        }
        if let Ok(encoded) = serde_json::to_vec(&body) {
            self.enqueue(id, create, encoded);
        }
        for (key, data, ids) in fields {
            for (index, (chunk, part)) in json_fragments(&data, 2 * 1024 * 1024)
                .into_iter()
                .zip(ids.iter())
                .enumerate()
            {
                let now = Utc::now();
                let entry = json!({
                    "id": part, "trace_id": self.root, "parent_run_id": id,
                    "dotted_order": format!("{order}.{}", dotted_order(*part)),
                    "name": format!("{key} {}/{}", index+1, ids.len()), "run_type": "chain",
                    "session_name": self.project.as_ref(), "start_time": now, "end_time": now,
                    "extra": {"metadata":{"runKind":self.kind,"thread_id":self.thread,"taskId":self.root}},
                    "inputs":{"field":key,"part":index+1}, "outputs":{"json_fragment":chunk}
                });
                if let Ok(encoded) = serde_json::to_vec(&entry) {
                    self.enqueue(*part, true, encoded);
                }
            }
        }
    }

    fn enqueue(&self, id: Uuid, create: bool, encoded: Vec<u8>) {
        let Ok(permit) = self
            .byte_budget
            .clone()
            .try_acquire_many_owned(encoded.len().min(u32::MAX as usize) as u32)
        else {
            tracing::warn!(target:"ai_agent::tracing",run_id=%id,"LangSmith queue byte budget reached");
            return;
        };
        if self
            .sender
            .try_send(Record {
                create,
                body: encoded,
                _permit: permit,
            })
            .is_err()
        {
            tracing::warn!(target:"ai_agent::tracing",run_id=%id,"LangSmith queue unavailable");
        }
    }
    pub fn chat_messages(&self, user: &super::chat::AiChatMessage, assistant_id: &str) {
        if let Some(mut create) = self.state.lock().root_create.take() {
            create["inputs"] = json!({"question": user.content, "attachments": user.attachments});
            let metadata = &mut create["extra"]["metadata"];
            metadata["userMessageId"] = json!(user.id);
            metadata["userMessageCreatedAt"] = json!(user.created_at);
            metadata["assistantMessageId"] = json!(assistant_id);
            self.write(self.root, &self.order, true, create);
        }
    }
    pub fn content(&self, kind: &'static str, step: u32, field: TraceField, content: Value) {
        let mut state = self.state.lock();
        let Some(run) = state.open.get_mut(&(kind, step)) else {
            return;
        };
        if !content.is_object() {
            return;
        }
        match field {
            TraceField::Inputs => run.publish(self, Some(content)),
            TraceField::Outputs => run.outputs = content,
        }
    }
    pub fn model_delta(&self, delta: &str) {
        let mut state = self.state.lock();
        if let Some((_, run)) = state.open.iter_mut().find(|((kind, _), _)| *kind == "llm") {
            run.partial_text.push_str(delta);
        }
    }
    fn tool_identity(&self, call: &AgentToolCall) -> (Uuid, String, chrono::DateTime<Utc>) {
        let digest = Sha256::new()
            .chain_update(self.root.as_bytes())
            .chain_update(call.id.as_bytes())
            .finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        let id = uuid::Builder::from_custom_bytes(bytes).into_uuid();
        let started = call
            .started_at_ms
            .and_then(|ms| i64::try_from(ms).ok())
            .and_then(chrono::DateTime::from_timestamp_millis)
            .unwrap_or_else(Utc::now);
        let order = format!("{}.{}{id}", self.order, started.format("%Y%m%dT%H%M%S%6fZ"));
        (id, order, started)
    }

    pub fn restore_tool_history(&self, calls: &[AgentToolCall]) {
        // A hard process exit can lose an unacknowledged batch, including a tool
        // completed just before the interrupted operation. Reuse the chat receipts.
        for (index, call) in calls.iter().enumerate() {
            let (Some(start), Some(duration)) = (call.started_at_ms, call.duration_ms) else {
                continue;
            };
            if call.status == AgentToolStatus::Running {
                continue;
            }
            let Some(ended) = start
                .checked_add(duration)
                .and_then(|ms| i64::try_from(ms).ok())
                .and_then(chrono::DateTime::from_timestamp_millis)
            else {
                continue;
            };
            let (id, order, started) = self.tool_identity(call);
            let arguments = serde_json::from_str::<Value>(&call.arguments)
                .unwrap_or_else(|_| json!(call.arguments));
            let create = json!({
                "name":call.name, "run_type":"tool", "start_time":started,
                "inputs":{"tool_call_id":call.id,"arguments":arguments},
                "extra":{"metadata":{"thread_id":self.thread,"taskId":self.root,"recovered":true,"receipt_position":index+1}}
            });
            self.write(id, &order, true, create);
            let mut completion =
                json!({"end_time":ended, "outputs":{"tool_call_id":call.id,"output":call.output}});
            if call.status != AgentToolStatus::Completed {
                completion["error"] = json!("ai.agent_tool_failed");
            }
            self.write(id, &order, false, completion);
        }
    }

    pub fn tool_content(&self, step: u32, call: &AgentToolCall) {
        let mut state = self.state.lock();
        let Some(run) = state.open.get_mut(&("tool", step)) else {
            return;
        };
        if call.status == AgentToolStatus::Running {
            // LangGraph replays the same tool call after a process loss. Use its
            // durable identity and first observed start for the hosted run too.
            let (id, order, started) = self.tool_identity(call);
            run.id = id;
            run.order = order;
            if let Some(create) = run.create.as_mut() {
                create["start_time"] = json!(started);
            }
            let arguments = serde_json::from_str::<Value>(&call.arguments)
                .unwrap_or_else(|_| json!(call.arguments));
            run.publish(
                self,
                Some(json!({"tool_call_id":call.id, "arguments":arguments})),
            );
        } else {
            run.outputs = json!({"tool_call_id":call.id, "output":call.output});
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
        if state.finished || step == 0 {
            return;
        }
        match outcome {
            Started if state.open.len() < 128 && !state.open.contains_key(&(kind, step)) => {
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
                state.open.insert(
                    (kind, step),
                    OpenStep {
                        create: Some(data),
                        id,
                        order,
                        outputs: json!({}),
                        partial_text: String::new(),
                    },
                );
            }
            Completed | Failed => {
                if let Some(mut run) = state.open.remove(&(kind, step)) {
                    run.publish(self, None);
                    run.preserve_partial();
                    let mut body = json!({"end_time":Utc::now(),"outputs":run.outputs});
                    if matches!(outcome, Failed) {
                        body["error"] = json!(error.unwrap_or("ai.agent_step_failed"));
                    }
                    if let Some((input, output)) = usage {
                        let usage = &mut body["outputs"]["usage_metadata"];
                        if !usage.is_object() {
                            *usage = json!({});
                        }
                        usage["input_tokens"] = json!(input);
                        usage["output_tokens"] = json!(output);
                        usage["total_tokens"] = json!(u64::from(input) + u64::from(output));
                    }
                    self.write(run.id, &run.order, false, body);
                }
            }
            _ => {}
        }
    }
    pub fn finish(&self, status: &str, error: Option<&str>, answer: &str) {
        let mut state = self.state.lock();
        if state.finished {
            return;
        }
        state.finished = true;
        if let Some(create) = state.root_create.take() {
            self.write(self.root, &self.order, true, create);
        }
        for (_, mut run) in std::mem::take(&mut state.open) {
            run.publish(self, None);
            run.preserve_partial();
            run.outputs["status"] = json!("interrupted");
            self.write(run.id,&run.order,false,json!({"end_time":Utc::now(),"error":error.unwrap_or("ai.agent_interrupted"),"outputs":run.outputs}));
        }
        let mut body = json!({"end_time":Utc::now(),"outputs":{"status":status,"answer":answer}});
        if let Some(error) = error {
            body["error"] = json!(error);
        }
        self.write(self.root, &self.order, false, body);
    }
}
impl Drop for TaskTrace {
    fn drop(&mut self) {
        self.finish("interrupted", Some("ai.agent_interrupted"), "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_trace_keeps_task_start_separate_from_reused_user_message_time() {
        use super::super::chat::{
            AiChatGenerationKind, AiChatMessage, AiChatMessageStatus, AiChatRole, AiChatUsage,
        };

        let original_time = "2026-12-20T05:14:03Z";
        let task_start = "2026-12-21T17:08:14Z";
        let root = Uuid::new_v4();
        let thread = Uuid::new_v4();
        let (sender, mut receiver) = mpsc::channel(8);
        let trace = TaskTrace {
            root,
            thread,
            order: dotted_order(root),
            sender,
            byte_budget: Arc::new(Semaphore::new(32768)),
            project: "fixture".into(),
            kind: "fixture",
            state: Mutex::new(State {
                root_create: Some(json!({
                    "start_time": task_start,
                    "extra": {"metadata": {"regeneration": true}}
                })),
                ..State::default()
            }),
        };
        let user = AiChatMessage {
            id: Uuid::new_v4().to_string(),
            conversation_id: thread.to_string(),
            sequence: 0,
            role: AiChatRole::User,
            status: AiChatMessageStatus::Completed,
            generation_kind: AiChatGenerationKind::Chat,
            mcp_selected: false,
            is_steering: false,
            steering_positions: vec![],
            agent_failure_code: None,
            agent_failure_message: None,
            todos: vec![],
            reply_surfaces: vec![],
            tool_calls: vec![],
            context_compression: false,
            content: "The original question".into(),
            attachments: vec![],
            web_search: None,
            usage: AiChatUsage {
                breakdown: None,
                retained_context_tokens: None,
                input_tokens: None,
                output_tokens: None,
                context_limit: None,
                trimmed_turns: 0,
            },
            created_at: original_time.into(),
            updated_at: original_time.into(),
        };
        let assistant_id = Uuid::new_v4().to_string();

        trace.chat_messages(&user, &assistant_id);
        let row: Value = serde_json::from_slice(&receiver.try_recv().unwrap().body).unwrap();
        assert_eq!(row["start_time"], task_start);
        let metadata = &row["extra"]["metadata"];
        assert_eq!(metadata["regeneration"], true);
        assert_eq!(metadata["userMessageId"], user.id);
        assert_eq!(metadata["userMessageCreatedAt"], original_time);
        assert_eq!(metadata["assistantMessageId"], assistant_id);
    }

    #[test]
    fn replayed_tool_has_the_same_hosted_identity_and_start() {
        use crate::modules::ai::agent::DiagnosticOutcome;
        let task = Uuid::new_v4();
        let parent = dotted_order(task);
        let inputs = |task, order: &str, step, id: &str| {
            let (sender, mut receiver) = mpsc::channel(8);
            let trace = TaskTrace {
                root: task,
                thread: Uuid::nil(),
                order: order.into(),
                sender,
                byte_budget: Arc::new(Semaphore::new(32768)),
                project: "fixture".into(),
                kind: "fixture",
                state: Mutex::new(State::default()),
            };
            trace.step(
                "tool",
                step,
                &DiagnosticOutcome::Started,
                None,
                None,
                Some("project_edit"),
            );
            trace.tool_content(
                step,
                &AgentToolCall {
                    knowledge: None,
                    change_summary: None,
                    mcp_tool: None,
                    parent_call_id: None,
                    output_ref: None,
                    id: id.into(),
                    name: "project_edit".into(),
                    arguments: "{}".into(),
                    status: AgentToolStatus::Running,
                    output: None,
                    text_offset_utf16: None,
                    started_at_ms: Some(1_700_000_000_000),
                    duration_ms: None,
                },
            );
            let row: Value = serde_json::from_slice(&receiver.try_recv().unwrap().body).unwrap();
            (
                row["id"].clone(),
                row["dotted_order"].clone(),
                row["start_time"].clone(),
            )
        };
        let first = inputs(task, &parent, 2, "verify");
        assert_eq!(first, inputs(task, &parent, 3, "verify"));
        assert_ne!(first.0, inputs(task, &parent, 3, "different").0);
        assert_ne!(first.0, inputs(Uuid::new_v4(), &parent, 2, "verify").0);
    }

    #[test]
    fn trace_payload_redacts_credentials_inside_tool_results_and_preserves_message_data() {
        let mut value = json!({"messages":[{"role":"tool","content":r#"{"token":"fixture-secret","count":2}"#}],
            "apiKey":"fixture-secret","usage_metadata":{"input_tokens":7},"image":"data:image/png;base64,Zm9v"});
        assert!(redact_credentials(&mut value, 0));
        assert!(!value.to_string().contains("fixture-secret"));
        assert_eq!(value["usage_metadata"]["input_tokens"], 7);
        assert_eq!(value["image"], "data:image/png;base64,Zm9v");
        let mut env = json!(
            "note one\r\nexport OPENAI_API_KEY=fixture-secret\r\nAuthorization: Bearer fixture-secret\nTIMEZONE=UTC"
        );
        assert!(redact_credentials(&mut env, 0));
        assert_eq!(
            env,
            "note one\r\nexport OPENAI_API_KEY=[redacted]\r\nAuthorization:[redacted]\nTIMEZONE=UTC"
        );
        assert_eq!(
            serde_json::from_str::<Value>(value["messages"][0]["content"].as_str().unwrap())
                .unwrap()["count"],
            2
        );
    }

    #[test]
    fn large_trace_preserves_order_unicode_and_nested_parent_ids() {
        let (sender, mut rx) = mpsc::channel(CAPACITY);
        let root = Uuid::new_v4();
        let trace = TaskTrace {
            root,
            thread: Uuid::new_v4(),
            order: dotted_order(root),
            sender,
            byte_budget: Arc::new(Semaphore::new(QUEUE_BYTES)),
            project: "fixture".into(),
            kind: "fixture",
            state: Mutex::new(State::default()),
        };
        let child = Uuid::new_v4();
        let order = format!("{}.{}", trace.order, dotted_order(child));
        let content = json!({"messages":[{"role":"user","content":"光🕰".repeat(400_000)}]});
        trace.write_large(child, &order, true, json!({"id":child,"inputs":content}));
        let record: Value = serde_json::from_slice(&rx.try_recv().unwrap().body).unwrap();
        let ids = record["inputs"]["part_run_ids"].as_array().unwrap();
        assert!(ids.len() > 1);
        let mut joined = String::new();
        for id in ids {
            let part: Value = serde_json::from_slice(&rx.try_recv().unwrap().body).unwrap();
            assert_eq!(&part["id"], id);
            assert_eq!(part["parent_run_id"], json!(child));
            assert_eq!(part["trace_id"], json!(root));
            joined.push_str(part["outputs"]["json_fragment"].as_str().unwrap());
        }
        assert_eq!(serde_json::from_str::<Value>(&joined).unwrap(), content);
    }
}

#[cfg(all(test, windows))]
pub(super) async fn verify_live_task(
    task: &str,
    thread: &str,
    question: &str,
    message: &super::chat::AiChatMessage,
) {
    let tools = message.tool_calls.len();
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
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) if error.is_timeout() || error.is_connect() => {
                    tokio::time::sleep_until(
                        deadline.min(tokio::time::Instant::now() + Duration::from_secs(1)),
                    )
                    .await;
                    return None;
                }
                Err(error) => panic!("LangSmith readback: {error}"),
            };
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
                assert!(
                    row["inputs"].as_object().is_some_and(|map| !map.is_empty()),
                    "missing inputs for {}",
                    row["name"]
                );
                if row["run_type"] == "tool" {
                    let call = &message.tool_calls[0];
                    assert_eq!(row["inputs"]["tool_call_id"], call.id);
                    assert_eq!(
                        row["inputs"]["arguments"],
                        serde_json::from_str::<Value>(&call.arguments).unwrap()
                    );
                    assert_eq!(row["outputs"]["output"].as_str(), call.output.as_deref());
                }
                if row["id"] != task {
                    assert_eq!(row["parent_run_id"], task);
                } else {
                    assert_eq!(row["outputs"]["status"], "completed");
                    assert_eq!(row["inputs"]["question"], question);
                    assert_eq!(row["outputs"]["answer"], message.content);
                }
            }
            for leaf in leaves {
                assert!(leaf["inputs"]["messages"].is_array());
                assert!(leaf["inputs"].to_string().contains(question));
                assert!(leaf["inputs"]["tools"].is_array());
                assert_eq!(leaf["outputs"]["message"]["role"], "assistant");
                if leaf["extra"]["metadata"]["step"] == 1 && tools != 0 {
                    assert_eq!(
                        leaf["outputs"]["message"]["tool_calls"][0]["id"],
                        message.tool_calls[0].id
                    );
                } else {
                    assert!(
                        message.content.contains(
                            leaf["outputs"]["message"]["content"]
                                .as_str()
                                .expect("final model text")
                        )
                    );
                }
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
