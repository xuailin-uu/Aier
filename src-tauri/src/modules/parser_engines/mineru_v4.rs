use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::parser_engines::domain::{
    MINERU_V4_MAX_BATCH_SIZE, validate_mineru_transfer_url,
};

pub const MINERU_V4_POLL_INTERVAL: Duration = Duration::from_secs(2);
const MAX_JSON_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_BATCH_ZIP_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct MinerUBatchFileInput {
    pub file_name: String,
    pub data_id: String,
    pub bytes: Vec<u8>,
    pub is_ocr: bool,
    pub page_ranges: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MinerUBatchRequestOptions {
    pub api_base_url: String,
    pub api_key: String,
    pub model_version: String,
    pub enable_formula: bool,
    pub enable_table: bool,
    pub language: String,
    pub timeout: Duration,
    pub max_markdown_bytes: usize,
}

#[derive(Debug, Clone)]
pub struct MinerUBatchFileOutcome {
    pub data_id: String,
    pub batch_id: String,
    pub markdown: Option<String>,
    pub error: Option<AppErrorDto>,
    pub trace_id: Option<String>,
}

pub enum WaitOutcome<T> {
    Ready(T),
    TimedOut,
    Cancelled,
}

pub fn remaining_duration(deadline: Instant) -> Option<Duration> {
    deadline.checked_duration_since(Instant::now())
}

pub async fn await_with_cancel<F: std::future::Future>(
    timeout: Duration,
    cancellation: &CancellationToken,
    future: F,
) -> WaitOutcome<F::Output> {
    tokio::select! {
        _ = cancellation.cancelled() => WaitOutcome::Cancelled,
        result = tokio::time::timeout(timeout, future) => match result {
            Ok(output) => WaitOutcome::Ready(output),
            Err(_) => WaitOutcome::TimedOut,
        },
    }
}

pub fn mineru_code_string(value: &Value) -> Option<String> {
    match value.get("code") {
        Some(Value::Number(number)) => Some(number.to_string()),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        _ => None,
    }
}

pub fn mineru_msg_string(value: &Value) -> Option<String> {
    value
        .get("msg")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(300).collect())
}

pub fn mineru_trace_id_string(value: &Value) -> Option<String> {
    value
        .get("trace_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(128).collect())
}

pub fn describe_mineru_v4_error(code: &str, msg: Option<&str>) -> (&'static str, String) {
    match code {
        "A0202" => (
            "parser_engine.mineru_api_authentication_failed",
            "MinerU API Token 无效（A0202），请检查 Bearer Token".into(),
        ),
        "A0211" => (
            "parser_engine.mineru_api_token_expired",
            "MinerU API Token 已过期（A0211），请更换新 Token".into(),
        ),
        "-500" => (
            "parser_engine.mineru_api_bad_request",
            "MinerU API 传参错误（-500）".into(),
        ),
        "-10001" => (
            "parser_engine.mineru_api_service_error",
            "MinerU 服务异常（-10001），请稍后重试".into(),
        ),
        "-10002" => (
            "parser_engine.mineru_api_bad_request",
            "MinerU API 请求参数错误（-10002）".into(),
        ),
        "-60001" => (
            "parser_engine.mineru_sample_batch_failed",
            "MinerU 生成上传 URL 失败（-60001）".into(),
        ),
        "-60002" => (
            "parser_engine.mineru_api_bad_request",
            "MinerU 不支持该文件格式（-60002）".into(),
        ),
        "-60007" => (
            "parser_engine.mineru_api_service_error",
            "MinerU 模型服务暂时不可用（-60007）".into(),
        ),
        "-60009" => (
            "parser_engine.mineru_api_queue_full",
            "MinerU 任务提交队列已满（-60009）".into(),
        ),
        "-60013" => (
            "parser_engine.mineru_api_authentication_failed",
            "没有权限访问该 MinerU 任务（-60013）".into(),
        ),
        "-60018" => (
            "parser_engine.mineru_api_quota_exceeded",
            "今日 MinerU 解析任务数量已达上限（-60018）".into(),
        ),
        _ => {
            let suffix = msg
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| format!("：{text}"))
                .unwrap_or_default();
            (
                "parser_engine.mineru_api_error",
                format!("MinerU API 返回错误（{code}）{suffix}"),
            )
        }
    }
}

