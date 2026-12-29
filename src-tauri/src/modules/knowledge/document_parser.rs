#[cfg(not(all(test, unix)))]
use crate::infrastructure::process_job::ProcessJob;
use super::documents::{KnowledgeDocument, document_error};
use super::settings::{KnowledgeMinerUModelVersion, KnowledgeMinerUSettings};
use crate::{
    error::{AppResult, ResultExt},
    infrastructure::parser_engine_repository::ParserEngineRepository,
    modules::parser_engines::{
        domain::{MINERU_V4_MAX_BATCH_SIZE, MinerUInvocationMode, ParserEngineKind},
        mineru_v4::{
            MinerUBatchFileInput, MinerUBatchRequestOptions, build_mineru_http_client,
            parse_mineru_v4_batch,
        },
    },
};
use reqwest::Client;
use std::{
    collections::HashMap,
    path::Path,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{Mutex, Semaphore, oneshot},
};
use tokio_util::sync::CancellationToken;

const MAX_PARSED_BYTES: u64 = 4 * 1024 * 1024;
const MINERU_BATCH_COALESCE_WINDOW: Duration = Duration::from_millis(200);

#[derive(Hash, PartialEq, Eq)]
struct BatchKey {
    knowledge_base_id: String,
    api_base_url: String,
    model_version: String,
    enable_formula: bool,
    enable_table: bool,
    language: String,
}

struct PendingBatchItem {
    input: MinerUBatchFileInput,
    tx: oneshot::Sender<AppResult<String>>,
}

struct PendingBatchGroup {
    options: MinerUBatchRequestOptions,
    items: Vec<PendingBatchItem>,
}

pub struct MinerUBatchCoordinator {
    client: Option<Client>,
    groups: Mutex<HashMap<BatchKey, PendingBatchGroup>>,
}

impl Default for MinerUBatchCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl MinerUBatchCoordinator {
    pub fn new() -> Self {
        Self {
            client: build_mineru_http_client().ok(),
            groups: Mutex::new(HashMap::new()),
        }
    }

    pub async fn parse_file(
        self: &Arc<Self>,
        knowledge_base_id: &str,
        options: MinerUBatchRequestOptions,
        input: MinerUBatchFileInput,
        batch_enabled: bool,
        batch_limit: usize,
        cancellation: &CancellationToken,
        blocking_slots: Arc<Semaphore>,
    ) -> AppResult<String> {
        let client = self
            .client
            .clone()
            .ok_or_else(|| document_error("client", "无法初始化 MinerU API 客户端"))?;
        let effective_limit = batch_limit.clamp(1, MINERU_V4_MAX_BATCH_SIZE);
        if !batch_enabled || effective_limit <= 1 {
            return run_single_mineru_v4(&client, &blocking_slots, &options, input, cancellation)
                .await;
        }

        let key = BatchKey {
            knowledge_base_id: knowledge_base_id.to_owned(),
            api_base_url: options.api_base_url.clone(),
            model_version: options.model_version.clone(),
            enable_formula: options.enable_formula,
            enable_table: options.enable_table,
            language: options.language.clone(),
        };
        let (tx, rx) = oneshot::channel();
        let should_flush_now;
        let should_schedule;
        {
            let mut groups = self.groups.lock().await;
            let group = groups.entry(key).or_insert_with(|| PendingBatchGroup {
                options: options.clone(),
                items: Vec::with_capacity(effective_limit),
            });
            group.items.push(PendingBatchItem { input, tx });
            should_schedule = group.items.len() == 1;
            should_flush_now = group.items.len() >= effective_limit;
        }

        if should_flush_now {
            let coordinator = Arc::clone(self);
            let slots = Arc::clone(&blocking_slots);
            let flush_key = BatchKey {
                knowledge_base_id: knowledge_base_id.to_owned(),
                api_base_url: options.api_base_url,
                model_version: options.model_version,
                enable_formula: options.enable_formula,
                enable_table: options.enable_table,
                language: options.language,
            };
            tokio::spawn(async move {
                coordinator.flush_group(flush_key, client, slots).await;
            });
        } else if should_schedule {
            let coordinator = Arc::clone(self);
            let slots = Arc::clone(&blocking_slots);
            let flush_key = BatchKey {
                knowledge_base_id: knowledge_base_id.to_owned(),
                api_base_url: options.api_base_url,
                model_version: options.model_version,
                enable_formula: options.enable_formula,
                enable_table: options.enable_table,
                language: options.language,
            };
            tokio::spawn(async move {
                tokio::time::sleep(MINERU_BATCH_COALESCE_WINDOW).await;
                coordinator.flush_group(flush_key, client, slots).await;
            });
        }

        tokio::select! {
            _ = cancellation.cancelled() => Err(document_error("cancelled", "文档处理已取消")),
            result = rx => result.map_err(|_| document_error("mineru_batch_dropped", "MinerU 批量解析任务意外中断"))?,
        }
    }

