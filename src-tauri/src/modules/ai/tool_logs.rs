//! Keep stdout and stderr independent until the command ends. Never put raw chunks in tracing.
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_agent_repository::{AgentJournal, StorageRequest};
use crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
        result["logTruncated"] = json!(self.cut);
    }
}

static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)^.*(?:authorization\s*:|set-cookie:|cookie:|bearer\s+\S+|(?:api[_-]?key|password|access_token|secret|token)["']?\s*[:=]|https?://[^\s/]+:[^/\s]+@|-----BEGIN .*PRIVATE KEY-----).*$"#).expect("static log redaction")
});
static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)(?:file\s+"[^"\r\n]+", line \d+|(?:[a-z]:)?[^\s"<>]*\.[a-z0-9_]+(?::\d+(?::\d+)?|\(\d+,\d+\)))"#).expect("static source location")
});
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
pub(super) async fn archive(
    store: &AgentJournal,
    out: &mut String,
    err: &mut String,
    complete: bool,
) -> Vec<Value> {
    let mut references = Vec::new();
    for (stream, log) in [("stdout", out), ("stderr", err)] {
        if log.is_empty() {
            continue;
        }
        *log = scrub(log);
        if log.len() <= 32 * 1024 && complete {
            continue;
        }
        let hash = format!("{:x}", Sha256::digest(log.as_bytes()));
        let call = format!("log-{stream}-{hash}");
        let info = match store
            .storage(StorageRequest::PutEvidence {
                call: call.clone(),
                content: log.clone(),
            })
            .await
        {
            Ok(_) => {
                json!({"source":store.task,"call":call,"offset":0,"target":{"kind":"end"},"complete":complete,"bytes":log.len(),"sha256":hash})
            }
            Err(e) => json!({"error":e.code,"complete":false,"bytes":log.len()}),
        };
        references.push(json!({"stream":stream,"read_evidence":info}));
        let location = LOCATION.find(log).map(|m| m.as_str().to_string());
        let diagnostic = log
            .lines()
            .find(|l| l.contains("Error") || l.contains("error") || l.contains("FAILED"))
            .map(|l| l.chars().take(512).collect::<String>());
        log.truncate(log.floor_char_boundary(log.len().min(4096)));
        log.push_str(&format!("\n[{}]\n",json!({"stream":stream,"read_evidence":info,"reportedLocation":location,"diagnostic":diagnostic})));
    }
    references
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