pub fn format_mineru_progress(progress: Option<&Value>) -> Option<String> {
    let progress = progress?.as_object()?;
    let extracted = progress.get("extracted_pages").and_then(Value::as_u64)?;
    let total = progress.get("total_pages").and_then(Value::as_u64)?;
    Some(format!("已解析 {extracted}/{total} 页"))
}

pub fn mineru_progress_pages(progress: Option<&Value>) -> (Option<u64>, Option<u64>) {
    let Some(object) = progress.and_then(Value::as_object) else {
        return (None, None);
    };
    (
        object.get("extracted_pages").and_then(Value::as_u64),
        object.get("total_pages").and_then(Value::as_u64),
    )
}

pub fn join_non_empty(parts: Vec<Option<String>>) -> Option<String> {
    let collected = parts
        .into_iter()
        .flatten()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    (!collected.is_empty()).then(|| collected.join("；"))
}

pub fn sanitize_cache_key(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "batch".into()
    } else {
        cleaned
    }
}

pub fn extract_mineru_markdown_from_zip(
    zip_bytes: Vec<u8>,
    max_markdown_bytes: usize,
    truncate_chars: Option<usize>,
) -> AppResult<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|_| {
        AppErrorDto::new(
            "parser_engine.mineru_sample_extract_failed",
            "MinerU 返回的压缩包无法解压",
        )
    })?;
    let mut target_index: Option<usize> = None;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/").to_ascii_lowercase();
        if name == "full.md" || name.ends_with("/full.md") {
            target_index = Some(index);
            break;
        }
        if target_index.is_none() && name.ends_with(".md") {
            target_index = Some(index);
        }
    }
    let Some(index) = target_index else {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_sample_empty",
            "MinerU 结果压缩包中未找到 Markdown 文件",
        ));
    };
    let entry = archive.by_index(index).map_err(|_| {
        AppErrorDto::new(
            "parser_engine.mineru_sample_extract_failed",
            "无法读取 MinerU 结果压缩包中的 Markdown 文件",
        )
    })?;
    if entry.size() > max_markdown_bytes as u64 {
        return Err(AppErrorDto::new(
            "parser_engine.response_too_large",
            "MinerU 结果 Markdown 超过大小上限",
        ));
    }
    let mut buffer = Vec::with_capacity((entry.size() as usize).min(8 * 1024));
    entry
        .take((max_markdown_bytes + 1) as u64)
        .read_to_end(&mut buffer)
        .map_err(|_| {
            AppErrorDto::new(
                "parser_engine.mineru_sample_extract_failed",
                "读取 MinerU 结果 Markdown 失败",
            )
        })?;
    if buffer.len() > max_markdown_bytes {
        return Err(AppErrorDto::new(
            "parser_engine.response_too_large",
            "MinerU 结果 Markdown 超过大小上限",
        ));
    }
    let text = String::from_utf8_lossy(&buffer);
    if text.trim().is_empty() {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_sample_empty",
            "MinerU 返回的 Markdown 内容为空",
        ));
    }
    Ok(match truncate_chars {
        Some(limit) => text.chars().take(limit).collect(),
        None => text.into_owned(),
    })
}