    async fn flush_group(&self, key: BatchKey, client: Client, blocking_slots: Arc<Semaphore>) {
        let Some(group) = self.groups.lock().await.remove(&key) else {
            return;
        };
        if group.items.is_empty() {
            return;
        }
        let mut senders: HashMap<String, oneshot::Sender<AppResult<String>>> =
            HashMap::with_capacity(group.items.len());
        let mut inputs = Vec::with_capacity(group.items.len());
        for item in group.items {
            senders.insert(item.input.data_id.clone(), item.tx);
            inputs.push(item.input);
        }
        let batch_token = CancellationToken::new();
        match parse_mineru_v4_batch(&client, &blocking_slots, &group.options, inputs, &batch_token)
            .await
        {
            Ok(outcomes) => {
                for outcome in outcomes {
                    if let Some(tx) = senders.remove(&outcome.data_id) {
                        let res = match (outcome.markdown, outcome.error) {
                            (Some(markdown), _) if !markdown.trim().is_empty() => Ok(markdown),
                            (_, Some(error)) => Err(error),
                            _ => Err(document_error(
                                "parser_output",
                                "MinerU 批量解析未返回有效 Markdown",
                            )),
                        };
                        let _ = tx.send(res);
                    }
                }
                for (_, tx) in senders {
                    let _ = tx.send(Err(document_error(
                        "parser_output",
                        "MinerU 批量结果缺少该文档记录",
                    )));
                }
            }
            Err(error) => {
                for (_, tx) in senders {
                    let _ = tx.send(Err(error.clone()));
                }
            }
        }
    }
}

async fn run_single_mineru_v4(
    client: &Client,
    blocking_slots: &Arc<Semaphore>,
    options: &MinerUBatchRequestOptions,
    input: MinerUBatchFileInput,
    cancellation: &CancellationToken,
) -> AppResult<String> {
    let data_id = input.data_id.clone();
    let mut outcomes =
        parse_mineru_v4_batch(client, blocking_slots, options, vec![input], cancellation).await?;
    let outcome = outcomes
        .drain(..)
        .find(|item| item.data_id == data_id)
        .ok_or_else(|| document_error("parser_output", "MinerU 未返回该文档解析结果"))?;
    match (outcome.markdown, outcome.error) {
        (Some(markdown), _) if !markdown.trim().is_empty() => Ok(markdown),
        (_, Some(error)) => Err(error),
        _ => Err(document_error(
            "parser_output",
            "MinerU 未返回有效 Markdown",
        )),
    }
}

fn resolve_mineru_model_version(
    settings: &KnowledgeMinerUSettings,
    default_tier_model: &str,
    extension: &str,
) -> String {
    match settings.model_version {
        KnowledgeMinerUModelVersion::Auto => {
            if matches!(extension, "html" | "htm") {
                "MinerU-HTML".into()
            } else {
                default_tier_model.into()
            }
        }
        KnowledgeMinerUModelVersion::Pipeline => "pipeline".into(),
        KnowledgeMinerUModelVersion::Vlm => "vlm".into(),
        KnowledgeMinerUModelVersion::MinerUHtml => "MinerU-HTML".into(),
    }
}

