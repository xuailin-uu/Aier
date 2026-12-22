//! The host owns destinations, cancellation and durable state. The isolated
//! researcher only interprets the receipt, never receives filesystem authority.
use super::agent_settings::HostParameters;
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ai_agent_repository::AgentJournal,
    modules::{mcp_plugins::is_private_or_reserved, web_search::WebSearchService},
};
use reqwest::header;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(super) fn public_job(mut job: Value) -> Value {
    if let Some(payload) = job.get_mut("payload").and_then(Value::as_object_mut) {
        payload.remove("privateCandidate");
    }
    job
}

fn denied() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_not_allowed",
        "任务、当前授权或网络目标不匹配",
    )
}
fn network() -> AppErrorDto {
    AppErrorDto::new("ai.network_failed", "未能取得完整的网络资源")
}
fn mismatch() -> AppErrorDto {
    AppErrorDto::new("ai.agent_download_invalid", "下载内容、版本或摘要不符")
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Goal {
    Search {
        query: String,
    },
    Download {
        url: String,
        sha256: Option<String>,
        mime: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Command {
        command: String,
        timeout_ms: Option<u64>,
        verify: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    HostCommand {
        call: String,
        timeout_ms: u64,
    },
    Evidence {
        source: uuid::Uuid,
        call: String,
        offset: u32,
        target: crate::infrastructure::ai_agent_repository::EvidenceTarget,
    },
}

fn public_url(raw: &str, user: &str) -> AppResult<reqwest::Url> {
    let url = reqwest::Url::parse(raw).map_err(|_| denied())?;
    let authorized = user.match_indices(raw).any(|(at, _)| {
        let prefix = user[..at]
            .rsplit(['\n', '。', ';', '；'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let suffix = &user[at + raw.len()..];
        (prefix.contains("下载") || prefix.split_whitespace().any(|term| term == "download"))
            && ![
                "不下载",
                "不要",
                "禁止",
                "勿",
                "无需",
                "别",
                "don't",
                "not ",
                "never ",
            ]
            .iter()
            .any(|word| prefix.contains(word))
            && (suffix.is_empty()
                || suffix.starts_with(|ch: char| {
                    ch.is_whitespace() || "，。；、）】》<>\"')".contains(ch)
                }))
    });
    if !authorized
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.domain().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port_or_known_default() != Some(443)
    {
        return Err(denied());
    }
    Ok(url)
}

fn parse(spec: &Value, user: &str, network: bool) -> AppResult<Goal> {
    let goal: Goal = serde_json::from_value(spec.clone()).map_err(|_| denied())?;
    match &goal {
        Goal::Search { query }
            if network && !query.trim().is_empty() && query.chars().count() <= 400 => {}
        Goal::Download { url, sha256, .. } if network => {
            public_url(url, user)?;
            if sha256
                .as_ref()
                .is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(denied());
            }
        }
        Goal::Command { command, timeout_ms, verify }
            if !command.trim().is_empty() && !command.contains('\0') && command.len() <= 16_384
                && verify.as_ref().is_none_or(|text| !text.trim().is_empty() && !text.contains('\0') && text.len() <= 16_384) =>
        {
            super::sandbox::command_timeout(*timeout_ms, 1)?;
        }
        Goal::HostCommand { call, timeout_ms } if !call.is_empty() => {
            super::sandbox::command_timeout(Some(*timeout_ms), 1)?;
        }
        Goal::Evidence { .. } => {}
        _ => return Err(denied()),
    }
    Ok(goal)
}

#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    pub store: &'a AgentJournal,
    pub epoch: i64,
    pub params: HostParameters,
    pub user: &'a str,
    pub search: Option<&'a WebSearchService>,
    pub project: Option<&'a std::sync::Arc<super::projects::ProjectRun>>,
    pub write_allowed: bool,
}
impl Context<'_> {
    fn verify_write_scope(&self) -> AppResult<()> {
        if !self.write_allowed || !self.project.is_some_and(|project| project.writable_mount("project")) {
            return Err(denied());
        }
        if !super::task_shell::writeback_qualified() {
            return Err(super::sandbox::background_writeback_unavailable());
        }
        Ok(())
    }

    pub async fn finish_host_command(&self, key: &str, result: AppResult<Value>) -> AppResult<Value> {
        let job = self.store.job(key).await?;
        match job["state"].as_str() {
            Some("accepted") => match result {
                Ok(payload) => {
                    self.store.transition_job(key, self.epoch, "accepted", "received", Some(&payload)).await?;
                }
                Err(error) if error.code == "ai.cancelled" => {
                    return self.store.transition_job(key, self.epoch, "accepted", "cancelled", None).await;
                }
                Err(error) => {
                    let code = if error.code == "ai.task_shell_timeout" {
                        "ai.agent_operation_uncertain"
                    } else {
                        &error.code
                    };
                    return self.store.transition_job(key, self.epoch, "accepted", "failed",
                        Some(&json!({"error":code,"message":error.message}))).await;
                }
            },
            Some("received") => (),
            _ => return Ok(job),
        }
        self.store.transition_job(key, self.epoch, "received", "completed",
            Some(&json!("Command receipt received"))).await
    }

    pub async fn recover_host_command(&self, key: &str, job: Value) -> AppResult<Value> {
        let Goal::HostCommand { call, .. } = parse(&job["spec"], self.user, self.search.is_some())?
        else {
            return Err(denied());
        };
        if !matches!(job["state"].as_str(), Some("accepted" | "received")) {
            return Ok(job);
        }
        let saved = self.store.completed_sandbox_command(&super::sandbox::mutation_key(&call)).await?;
        self.finish_host_command(key, saved.ok_or_else(|| AppErrorDto::new(
            "ai.agent_operation_uncertain", "命令中断且没有终态回执，请先核对已执行结果",
        ))).await
    }

    pub async fn report(
        &self,
        key: &str,
        data: Option<Value>,
        sandbox: &mut super::sandbox::Sandbox,
        slots: std::sync::Arc<tokio::sync::Semaphore>,
        cancel: &CancellationToken,
    ) -> AppResult<Value> {
        let job = self.store.job(key).await?;
        let data = if matches!(parse(&job["spec"], self.user, self.search.is_some())?, Goal::Command { verify: Some(_), .. }) {
            self.verify_write_scope()?;
            if job["state"] != "received" || cancel.is_cancelled() || self.store.generation().await? != self.epoch {
                return Err(denied());
            }
            #[cfg(windows)]
            {
                let scope = super::sandbox::Scope { project: self.project, store: self.store, slots, cancellation: cancel };
                let receipt = sandbox.publish_background_edit(&scope, key, job["payload"]["privateCandidate"].clone()).await?;
                Some(json!(receipt.to_string()))
            }
            #[cfg(not(windows))]
            {
                let _ = (slots, sandbox);
                return Err(super::sandbox::background_writeback_unavailable());
            }
        } else {
            data
        };
        self.action("report", "", key, data).await
    }

    pub async fn action(
        &self,
        action: &str,
        parent: &str,
        key: &str,
        data: Option<Value>,
    ) -> AppResult<Value> {
        if action == "restore" {
            return Ok(json!(self.store.open_jobs().await?));
        }
        if action == "start" {
            let mut spec = data.ok_or_else(denied)?;
            let goal = parse(&spec, self.user, self.search.is_some())?;
            if matches!(goal, Goal::HostCommand { .. }) {
                return Err(denied());
            }
            if let Goal::Command { command, verify, .. } = goal {
                if let Some(verify) = verify {
                    self.verify_write_scope()?;
                    spec["verify"] = json!(format!("{:x}", Sha256::digest(verify.as_bytes())));
                }
                // The operation intent and its output survive a restart. Raw shell
                // text can contain credentials and remains inside the active broker.
                spec["command"] = json!(format!("{:x}", Sha256::digest(command.as_bytes())));
            }
            return self
                .store
                .register_job(parent, &spec, self.params.max_subagents, self.epoch)
                .await;
        }
        let job = self.store.job(key).await?;
        let state = job["state"].as_str().ok_or_else(denied)?;
        if parse(&job["spec"], self.user, self.search.is_some()).is_err() {
            // An old receipt must never re-enable a capability that was revoked.
            // Close the affected branch without returning its previous payload.
            let state = match state {
                "completed" | "failed" => {
                    self.store
                        .transition_job(key, self.epoch, state, "consumed", None)
                        .await?;
                    "consumed"
                }
                "accepted" | "received" => {
                    self.store
                        .transition_job(key, self.epoch, state, "cancelled", None)
                        .await?;
                    self.store.discard_parts(key, self.epoch).await?;
                    "cancelled"
                }
                _ => state,
            };
            return Ok(
                json!({"handle":key,"state":state,"spec":job["spec"],"report":{"error":"ai.agent_tool_not_allowed"}}),
            );
        }
        let next = match (action, state) {
            ("get", _)
            | ("collect", "consumed" | "cancelled")
            | ("cancel", "cancelled" | "consumed") => return Ok(job),
            ("collect" | "cancel", "completed" | "failed") => "consumed",
            ("report", "received")
                if data
                    .as_ref()
                    .is_some_and(|d| d.as_str().is_some_and(|s| !s.trim().is_empty())) =>
            {
                "completed"
            }
            ("fail", "received" | "accepted") => "failed",
            ("cancel", "accepted" | "received") => "cancelled",
            _ => return Err(denied()),
        };
        let job = self
            .store
            .transition_job(key, self.epoch, state, next, data.as_ref())
            .await?;
        if next == "cancelled" {
            self.store.discard_parts(key, self.epoch).await?;
        }
        Ok(job)
    }
    pub async fn execute(
        self,
        key: &str,
        cancel: CancellationToken,
        slots: std::sync::Arc<tokio::sync::Semaphore>,
        plan: Option<Value>,
    ) -> AppResult<Value> {
        let job = self.store.job(key).await?;
        if job["state"] != "accepted" {
            return Ok(job);
        }
        if cancel.is_cancelled() || self.store.generation().await? != self.epoch {
            return Err(denied());
        }
        let goal = parse(&job["spec"], self.user, self.search.is_some())?;
        let command_ms = match &goal {
            Goal::Command { timeout_ms, .. } => Some(super::sandbox::command_timeout(
                *timeout_ms,
                u64::from(if self.project.is_some() { self.params.project_command_timeout_s }
                    else { self.params.sandbox_command_timeout_s }) * 1000,
            )?),
            _ => None,
        };
        let timeout = match &goal {
            Goal::Command { .. } => Duration::from_millis(command_ms.unwrap_or_default()) + Duration::from_secs(12),
            Goal::Search { .. } => Duration::from_secs(self.params.search_timeout_s.into()),
            _ => Duration::from_secs(self.params.dependency_timeout_s.into()),
        };
        let run_arguments = plan.as_ref();
        let review_plan = if command_ms.is_some() {
            run_arguments.and_then(|data| data.get("plan")).cloned()
        } else {
            plan.clone()
        };
        let execute = async {
            match goal {
                Goal::Search { query } => {
                    let mut items = self
                        .search
                        .ok_or_else(denied)?
                        .search_for_agent(&query, self.params.search_results, self.params.search_timeout_s)
                        .await?;
                    let count = items.len();
                    let limit = self.params.search_snippet_chars as usize;
                    let partial = count > self.params.search_results as usize
                        || items.iter().any(|r| r.snippet.chars().count() > limit);
                    items.truncate(self.params.search_results as usize);
                    Ok(
                        json!({"query":query,"partial":partial,"at":chrono::Utc::now().to_rfc3339(),"sources":items.into_iter().map(|r|json!({
                        "title":r.title,"url":r.url,"publishedAt":r.published_at,"snippet":r.snippet.chars().take(limit).collect::<String>()
                    })).collect::<Vec<_>>() }),
                    )
                }
                Goal::Download { url, sha256, mime } => {
                    self.download(key, public_url(&url, self.user)?, sha256, mime)
                        .await
                }
                Goal::Command { command: digest, verify, .. } => {
                    let command = run_arguments.and_then(|data| data["command"].as_str()).ok_or_else(|| {
                        AppErrorDto::new("ai.agent_background_command_interrupted", "命令未返回回执，恢复后需要重新提交")
                    })?;
                    if format!("{:x}", Sha256::digest(command.as_bytes())) != digest {
                        return Err(denied());
                    }
                    if let Some(expected) = verify {
                        self.verify_write_scope()?;
                        let verify = run_arguments.and_then(|data| data["verify"].as_str()).ok_or_else(denied)?;
                        if format!("{:x}", Sha256::digest(verify.as_bytes())) != expected {
                            return Err(denied());
                        }
                        #[cfg(windows)]
                        {
                            let scope = super::sandbox::Scope { project: self.project, store: self.store,
                                slots: slots.clone(), cancellation: &cancel };
                            let candidate = super::sandbox::Sandbox::prepare_background_edit(
                                &scope, command, verify, command_ms.ok_or_else(denied)?,
                            ).await?;
                            return Ok(json!({"privateCandidate":candidate,"verified":true}));
                        }
                        #[cfg(not(windows))]
                        return Err(super::sandbox::background_writeback_unavailable());
                    }
                    let snapshot = if let Some(project) = self.project.cloned() {
                        super::projects::blocking(slots.clone(), move || project.sandbox_snapshot()).await?
                    } else {
                        super::sandbox::Snapshot::default()
                    };
                    let external = snapshot.files.keys().any(|path| path.starts_with("/external/"))
                        || snapshot.layout.keys().any(|path| path.starts_with("/external/"));
                    let result = super::task_shell::TaskShell::default().read_only_at(
                        json!({"command":command,"project":self.project.is_some(),"projectWritable":false,
                            "external":external,"externalWritable":false,"capture":false,"network":false,
                            "hostDrives":false,"timeoutMs":command_ms,"files":snapshot.files,
                            "layout":snapshot.layout,"catalog":snapshot.catalog}),
                        &cancel,
                        Some(self.store),
                    ).await?;
                    Ok(result)
                }
                Goal::HostCommand { .. } => Err(denied()),
                Goal::Evidence {
                    source,
                    call,
                    offset,
                    target,
                } => {
                    let result = self
                        .store
                        .read_target(source, call, offset, 2048, target, Some((key, self.epoch)))
                        .await?;
                    if result.get("error").is_some() {
                        return Err(AppErrorDto::new(
                            "ai.agent_evidence_unavailable",
                            "证据不可用",
                        ));
                    }
                    Ok(result)
                }
            }
        };
        let result = tokio::select! {
            biased;
            _=cancel.cancelled()=>return Err(AppErrorDto::new("ai.cancelled","已取消")),
            r=tokio::time::timeout(timeout,execute)=>r.unwrap_or_else(|_|Err(AppErrorDto::new("ai.agent_timeout","后台任务超时")))
        };
        let (to, value) = match result {
            Ok(value) => ("received", value),
            Err(e) => ("failed", json!({"error":e.code,"message":e.message})),
        };
        let mut saved = self
            .store
            .transition_job(key, self.epoch, "accepted", to, Some(&value))
            .await?;
        if let Some(plan) = review_plan
            && to == "received"
        {
            let spec = job["spec"].clone();
            let index =
                super::projects::blocking(slots, move || Ok(candidate(&plan, &spec, &value)))
                    .await?;
            saved["candidate"] = json!(index);
        }
        Ok(saved)
    }

    async fn download(
        &self,
        key: &str,
        url: reqwest::Url,
        expected: Option<String>,
        mime: Option<String>,
    ) -> AppResult<Value> {
        let domain = url.domain().ok_or_else(denied)?;
        let addresses = tokio::net::lookup_host((domain, 443))
            .await
            .map_err(|_| network())?
            .collect::<Vec<_>>();
        if addresses.is_empty() || addresses.iter().any(|a| is_private_or_reserved(a.ip())) {
            return Err(denied());
        }
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .resolve_to_addrs(domain, &addresses)
            .build()
            .map_err(|_| network())?;
        self.transfer(key, url, expected, mime, client, &addresses)
            .await
    }

    async fn transfer(
        &self,
        key: &str,
        url: reqwest::Url,
        expected: Option<String>,
        mime: Option<String>,
        client: reqwest::Client,
        addresses: &[std::net::SocketAddr],
    ) -> AppResult<Value> {
        let mut hash = Sha256::new();
        let mut offset = 0i64;
        let mut version = String::new();
        while let Some((tag, part)) = self.store.part(key, offset).await? {
            if offset > 0 && version != tag {
                return Err(mismatch());
            }
            version = tag;
            offset += part.len() as i64;
            hash.update(part);
        }
        let mut req = client
            .get(url.clone())
            .header(header::ACCEPT_ENCODING, "identity");
        if offset > 0 && !version.is_empty() {
            req = req
                .header(header::RANGE, format!("bytes={offset}-"))
                .header(header::IF_RANGE, &version);
        }
        let mut response = req.send().await.map_err(|_| network())?;
        if response
            .remote_addr()
            .is_none_or(|address| !addresses.contains(&address))
        {
            return Err(denied());
        }
        let headers = response.headers();
        let get = |name: header::HeaderName| {
            headers
                .get(name)
                .and_then(|s| s.to_str().ok())
                .unwrap_or("")
                .to_owned()
        };
        let tag = get(header::ETAG);
        let tag = if tag.starts_with('"') && tag.ends_with('"') {
            tag
        } else {
            String::new()
        };
        let content = get(header::CONTENT_TYPE)
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if content.is_empty()
            || content.contains("html")
            || mime.is_some_and(|m| !m.eq_ignore_ascii_case(&content))
            || !matches!(get(header::CONTENT_ENCODING).as_str(), "" | "identity")
        {
            return Err(mismatch());
        }
        let total = match response.status().as_u16() {
            200 => {
                if offset != 0 {
                    self.store.discard_parts(key, self.epoch).await?;
                    offset = 0;
                    hash = Sha256::new();
                }
                response.content_length()
            }
            206 if offset > 0 && tag == version && !tag.is_empty() => Some(range_total(
                &get(header::CONTENT_RANGE),
                offset,
                response.content_length(),
            )?),
            _ => return Err(mismatch()),
        };
        // Coalesce transport chunks to keep disk transactions independent of packet sizes.
        let mut block = Vec::new();
        loop {
            let chunk = response.chunk().await.map_err(|_| network())?;
            if let Some(bytes) = &chunk {
                block.extend_from_slice(bytes);
            }
            if !block.is_empty() && (chunk.is_none() || block.len() >= 64 * 1024) {
                if offset == 0 {
                    check_header(&block)?;
                }
                self.store
                    .append_part(key, self.epoch, offset, &tag, &block)
                    .await?;
                hash.update(&block);
                offset += block.len() as i64;
                block.clear();
            }
            if chunk.is_none() {
                break;
            }
        }
        let digest = format!("{:x}", hash.finalize());
        if offset == 0
            || total.is_some_and(|n| n != offset as u64)
            || expected.is_some_and(|h| !h.eq_ignore_ascii_case(&digest))
        {
            return Err(mismatch());
        }
        Ok(
            json!({"artifact":format!("/downloads/{key}"),"sha256":digest,"bytes":offset,"mime":content,"etag":tag,"source":url.as_str()}),
        )
    }
}
#[cfg(test)]
pub(super) async fn check_transfer(store: &AgentJournal, epoch: i64, key: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let context = Context {
        store,
        epoch,
        user: "",
        search: None,
        project: None,
        write_allowed: false,
        params: super::agent_settings::AiAgentSettings::default()
            .host_parameters()
            .unwrap(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for (status, headers, body) in [
            (
                "302 Found",
                "Location: https://example.org/elsewhere\r\n",
                "",
            ),
            ("200 OK", "", "<html>login"),
            ("200 OK", "ETag: \"one\"\r\n", "ab"),
            (
                "206 Partial Content",
                "ETag: \"two\"\r\nContent-Range: bytes 2-2/3\r\n",
                "c",
            ),
            (
                "206 Partial Content",
                "ETag: \"one\"\r\nContent-Range: bytes 2-2/3\r\n",
                "c",
            ),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = [0; 4096];
            let n = socket.read(&mut data).await.unwrap();
            if status.starts_with("206") {
                let request = String::from_utf8_lossy(&data[..n]).to_ascii_lowercase();
                assert!(
                    request.contains("range: bytes=2-") && request.contains("if-range: \"one\"")
                );
            }
            socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/plain\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let url = reqwest::Url::parse(&format!("http://{addr}/fixture")).unwrap();
    let addresses = [addr];
    let expected = format!("{:x}", Sha256::digest(b"abc"));
    for _ in 0..4 {
        assert!(
            context
                .transfer(
                    key,
                    url.clone(),
                    Some(expected.clone()),
                    None,
                    client.clone(),
                    &addresses
                )
                .await
                .is_err()
        );
    }
    let file = context
        .transfer(key, url, Some(expected.clone()), None, client, &addresses)
        .await
        .unwrap();
    assert_eq!(file["bytes"], 3);
    assert_eq!(file["sha256"], expected);
    server.await.unwrap();
}
fn candidate(plan: &Value, spec: &Value, payload: &Value) -> Option<usize> {
    let verified = match spec["kind"].as_str()? {
        "evidence" => {
            spec["target"]["kind"] == "until"
                && payload["reason"] == "matched"
                && payload["complete"] == true
        }
        "download" => spec["sha256"]
            .as_str()?
            .eq_ignore_ascii_case(payload["sha256"].as_str()?),
        _ => false,
    };
    if !verified {
        return None;
    }
    let text = plan["content"].as_str()?;
    let mut ids = plan["items"]
        .as_array()?
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.as_str() == Some(text));
    let (index, _) = ids.next()?;
    ids.next().is_none().then_some(index)
}
fn check_header(block: &[u8]) -> AppResult<()> {
    let preview = String::from_utf8_lossy(&block[..block.len().min(4096)]).to_ascii_lowercase();
    if ["<html", "<!doctype html", "<form"]
        .iter()
        .any(|tag| preview.contains(tag))
    {
        return Err(mismatch());
    }
    Ok(())
}
fn range_total(raw: &str, offset: i64, len: Option<u64>) -> AppResult<u64> {
    let (range, total) = raw
        .strip_prefix("bytes ")
        .and_then(|s| s.split_once('/'))
        .ok_or_else(mismatch)?;
    let total = total.parse::<u64>().map_err(|_| mismatch())?;
    if total <= offset as u64
        || range != format!("{offset}-{}", total - 1)
        || len.is_some_and(|n| n != total - offset as u64)
    {
        return Err(mismatch());
    }
    Ok(total)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn todo_candidate_needs_unique_verified_evidence() {
        let plan = json!({"content":"read","items":["other","read"]});
        let spec = json!({"kind":"evidence","target":{"kind":"until"}});
        let payload = json!({"reason":"matched","complete":true});
        assert_eq!(candidate(&plan, &spec, &payload), Some(1));
        assert!(candidate(&plan, &spec, &json!({"reason":"matched","complete":false})).is_none());
        assert!(
            candidate(
                &json!({"items":["read","read"],"content":"read"}),
                &spec,
                &payload
            )
            .is_none()
        );
        assert!(
            candidate(
                &plan,
                &json!({"kind":"download","sha256":"f"}),
                &json!({"sha256":"e"})
            )
            .is_none()
        );
        assert!(candidate(&plan, &json!({"kind":"search"}), &payload).is_none());
    }
    #[test]
    fn controlled_download() {
        let target = "https://example.org/data.tar";
        assert!(public_url(target, &format!("下载 {target}")).is_ok());
        assert!(public_url(target, "仅检索").is_err());
        assert!(public_url(target, &format!("不要下载 {target}")).is_err());
        assert!(public_url(target, &format!("请下载{target}")).is_ok());
        assert!(public_url(target, &format!("下载 {target}.bak")).is_err());
        for url in [
            "http://example.org",
            "https://127.0.0.1",
            "https://u:p@example.org",
            "https://example.org:8443",
            "https://example.org/a?token=x",
        ] {
            assert!(public_url(url, &format!("下载 {url}")).is_err());
        }
        assert!(parse(&json!({"kind":"search","query":"q"}), "", false).is_err());
        assert!(check_header(b"<html><form>").is_err());
        assert!(check_header(b"valid data").is_ok());
        assert_eq!(range_total("bytes 12-25/26", 12, Some(14)).unwrap(), 26);
        assert!(range_total("bytes 11-25/26", 12, Some(14)).is_err());
    }
}