pub async fn read_response_bounded(
    response: reqwest::Response,
    limit: usize,
    label: &str,
) -> AppResult<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AppErrorDto::new(
            "parser_engine.response_too_large",
            format!("{label}超过大小上限"),
        ));
    }
    let mut bytes = Vec::with_capacity(limit.min(8 * 1024));
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            AppErrorDto::new(
                "parser_engine.response_read_failed",
                format!("无法读取{label}"),
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(AppErrorDto::new(
                "parser_engine.response_too_large",
                format!("{label}超过大小上限"),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub fn build_mineru_http_client() -> AppResult<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .user_agent("developer-toolbox/0.1")
        .build()
        .map_err(|_| {
            AppErrorDto::new(
                "parser_engine.client_initialization_failed",
                "无法初始化解析引擎连接客户端",
            )
        })
}

pub async fn parse_mineru_v4_batch(
    client: &Client,
    blocking_slots: &Arc<Semaphore>,
    options: &MinerUBatchRequestOptions,
    files: Vec<MinerUBatchFileInput>,
    cancellation: &CancellationToken,
) -> AppResult<Vec<MinerUBatchFileOutcome>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    if files.len() > MINERU_V4_MAX_BATCH_SIZE {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_batch_too_large",
            format!("MinerU 单批最多支持 {MINERU_V4_MAX_BATCH_SIZE} 个文件"),
        ));
    }
    let deadline = Instant::now() + options.timeout;
    let payload_files: Vec<Value> = files
        .iter()
        .map(|file| {
            let mut item = serde_json::json!({
                "name": file.file_name,
                "data_id": file.data_id,
                "is_ocr": file.is_ocr,
            });
            if let Some(page_ranges) = file
                .page_ranges
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                item["page_ranges"] = Value::String(page_ranges.to_owned());
            }
            item
        })
        .collect();
    let payload = serde_json::json!({
        "files": payload_files,
        "model_version": options.model_version,
        "enable_formula": options.enable_formula,
        "enable_table": options.enable_table,
        "language": options.language,
    });

    // Step 1: POST /api/v4/file-urls/batch
    let batch_url = format!("{}/api/v4/file-urls/batch", options.api_base_url);
    let remaining = remaining_duration(deadline).ok_or_else(|| {
        AppErrorDto::new("parser_engine.mineru_batch_timeout", "MinerU 批量解析超时")
    })?;
    let batch_resp = match await_with_cancel(
        remaining,
        cancellation,
        client
            .post(batch_url)
            .bearer_auth(&options.api_key)
            .header(reqwest::header::ACCEPT, "*/*")
            .json(&payload)
            .send(),
    )
    .await
    {
        WaitOutcome::Cancelled => {
            return Err(AppErrorDto::new(
                "knowledge.document.cancelled",
                "文档处理已取消",
            ));
        }
        WaitOutcome::TimedOut => {
            return Err(AppErrorDto::new(
                "parser_engine.mineru_batch_timeout",
                "申请 MinerU 批量上传地址超时",
            ));
        }
        WaitOutcome::Ready(Err(_)) => {
            return Err(AppErrorDto::new(
                "parser_engine.mineru_api_unreachable",
                "无法连接 MinerU API 申请批量上传地址",
            ));
        }
        WaitOutcome::Ready(Ok(response)) => response,
    };
    let batch_status = batch_resp.status();
    let batch_body =
        read_response_bounded(batch_resp, MAX_JSON_RESPONSE_BYTES, "MinerU 批量上传响应").await?;
    let batch_json: Value = serde_json::from_slice(&batch_body)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| {
            AppErrorDto::new(
                "parser_engine.mineru_api_invalid_response",
                "MinerU 批量上传响应格式无效",
            )
        })?;
    let batch_trace_id = mineru_trace_id_string(&batch_json);
    if let Some(code) = mineru_code_string(&batch_json) {
        if code != "0" {
            let msg = mineru_msg_string(&batch_json);
            let (error_code, error_message) = describe_mineru_v4_error(&code, msg.as_deref());
            return Err(AppErrorDto::new(error_code, error_message));
        }
    } else if matches!(batch_status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_api_authentication_failed",
            "MinerU API 拒绝了当前 API Token",
        ));
    } else if !batch_status.is_success() {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_sample_batch_failed",
            format!(
                "申请 MinerU 批量上传地址失败（HTTP {}）",
                batch_status.as_u16()
            ),
        ));
    }

    let batch_id = batch_json
        .pointer("/data/batch_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            AppErrorDto::new(
                "parser_engine.mineru_api_invalid_response",
                "MinerU 响应缺少 batch_id",
            )
        })?;
    let file_urls = batch_json
        .pointer("/data/file_urls")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppErrorDto::new(
                "parser_engine.mineru_api_invalid_response",
                "MinerU 响应缺少 file_urls",
            )
        })?;
    if file_urls.len() < files.len() {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_api_invalid_response",
            "MinerU 返回的上传链接数量少于待上传文件数量",
        ));
    }

    // Step 2: Upload each file via PUT without Content-Type or Authorization headers.
    let mut outcomes: std::collections::HashMap<String, MinerUBatchFileOutcome> =
        std::collections::HashMap::with_capacity(files.len());
    let mut pending_ids: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(files.len());
    for (file, url_value) in files.into_iter().zip(file_urls.iter()) {
        let Some(raw_url) = url_value
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            outcomes.insert(
                file.data_id.clone(),
                MinerUBatchFileOutcome {
                    data_id: file.data_id,
                    batch_id: batch_id.clone(),
                    markdown: None,
                    error: Some(AppErrorDto::new(
                        "parser_engine.mineru_api_invalid_response",
                        "MinerU 未返回有效的文件上传地址",
                    )),
                    trace_id: batch_trace_id.clone(),
                },
            );
            continue;
        };
        let upload_url = match validate_mineru_transfer_url(raw_url) {
            Ok(url) => url,
            Err(error) => {
                outcomes.insert(
                    file.data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id: file.data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(error),
                        trace_id: batch_trace_id.clone(),
                    },
                );
                continue;
            }
        };
        let remaining = match remaining_duration(deadline) {
            Some(duration) => duration,
            None => {
                outcomes.insert(
                    file.data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id: file.data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_batch_timeout",
                            "上传文件到 MinerU 超时",
                        )),
                        trace_id: batch_trace_id.clone(),
                    },
                );
                continue;
            }
        };
        let upload_resp =
            await_with_cancel(remaining, cancellation, client.put(upload_url).body(file.bytes).send())
                .await;
        match upload_resp {
            WaitOutcome::Cancelled => {
                return Err(AppErrorDto::new(
                    "knowledge.document.cancelled",
                    "文档处理已取消",
                ));
            }
            WaitOutcome::TimedOut => {
                outcomes.insert(
                    file.data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id: file.data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_batch_timeout",
                            "上传文件到 MinerU 对象存储超时",
                        )),
                        trace_id: batch_trace_id.clone(),
                    },
                );
            }
            WaitOutcome::Ready(Err(_)) => {
                outcomes.insert(
                    file.data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id: file.data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_sample_upload_failed",
                            "上传文件到 MinerU 对象存储失败",
                        )),
                        trace_id: batch_trace_id.clone(),
                    },
                );
            }
            WaitOutcome::Ready(Ok(response)) if !response.status().is_success() => {
                outcomes.insert(
                    file.data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id: file.data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_sample_upload_failed",
                            format!(
                                "MinerU 对象存储拒绝上传（HTTP {}）",
                                response.status().as_u16()
                            ),
                        )),
                        trace_id: batch_trace_id.clone(),
                    },
                );
            }
            WaitOutcome::Ready(Ok(_)) => {
                pending_ids.insert(file.data_id);
            }
        }
    }

    // Step 3: Poll GET /api/v4/extract-results/batch/{batch_id} until every uploaded file completes.
    let poll_url = format!(
        "{}/api/v4/extract-results/batch/{batch_id}",
        options.api_base_url
    );
    let mut ready_downloads: Vec<(String, reqwest::Url, Option<String>)> = Vec::new();
    while !pending_ids.is_empty() {
        let remaining = match remaining_duration(deadline) {
            Some(duration) => duration,
            None => {
                for data_id in pending_ids.drain() {
                    outcomes.insert(
                        data_id.clone(),
                        MinerUBatchFileOutcome {
                            data_id,
                            batch_id: batch_id.clone(),
                            markdown: None,
                            error: Some(AppErrorDto::new(
                                "parser_engine.mineru_batch_timeout",
                                "等待 MinerU 批量解析结果超时",
                            )),
                            trace_id: batch_trace_id.clone(),
                        },
                    );
                }
                break;
            }
        };
        let poll_resp = match await_with_cancel(
            remaining,
            cancellation,
            client
                .get(&poll_url)
                .bearer_auth(&options.api_key)
                .header(reqwest::header::ACCEPT, "*/*")
                .send(),
        )
        .await
        {
            WaitOutcome::Cancelled => {
                return Err(AppErrorDto::new(
                    "knowledge.document.cancelled",
                    "文档处理已取消",
                ));
            }
            WaitOutcome::TimedOut => {
                for data_id in pending_ids.drain() {
                    outcomes.insert(
                        data_id.clone(),
                        MinerUBatchFileOutcome {
                            data_id,
                            batch_id: batch_id.clone(),
                            markdown: None,
                            error: Some(AppErrorDto::new(
                                "parser_engine.mineru_batch_timeout",
                                "轮询 MinerU 批量解析结果超时",
                            )),
                            trace_id: batch_trace_id.clone(),
                        },
                    );
                }
                break;
            }
            WaitOutcome::Ready(Err(_)) => {
                return Err(AppErrorDto::new(
                    "parser_engine.mineru_api_unreachable",
                    "轮询 MinerU 批量解析结果时网络中断",
                ));
            }
            WaitOutcome::Ready(Ok(response)) => response,
        };
        let poll_status = poll_resp.status();
        let poll_body =
            read_response_bounded(poll_resp, MAX_JSON_RESPONSE_BYTES, "MinerU 批量结果响应")
                .await?;
        let poll_json: Option<Value> = serde_json::from_slice(&poll_body)
            .ok()
            .filter(Value::is_object);
        let trace_id = poll_json
            .as_ref()
            .and_then(mineru_trace_id_string)
            .or_else(|| batch_trace_id.clone());
        if let Some(code) = poll_json.as_ref().and_then(mineru_code_string) {
            if code != "0" {
                let msg = poll_json.as_ref().and_then(mineru_msg_string);
                let (error_code, error_message) = describe_mineru_v4_error(&code, msg.as_deref());
                return Err(AppErrorDto::new(error_code, error_message));
            }
        } else if !poll_status.is_success() {
            return Err(AppErrorDto::new(
                "parser_engine.mineru_sample_poll_failed",
                format!(
                    "查询 MinerU 批量结果失败（HTTP {}）",
                    poll_status.as_u16()
                ),
            ));
        }

        if let Some(items) = poll_json
            .as_ref()
            .and_then(|json| json.pointer("/data/extract_result"))
            .and_then(Value::as_array)
        {
            for item in items {
                let Some(data_id) = item
                    .get("data_id")
                    .and_then(Value::as_str)
                    .filter(|id| pending_ids.contains(*id))
                    .map(ToOwned::to_owned)
                    .or_else(|| {
                        (items.len() == 1 && pending_ids.len() == 1)
                            .then(|| pending_ids.iter().next().cloned())
                            .flatten()
                    })
                else {
                    continue;
                };
                let state = item
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match state {
                    "done" => {
                        pending_ids.remove(&data_id);
                        let zip_url = item
                            .get("full_zip_url")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty());
                        match zip_url.map(validate_mineru_transfer_url) {
                            Some(Ok(url)) => ready_downloads.push((data_id, url, trace_id.clone())),
                            _ => {
                                outcomes.insert(
                                    data_id.clone(),
                                    MinerUBatchFileOutcome {
                                        data_id,
                                        batch_id: batch_id.clone(),
                                        markdown: None,
                                        error: Some(AppErrorDto::new(
                                            "parser_engine.mineru_api_invalid_response",
                                            "MinerU 解析已完成，但未返回有效的 full_zip_url",
                                        )),
                                        trace_id: trace_id.clone(),
                                    },
                                );
                            }
                        }
                    }
                    "failed" => {
                        pending_ids.remove(&data_id);
                        let err_msg = item
                            .get("err_msg")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .unwrap_or("MinerU 云端解析任务失败");
                        outcomes.insert(
                            data_id.clone(),
                            MinerUBatchFileOutcome {
                                data_id,
                                batch_id: batch_id.clone(),
                                markdown: None,
                                error: Some(AppErrorDto::new(
                                    "parser_engine.mineru_sample_parse_failed",
                                    err_msg.chars().take(500).collect::<String>(),
                                )),
                                trace_id: trace_id.clone(),
                            },
                        );
                    }
                    _ => {}
                }
            }
        }
        if pending_ids.is_empty() {
            break;
        }
        let Some(sleep_for) = remaining_duration(deadline) else {
            continue;
        };
        tokio::select! {
            _ = cancellation.cancelled() => {
                return Err(AppErrorDto::new("knowledge.document.cancelled", "文档处理已取消"));
            }
            _ = tokio::time::sleep(sleep_for.min(MINERU_V4_POLL_INTERVAL)) => {}
        }
    }

    // Step 4: Download each completed ZIP without Authorization header and extract full.md.
    for (data_id, zip_url, trace_id) in ready_downloads {
        let remaining = match remaining_duration(deadline) {
            Some(duration) => duration,
            None => {
                outcomes.insert(
                    data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_batch_timeout",
                            "下载 MinerU 解析结果压缩包超时",
                        )),
                        trace_id,
                    },
                );
                continue;
            }
        };
        let zip_resp = match await_with_cancel(remaining, cancellation, client.get(zip_url).send())
            .await
        {
            WaitOutcome::Cancelled => {
                return Err(AppErrorDto::new(
                    "knowledge.document.cancelled",
                    "文档处理已取消",
                ));
            }
            WaitOutcome::TimedOut => {
                outcomes.insert(
                    data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_batch_timeout",
                            "下载 MinerU 解析结果压缩包超时",
                        )),
                        trace_id,
                    },
                );
                continue;
            }
            WaitOutcome::Ready(Err(_)) => {
                outcomes.insert(
                    data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(AppErrorDto::new(
                            "parser_engine.mineru_sample_download_failed",
                            "下载 MinerU 解析结果压缩包失败",
                        )),
                        trace_id,
                    },
                );
                continue;
            }
            WaitOutcome::Ready(Ok(response)) => response,
        };
        if !zip_resp.status().is_success() {
            outcomes.insert(
                data_id.clone(),
                MinerUBatchFileOutcome {
                    data_id,
                    batch_id: batch_id.clone(),
                    markdown: None,
                    error: Some(AppErrorDto::new(
                        "parser_engine.mineru_sample_download_failed",
                        format!(
                            "MinerU 结果压缩包下载失败（HTTP {}）",
                            zip_resp.status().as_u16()
                        ),
                    )),
                    trace_id,
                },
            );
            continue;
        }
        let zip_bytes =
            match read_response_bounded(zip_resp, MAX_BATCH_ZIP_BYTES, "MinerU 解析结果压缩包")
                .await
            {
                Ok(bytes) => bytes,
                Err(error) => {
                    outcomes.insert(
                        data_id.clone(),
                        MinerUBatchFileOutcome {
                            data_id,
                            batch_id: batch_id.clone(),
                            markdown: None,
                            error: Some(error),
                            trace_id,
                        },
                    );
                    continue;
                }
            };
        let permit = blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("parser_engine.test_unavailable", "MinerU 解压暂不可用"))?;
        let max_md = options.max_markdown_bytes;
        let extracted = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            extract_mineru_markdown_from_zip(zip_bytes, max_md, None)
        })
        .await
        .map_err(|_| {
            AppErrorDto::new(
                "parser_engine.mineru_sample_extract_failed",
                "解压 MinerU 结果压缩包失败",
            )
        })?;
        match extracted {
            Ok(markdown) => {
                outcomes.insert(
                    data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id,
                        batch_id: batch_id.clone(),
                        markdown: Some(markdown),
                        error: None,
                        trace_id,
                    },
                );
            }
            Err(error) => {
                outcomes.insert(
                    data_id.clone(),
                    MinerUBatchFileOutcome {
                        data_id,
                        batch_id: batch_id.clone(),
                        markdown: None,
                        error: Some(error),
                        trace_id,
                    },
                );
            }
        }
    }

    Ok(outcomes.into_values().collect())
}