pub async fn parse_document(
    repo: &ParserEngineRepository,
    mineru_batches: &Arc<MinerUBatchCoordinator>,
    mineru_options: &KnowledgeMinerUSettings,
    app_data: &Path,
    document: &KnowledgeDocument,
    bytes: &[u8],
    cancellation: &CancellationToken,
    slots: Arc<Semaphore>,
) -> AppResult<String> {
    if ["txt", "md", "csv", "json", "xml", "html", "htm"].contains(&document.file_type.as_str()) {
        if bytes.len() as u64 > MAX_PARSED_BYTES {
            return Err(document_error("text_too_large", "解析文本超过 4 MiB 预算"));
        }
        let text = String::from_utf8(bytes.to_vec())
            .map_err(|_| document_error("encoding", "文本文件需使用 UTF-8 编码"))?;
        return Ok(text);
    }
    let config = repo.get_settings().await?;
    let miner = document.engine == ParserEngineKind::MinerU;
    let extension = document
        .name
        .rsplit('.')
        .next()
        .unwrap_or("bin")
        .to_ascii_lowercase();

    if miner && config.miner_u.config.mode == MinerUInvocationMode::Api {
        let api_key = repo
            .api_key()
            .await?
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                document_error(
                    "mineru_api_key_missing",
                    "MinerU API 模式需要配置 API Key，请在解析引擎设置中保存",
                )
            })?;
        let model_version = resolve_mineru_model_version(
            mineru_options,
            config.miner_u.config.tier.v4_model_version(),
            &extension,
        );
        let options = MinerUBatchRequestOptions {
            api_base_url: config.miner_u.config.api_base_url.clone(),
            api_key,
            model_version,
            enable_formula: mineru_options.enable_formula,
            enable_table: mineru_options.enable_table,
            language: mineru_options.language.clone(),
            timeout: Duration::from_secs(u64::from(config.miner_u.config.timeout_seconds)),
            max_markdown_bytes: MAX_PARSED_BYTES as usize,
        };
        let input = MinerUBatchFileInput {
            file_name: format!("doc-{}.{}", &document.id.chars().take(12).collect::<String>(), extension),
            data_id: document.id.clone(),
            bytes: bytes.to_vec(),
            is_ocr: mineru_options.is_ocr,
            page_ranges: mineru_options.page_ranges.clone(),
        };
        return mineru_batches
            .parse_file(
                &document.knowledge_base_id,
                options,
                input,
                mineru_options.batch_enabled,
                mineru_options.batch_size as usize,
                cancellation,
                slots,
            )
            .await;
    }

    let _io_permit = slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| document_error("shutdown", "应用正在退出"))?;
    let (executable, timeout) = if miner {
        (
            &config.miner_u.config.executable_path,
            config.miner_u.config.timeout_seconds,
        )
    } else {
        (
            &config.mark_it_down.config.executable_path,
            config.mark_it_down.config.timeout_seconds,
        )
    };
    let directory = app_data.join("knowledge-document-work").join(&document.id);
    tokio::fs::create_dir_all(&directory)
        .await
        .app_error("knowledge.document.temp_failed", "无法创建解析临时目录")?;
    let input = directory.join(format!("input.{extension}"));
    let output = directory.join("output.md");
    let result = async {
        tokio::fs::write(&input, bytes).await.app_error("knowledge.document.temp_failed", "无法写入解析临时文件")?;
        let executable = if miner {
            crate::modules::parser_engines::resolve_process_executable(executable).await
        } else {
            crate::modules::parser_engines::resolve_markitdown_executable(executable, app_data).await
        };
        let mut command = Command::new(executable);
        if miner { command.args(["-p"]).arg(&input).arg("-o").arg(&directory).args(["-m", "auto"]); }
        else { command.arg(&input).arg("-o").arg(&output); }
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        #[cfg(windows)] command.creation_flags(0x08000000);
        let mut child = command.spawn().map_err(|_| document_error("parser_unavailable", "无法启动解析引擎，请检查安装与可执行文件配置"))?;
        // Unix test runs exercise the real converter and wait on its child.
        // Windows Job Object accounting is covered on a Windows host only.
        #[cfg(not(all(test, unix)))]
        let job = match ProcessJob::attach_with_process_budget(child.id(), Some((8, 1024 * 1024 * 1024))) {
            Ok(job) => job,
            Err(error) => { let _ = child.kill().await; let _ = child.wait().await; return Err(error); }
        };
        let status = tokio::select! {
            _ = cancellation.cancelled() => Err(document_error("cancelled", "文档处理已取消")),
            result = tokio::time::timeout(Duration::from_secs(timeout as u64), child.wait()) => match result { Ok(Ok(status)) if status.success() => Ok(()), Ok(_) => Err(document_error("parser_failed", "解析引擎运行失败，请检查文件格式与引擎配置")), Err(_) => Err(document_error("parser_timeout", "文档解析超时")) }
        };
        let _ = child.kill().await;
        let _ = child.wait().await;
        #[cfg(not(all(test, unix)))]
        tokio::task::spawn_blocking(move || job.terminate_and_wait(Duration::from_secs(2))).await.app_error("knowledge.document.cleanup_failed", "无法回收解析进程")??;
        status?;
        // MinerU local output has a bounded, known path selected by the configured CLI.
        let parsed = if miner { directory.join("input").join("auto").join("input.md") } else { output };
        let mut file = tokio::fs::File::open(parsed).await.app_error("knowledge.document.parser_output", "解析引擎未生成 Markdown 文档")?;
        let mut text = String::new();
        (&mut file).take(MAX_PARSED_BYTES + 1).read_to_string(&mut text).await.app_error("knowledge.document.parser_output", "无法读取解析内容")?;
        if text.len() as u64 > MAX_PARSED_BYTES || text.trim().is_empty() { return Err(document_error("parser_output", "解析内容为空或超过 4 MiB 预算")); }
        Ok(text)
    }.await;
    tokio::fs::remove_dir_all(&directory)
        .await
        .app_error("knowledge.document.cleanup_failed", "无法清理解析临时文件")?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn read_req(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
        let mut raw = Vec::new();
        let mut buf = [0_u8; 4096];
        let header_end = loop {
            let n = socket.read(&mut buf).await.unwrap();
            raw.extend_from_slice(&buf[..n]);
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8(raw[..header_end].to_vec()).unwrap();
        let len = headers
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while raw.len() < header_end + len {
            let n = socket.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
        }
        (headers, raw[header_end..header_end + len].to_vec())
    }

    async fn write_resp(socket: &mut tokio::net::TcpStream, status: &str, ctype: &str, body: &[u8]) {
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(header.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
    }

    fn zip_with_md(content: &str) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file("full.md", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn mineru_batch_coordinator_coalesces_two_documents_into_one_batch() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zip_a = zip_with_md("# Doc A");
        let zip_b = zip_with_md("# Doc B");
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let (h, body) = read_req(&mut s).await;
            assert!(h.starts_with("POST /api/v4/file-urls/batch HTTP/1.1"));
            let json: Value = serde_json::from_slice(&body).unwrap();
            let files = json["files"].as_array().unwrap();
            assert_eq!(files.len(), 2);
            assert_eq!(json["language"], "en");
            assert_eq!(json["enable_formula"], false);
            assert_eq!(json["enable_table"], true);
            let id_0 = files[0]["data_id"].as_str().unwrap().to_owned();
            let id_1 = files[1]["data_id"].as_str().unwrap().to_owned();
            let resp = format!(
                r#"{{"code":0,"msg":"ok","data":{{"batch_id":"kb-b1","file_urls":["http://{addr}/u/0","http://{addr}/u/1"]}}}}"#
            );
            write_resp(&mut s, "200 OK", "application/json", resp.as_bytes()).await;

            for _ in 0..2 {
                let (mut s, _) = listener.accept().await.unwrap();
                let _ = read_req(&mut s).await;
                write_resp(&mut s, "200 OK", "text/plain", b"").await;
            }

            let (mut s, _) = listener.accept().await.unwrap();
            let (h, _) = read_req(&mut s).await;
            assert!(h.starts_with("GET /api/v4/extract-results/batch/kb-b1 HTTP/1.1"));
            let poll = format!(
                r#"{{"code":0,"msg":"ok","data":{{"batch_id":"kb-b1","extract_result":[{{"data_id":"{id_0}","state":"done","full_zip_url":"http://{addr}/z/0"}},{{"data_id":"{id_1}","state":"done","full_zip_url":"http://{addr}/z/1"}}]}}}}"#
            );
            write_resp(&mut s, "200 OK", "application/json", poll.as_bytes()).await;

            for _ in 0..2 {
                let (mut s, _) = listener.accept().await.unwrap();
                let (h, _) = read_req(&mut s).await;
                let data = if h.starts_with("GET /z/0 ") {
                    &zip_a
                } else {
                    &zip_b
                };
                write_resp(&mut s, "200 OK", "application/zip", data).await;
            }
        });

        let coordinator = Arc::new(MinerUBatchCoordinator::new());
        let slots = Arc::new(Semaphore::new(2));
        let options = MinerUBatchRequestOptions {
            api_base_url: format!("http://{addr}"),
            api_key: "token".into(),
            model_version: "vlm".into(),
            enable_formula: false,
            enable_table: true,
            language: "en".into(),
            timeout: Duration::from_secs(10),
            max_markdown_bytes: 1024 * 1024,
        };
        let c1 = Arc::clone(&coordinator);
        let c2 = Arc::clone(&coordinator);
        let o1 = options.clone();
        let o2 = options;
        let s1 = Arc::clone(&slots);
        let s2 = Arc::clone(&slots);
        let t1 = CancellationToken::new();
        let t2 = CancellationToken::new();
        let (r1, r2) = tokio::join!(
            c1.parse_file(
                "kb-1",
                o1,
                MinerUBatchFileInput {
                    file_name: "a.pdf".into(),
                    data_id: "doc-a".into(),
                    bytes: b"%PDF-1.4".to_vec(),
                    is_ocr: true,
                    page_ranges: Some("1-2".into()),
                },
                true,
                2,
                &t1,
                s1,
            ),
            c2.parse_file(
                "kb-1",
                o2,
                MinerUBatchFileInput {
                    file_name: "b.pdf".into(),
                    data_id: "doc-b".into(),
                    bytes: b"%PDF-1.4".to_vec(),
                    is_ocr: true,
                    page_ranges: None,
                },
                true,
                2,
                &t2,
                s2,
            ),
        );
        let r1 = r1.unwrap();
        let r2 = r2.unwrap();
        assert!(r1 == "# Doc A" || r1 == "# Doc B");
        assert!(r2 == "# Doc A" || r2 == "# Doc B");
        assert_ne!(r1, r2);
        server.await.unwrap();
    }
}
