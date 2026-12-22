//! Keep stdout and stderr independent until the command ends. Never put raw chunks in tracing.
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_agent_repository::{AgentJournal, StorageRequest};
use crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

#[derive(Default)]
pub(super) struct Capture {
    out: Vec<u8>,
    err: Vec<u8>,
    cut: bool,
}
impl Capture {
    pub(super) fn push(&mut self, stream: &str, bytes: &[u8]) -> AppResult<()> {
        let target = match stream {
            "stdout" => &mut self.out,
            "stderr" => &mut self.err,
            _ => return Err(AppErrorDto::new("ai.agent_protocol_error", "未知日志流")),
        };
        let n = bytes.len().min(MAX_TOOL_RESULT_BYTES - target.len());
        target.extend_from_slice(&bytes[..n]);
        self.cut |= n != bytes.len();
        Ok(())
    }
    pub(super) fn finish(self, result: &mut Value) {
        for (field, bytes) in [("stdout", self.out), ("stderr", self.err)] {
            if !bytes.is_empty() {
                result[field] = json!(String::from_utf8_lossy(&bytes));
            }
        }
        let partial = self.cut || result["logTruncated"] == true;
        result["logTruncated"] = json!(partial);
    }
}

// Persist redacted log segments as they fill. A manifest is itself an ordinary,
// task-owned evidence record, so older evidence and tool readers stay compatible.
const SEGMENT_BYTES: usize = 1024 * 1024;
const PREVIEW_BYTES: usize = 4096;

#[derive(Default)]
pub(super) struct StoredCapture {
    stdout: LogStream,
    stderr: LogStream,
}

impl StoredCapture {
    pub(super) async fn push(
        &mut self,
        store: &AgentJournal,
        stream: &str,
        bytes: &[u8],
    ) -> AppResult<()> {
        let log = match stream {
            "stdout" => &mut self.stdout,
            "stderr" => &mut self.stderr,
            _ => return Err(AppErrorDto::new("ai.agent_protocol_error", "未知日志流")),
        };
        log.push(store, stream, bytes, |bytes| {
            String::from_utf8_lossy(bytes).into_owned()
        })
        .await;
        Ok(())
    }

    pub(super) async fn finish(
        self,
        store: &AgentJournal,
        value: &mut Value,
        complete: bool,
    ) -> Vec<Value> {
        let mut refs = Vec::new();
        for (name, log) in [("stdout", self.stdout), ("stderr", self.stderr)] {
            let (output, reference, partial) = log
                .finish(store, name, complete, |bytes| {
                    String::from_utf8_lossy(bytes).into_owned()
                })
                .await;
            if !output.is_empty() {
                value[name] = json!(output);
            }
            if let Some(reference) = reference {
                refs.push(reference);
            }
            if partial {
                value["logTruncated"] = json!(true);
            }
        }
        refs
    }
}

#[derive(Default)]
pub(super) struct LogStream {
    id: Option<uuid::Uuid>,
    raw: Vec<u8>,
    segment: String,
    parts: Vec<String>,
    head: String,
    tail: String,
    key: bool,
    location: Option<String>,
    received: usize,
    stored_bytes: usize,
    partial: bool,
    storage_error: Option<String>,
}

impl LogStream {
    pub(super) async fn push(
        &mut self,
        store: &AgentJournal,
        stream: &str,
        bytes: &[u8],
        decode: fn(&[u8]) -> String,
    ) {
        let keep = bytes
            .len()
            .min(MAX_TOOL_RESULT_BYTES.saturating_sub(self.received));
        self.received = self.received.saturating_add(bytes.len());
        if keep != bytes.len() {
            self.partial = true;
        }
        // Once the source budget is exhausted, continue draining the pipe. Do not
        // publish a line cut in the middle because its credential status is unknown.
        for line in bytes[..keep].split_inclusive(|&byte| byte == b'\n') {
            self.raw.extend_from_slice(line);
            if line.ends_with(b"\n") {
                self.finish_line(store, stream, decode).await;
            }
        }
        if keep != bytes.len() {
            self.raw = Vec::new();
        }
    }

