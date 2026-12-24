use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ai_agent_repository::AgentJournal,
    modules::terminal_connections::{
        RemoteProjectBinding, RemoteProjectCommand, TerminalConnectionService,
    },
};

use super::{
    agent::AgentEvent,
    agent_questions::{QuestionSession, approve_operation},
    chat::AgentCommandPermission,
};

fn invalid_arguments() -> AppErrorDto {
    AppErrorDto::new("ai.agent_tool_arguments_invalid", "SSH 命令参数无效")
}

fn operation_id(task: &str, call: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(task.as_bytes());
    digest.update([0]);
    digest.update(call.as_bytes());
    let mut id = [0; 16];
    id.copy_from_slice(&digest.finalize()[..16]);
    uuid::Builder::from_custom_bytes(id).into_uuid().to_string()
}

pub(super) async fn dispatch(
    service: &TerminalConnectionService,
    binding: &RemoteProjectBinding,
    store: &AgentJournal,
    call: &str,
    arguments: Value,
    permission: AgentCommandPermission,
    project_timeout_s: u32,
    cancellation: &CancellationToken,
    on_event: &mut (impl FnMut(AgentEvent) -> AppResult<()> + Send),
) -> AppResult<Value> {
    store.verify_owner(true).await?;
    let mut payload = arguments.clone();
    let operation = payload["operation"]
        .as_str()
        .ok_or_else(invalid_arguments)?;
    let run = operation == "run";
    if run {
        let payload = payload.as_object_mut().ok_or_else(invalid_arguments)?;
        if payload.contains_key("operationId") {
            return Err(invalid_arguments());
        }
        payload.insert("operationId".into(), json!(operation_id(&store.task, call)));
    }
    let mut request: RemoteProjectCommand =
        serde_json::from_value(payload).map_err(|_| invalid_arguments())?;
    if let RemoteProjectCommand::Run { timeout_ms, .. } = &mut request {
        let effective = super::sandbox::command_timeout(
            timeout_ms.map(u64::from),
            u64::from(project_timeout_s) * 1000,
        )?;
        *timeout_ms = Some(effective as u32);
    }
    if let RemoteProjectCommand::Status { operation_id } = request {
        return query_status(service, binding, store, &operation_id, cancellation).await;
    }

    let key = json!({
        "assetId": binding.asset_id, "host": binding.host, "port": binding.port,
        "username": binding.username, "directory": binding.directory, "request": arguments,
    });
    if let Some((prior, failed)) = store.begin_ssh_operation(call, &key).await? {
        if failed {
            let (code, message): (String, String) =
                serde_json::from_str(&prior).map_err(|_| invalid_arguments())?;
            return Err(AppErrorDto::new(code, message));
        }
        let value: Value = serde_json::from_str(&prior).map_err(|_| invalid_arguments())?;
        if value["status"] == "running"
            && let Some(operation_id) = value["operationId"].as_str()
        {
            return query_status(service, binding, store, operation_id, cancellation).await;
        }
        return Ok(value);
    }
    let result = async {
        let RemoteProjectCommand::Run {
            command,
            directory,
            group,
            timeout_ms,
            background,
            ..
        } = &request
        else {
            return Err(invalid_arguments());
        };
        let details = format!(
            "服务器：{}@{}:{}\n项目范围：{}\n工作目录：{}\n组：{}\n超时：{}\n后台执行：{}\n\n{}",
            binding.username,
            binding.host,
            binding.port,
            binding.directory,
            directory.as_deref().unwrap_or(binding.directory.as_str()),
            group.as_deref().unwrap_or("远程账户主组"),
            timeout_ms.map_or_else(|| "服务默认".into(), |timeout| format!("{timeout} 毫秒")),
            if *background { "是" } else { "否" },
            command,
        );
        if !approve_operation(permission, cancellation, on_event, || {
            QuestionSession::ssh_command(details)
        })
        .await?
        {
            return Err(AppErrorDto::new(
                "ai.ssh_command_declined",
                "SSH 命令未获本次确认",
            ));
        }
        store.verify_owner(true).await?;
        receipt(
            service
                .run_remote_project(&store.thread, binding, request, cancellation.clone())
                .await?,
        )
    }
    .await;
    let (record, failed) = match &result {
        Ok(value) => (value.to_string(), false),
        Err(error) => (json!([error.code, error.message]).to_string(), true),
    };
    store.finish_operation(call, &record, failed).await?;
    result
}

fn receipt(
    value: crate::modules::terminal_connections::RemoteProjectCommandResult,
) -> AppResult<Value> {
    let mut value = serde_json::to_value(value)
        .map_err(|_| AppErrorDto::new("ai.ssh_result_invalid", "无法读取 SSH 操作结果"))?;
    super::agent_trace::redact_credentials(&mut value, 0);
    Ok(value)
}

async fn query_status(
    service: &TerminalConnectionService,
    binding: &RemoteProjectBinding,
    store: &AgentJournal,
    operation_id: &str,
    cancellation: &CancellationToken,
) -> AppResult<Value> {
    let result = service
        .run_remote_project(
            &store.thread,
            binding,
            RemoteProjectCommand::Status {
                operation_id: operation_id.into(),
            },
            cancellation.clone(),
        )
        .await
        .and_then(receipt);
    match &result {
        Ok(value) if value["status"] != "running" => {
            store
                .resolve_ssh_operation(operation_id, &value.to_string(), false)
                .await?;
        }
        Err(error) if error.code != "ssh.remote_operation_unknown" => {
            let output = json!([error.code, error.message]).to_string();
            store
                .resolve_ssh_operation(operation_id, &output, true)
                .await?;
        }
        _ => {}
    }
    result
}
