use super::documents::{KnowledgeDocument, document_error};
use crate::{
    error::{AppResult, ResultExt},
    infrastructure::{parser_engine_repository::ParserEngineRepository, process_job::ProcessJob},
    modules::parser_engines::domain::{MinerUInvocationMode, ParserEngineKind},
};
use std::{path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore};
use tokio_util::sync::CancellationToken;
const MAX_PARSED_BYTES: u64 = 4 * 1024 * 1024;

pub async fn parse_document(
    repo: &ParserEngineRepository,
    app_data: &Path,
    document: &KnowledgeDocument,
    bytes: &[u8],
    cancellation: &CancellationToken,
    slots: Arc<Semaphore>,
) -> AppResult<String> {
    let _io_permit = slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| document_error("shutdown", "应用正在退出"))?;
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
    if miner && config.miner_u.config.mode != MinerUInvocationMode::Local {
        return Err(document_error(
            "mineru_api_unsupported",
            "文档处理目前需要 MinerU 本地模式，请在解析引擎设置中调整",
        ));
    }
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
    let extension = document.name.rsplit('.').next().unwrap_or("bin");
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