    async fn finish_line(
        &mut self,
        store: &AgentJournal,
        stream: &str,
        decode: fn(&[u8]) -> String,
    ) {
        let line = decode(&self.raw);
        self.raw.clear();
        self.raw.shrink_to(SEGMENT_BYTES);
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            self.key = true;
        }
        let safe = if self.key {
            "[redacted]\n".into()
        } else {
            SECRET.replace_all(&line, "[redacted]")
        };
        if line.contains("-----END ") && line.contains("PRIVATE KEY-----") {
            self.key = false;
        }
        let head_end = safe.floor_char_boundary(
            PREVIEW_BYTES
                .saturating_sub(self.head.len())
                .min(safe.len()),
        );
        self.head.push_str(&safe[..head_end]);
        if self.location.is_none() {
            self.location = LOCATION.find(&safe).map(|value| value.as_str().to_owned());
        }
        if safe.len() > PREVIEW_BYTES {
            self.tail.clear();
            self.tail
                .push_str(&safe[safe.ceil_char_boundary(safe.len() - PREVIEW_BYTES)..]);
        } else {
            self.tail.push_str(&safe);
            if self.tail.len() > PREVIEW_BYTES {
                let cut = self
                    .tail
                    .ceil_char_boundary(self.tail.len() - PREVIEW_BYTES);
                self.tail.drain(..cut);
            }
        }
        if self.storage_error.is_none() {
            let room = MAX_TOOL_RESULT_BYTES.saturating_sub(self.stored_bytes + self.segment.len());
            let accepted = safe.floor_char_boundary(room.min(safe.len()));
            self.partial |= accepted != safe.len();
            let mut remaining = &safe[..accepted];
            while !remaining.is_empty() && self.storage_error.is_none() {
                let available = SEGMENT_BYTES - self.segment.len();
                if remaining.len() <= available {
                    self.segment.push_str(remaining);
                    break;
                }
                let boundary = remaining.floor_char_boundary(available);
                self.segment.push_str(&remaining[..boundary]);
                remaining = &remaining[boundary..];
                self.write_segment(store, stream).await;
            }
        }
    }

    async fn write_segment(&mut self, store: &AgentJournal, stream: &str) {
        if self.segment.is_empty() {
            return;
        }
        let id = self.id.get_or_insert_with(uuid::Uuid::new_v4);
        let call = format!("log-{stream}-{id}-{}", self.parts.len());
        let content = std::mem::take(&mut self.segment);
        let length = content.len();
        match store
            .storage(StorageRequest::PutEvidence {
                call: call.clone(),
                content,
            })
            .await
        {
            Ok(_) => {
                self.parts.push(call);
                self.stored_bytes += length;
            }
            Err(error) => self.storage_error = Some(error.code),
        }
    }

    pub(super) async fn finish(
        mut self,
        store: &AgentJournal,
        stream: &str,
        complete: bool,
        decode: fn(&[u8]) -> String,
    ) -> (String, Option<Value>, bool) {
        if self.received == 0 {
            return (String::new(), None, false);
        }
        if !self.raw.is_empty() {
            if complete && self.received <= MAX_TOOL_RESULT_BYTES {
                self.finish_line(store, stream, decode).await;
            } else {
                self.partial = true;
            }
        }
        if self.parts.is_empty()
            && self.segment.len() <= 32 * 1024
            && complete
            && !self.partial
            && self.storage_error.is_none()
        {
            return (self.segment, None, false);
        }
        self.write_segment(store, stream).await;
        let mut complete = complete && !self.partial && self.storage_error.is_none();
        let pointer = if self.parts.len() == 1 {
            Some(self.parts.remove(0))
        } else if let Some(id) = self.id.filter(|_| !self.parts.is_empty()) {
            let call = format!("log-{stream}-{id}");
            let manifest = json!({
                "kind": "commandLogSegments",
                "stream": stream,
                "complete": complete,
                "parts": self.parts,
                "instructions": "Read the log segments in order using read_evidence and this source. Start each segment at offset 0.",
            });
            match store
                .storage(StorageRequest::PutEvidence {
                    call: call.clone(),
                    content: manifest.to_string(),
                })
                .await
            {
                Ok(_) => Some(call),
                Err(error) => {
                    self.storage_error = Some(error.code);
                    complete = false;
                    None
                }
            }
        } else {
            None
        };
        let reference = json!({
            "stream": stream,
            "complete": complete,
            "collectedBytes": self.stored_bytes,
            "receivedBytes": self.received,
            "error": self.storage_error,
            "reportedLocation": self.location,
            "read_evidence": pointer.as_ref().map(|call| json!({"source":store.task,"call":call,"offset":0,"target":{"kind":"end"}})),
        });
        let mut reference = reference;
        if pointer.is_none() && !self.parts.is_empty() {
            reference["partEvidence"] = json!({
                "source": store.task,
                "calls": self.parts,
            });
        }
        let preview = if self.head == self.tail {
            self.head
        } else {
            format!("{}\n…\n{}", self.head, self.tail)
        };
        (
            format!("{preview}\n[{reference}]"),
            Some(reference),
            !complete,
        )
    }
}

static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)^.*(?:authorization\s*:|set-cookie:|cookie:|bearer\s+\S+|(?:api[_-]?key|password|access_token|secret|token)["']?\s*[:=]|https?://[^\s/]+:[^/\s]+@|-----BEGIN .*PRIVATE KEY-----).*$"#).expect("static log redaction")
});
static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)(?:file\s+"[^"\r\n]+", line \d+|(?:[a-z]:)?[^\s"<>]*\.[a-z0-9_]+(?::\d+(?::\d+)?|\(\d+,\d+\)))"#).expect("static source location")
});
#[cfg(test)]
fn scrub(text: &str) -> String {
    let mut key = false;
    let mut safe = String::new();
    for line in text.split_inclusive('\n') {
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            key = true
        }
        if key {
            safe.push_str("[redacted]\n")
        } else {
            safe.push_str(&SECRET.replace_all(line, "[redacted]"))
        }
        if line.contains("-----END ") && line.contains("PRIVATE KEY-----") {
            key = false
        }
    }
    safe
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks_and_redaction() {
        let mut c = Capture::default();
        c.push("stderr", b"API_").unwrap();
        c.push("stderr", b"KEY=testfixture\n").unwrap();
        let payload = "x".repeat(50000) + "\n报错 src/中文.ts:42:3";
        for part in payload.as_bytes().chunks(3) {
            c.push("stdout", part).unwrap()
        }
        let mut value = json!({});
        c.finish(&mut value);
        assert_eq!(value["stdout"], payload);
        assert!(!scrub(value["stderr"].as_str().unwrap()).contains("testfixture"));
        assert_eq!(
            LOCATION.find(&payload).unwrap().as_str(),
            "src/中文.ts:42:3"
        );
        assert!(
            !scrub("-----BEGIN PRIVATE KEY-----\nprivatefixture\n-----END PRIVATE KEY-----")
                .contains("privatefixture")
        );
        assert_eq!(value["logTruncated"], false);
    }
}
