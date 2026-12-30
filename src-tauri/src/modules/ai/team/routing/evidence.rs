use super::*;
use serde_json::Value;

pub(super) mod business;
mod edits;
pub(super) mod retest;

#[derive(Deserialize)]
struct Edit {
    action: String,
    command: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Exit {
    #[serde(default)]
    reused: bool,
    exit_code: i32,
    storage_kind: Option<String>,
    status: Option<String>,
    error: Option<String>,
}

fn exit(call: &AgentToolCall) -> Option<Exit> {
    serde_json::from_str(call.output.as_deref()?).ok()
}

fn verify_action(call: &AgentToolCall) -> bool {
    call.name == "project_edit"
        && call.parent_call_id.is_none()
        && serde_json::from_str::<Edit>(&call.arguments).is_ok_and(|edit| {
            edit.action == "verify" && edit.command.is_some_and(|cmd| !cmd.trim().is_empty())
        })
}

pub(super) fn command(call: &AgentToolCall) -> bool {
    matches!(
        call.name.as_str(),
        "execute" | "run_script" | "mcp__task_bash" | "ssh_bash"
    ) || verify_action(call)
}

fn verified_files(output: &str) -> bool {
    #[derive(Deserialize)]
    struct Operation {
        operation: String,
        path: String,
    }
    #[derive(Deserialize)]
    struct Published {
        operations: Vec<Operation>,
        readback: HashMap<String, String>,
    }
    let Ok(mut committed) = serde_json::from_str::<Published>(output) else {
        return false;
    };
    if committed.operations.is_empty() {
        return false;
    }
    for op in committed.operations {
        if !op.path.starts_with("/project/") && !op.path.starts_with("/external/") {
            return false;
        }
        match op.operation.as_str() {
            "mkdir" | "rmdir" | "delete" => {}
            "modify" | "create" | "move" | "copy" | "replace" => {
                if !committed.readback.remove(&op.path).is_some_and(|digest| {
                    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                }) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    committed.readback.is_empty()
}

fn staged(call: &AgentToolCall) -> bool {
    call.parent_call_id.is_none()
        && call.status == AgentToolStatus::Completed
        && matches!(
            call.name.as_str(),
            "write_file" | "edit_file" | "execute" | "run_script"
        )
        && exit(call).is_some_and(|r| {
            !r.reused
                && r.exit_code == 0
                && r.error.is_none()
                && r.status.as_deref() == Some("staging")
        })
}

fn browser_check(call: &AgentToolCall) -> Option<(serde_json::Value, serde_json::Value)> {
    if call.name != "web_preview"
        || call.parent_call_id.is_some()
        || call.mcp_tool.is_some()
        || call.change_summary.is_some()
        || call.id.trim().is_empty()
    {
        return None;
    }
    let args: serde_json::Value = serde_json::from_str(&call.arguments).ok()?;
    if args["action"] != "check" {
        return None;
    }
    let result = serde_json::from_str(call.output.as_deref()?).ok()?;
    Some((args, result))
}

fn clean(out: &Value) -> bool {
    out["scope"] == "isolated_project_copy"
        && out["reused"] != true
        && out["executed"] != false
        && out["partial"] != true
        && out["metrics"]["remainingTasks"] == 0
        && out["metrics"]["portClosed"] == true
        && out["metrics"]["oomKills"] == 0
}

fn successful_browser(call: &AgentToolCall) -> Option<(Value, Value)> {
    let (args, out) = browser_check(call)?;
    let hash = out["screenshotSha256"].as_str()?;
    (proved(call)
        && clean(&out)
        && out["browserVersion"]
            .as_str()
            .is_some_and(|v| !v.trim().is_empty())
        && out["stepsCompleted"] == args["steps"].as_array()?.len()
        && hash.len() == 64
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && out["screenshot"] == format!("/work/browser-{hash}.png"))
    .then_some((args, out))
}

pub(super) fn browser_unavailable(call: &AgentToolCall) -> bool {
    matches!(
        call.status,
        AgentToolStatus::Failed | AgentToolStatus::Completed
    ) && browser_check(call)
        .is_some_and(|(_, out)| crate::modules::ai::sandbox::browser::environment_failure(&out))
}

pub(super) fn reviewed(job: &TeamJob, basis: &str) -> bool {
    let Some(message) = job
        .attempts
        .last()
        .filter(|m| job.run_ids.last() == Some(&m.conversation_id))
    else {
        return false;
    };
    let Ok(report) = member_report(message) else {
        return false;
    };
    report.coordination.is_none()
        && message
            .tool_calls
            .iter()
            .rev()
            .find(|c| c.name == "web_preview")
            .is_some_and(|call| {
                let Some((args, out)) = successful_browser(call) else {
                    return false;
                };
                (report.evidence.is_empty() || report.evidence.contains(&call.id))
                    && out["staging"] == false
                    && out["reviewBasis"] == basis
                    && args["steps"].as_array().is_some_and(|steps| {
                        steps
                            .iter()
                            .any(|s| matches!(s["action"].as_str(), Some("visible" | "expectText")))
                    })
            })
}

pub(super) fn proved(call: &AgentToolCall) -> bool {
    if call.status != AgentToolStatus::Completed
        || staged(call)
        || call.name == "background_task"
        || call.id.starts_with("activity:")
        || matches!(call.name.as_str(), "write_todos" | "ask_user_question")
    {
        return false;
    }
    if let Some((_, out)) = browser_check(call) {
        return out["verified"] == true && out["status"] == "passed" && out["reused"] != true;
    }
    if matches!(call.name.as_str(), "ls" | "glob")
        && call.output.as_deref().is_some_and(|text| {
            serde_json::from_str::<serde_json::Value>(text)
                .is_ok_and(|value| value["status"] == "reused_read")
        })
    {
        return false;
    }
    if !command(call) {
        return call.name != "project_edit" && (call.output.is_some() || call.output_ref.is_some());
    }
    let Some(result) = exit(call) else {
        return false;
    };
    if result.reused || result.exit_code != 0 || result.error.is_some() {
        return false;
    }
    match (call.name.as_str(), result.status.as_deref()) {
        ("project_edit", Some("written_and_verified")) => {
            call.output.as_deref().is_some_and(verified_files)
        }
        ("project_edit", _) => false,
        ("ssh_bash", status) => status == Some("completed"),
        (_, None | Some("completed" | "written_and_verified")) => true,
        _ => false,
    }
}

fn error_code(call: &AgentToolCall, code: &str) -> bool {
    let Some(text) = call.output.as_deref() else {
        return false;
    };
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        return value["error"] == code || value["code"] == code || value["error"]["code"] == code;
    }
    let text = text.trim();
    let message = text.strip_prefix("Subagent failed: ").unwrap_or(text);
    message
        .strip_prefix(code)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with([':', '：', '.', ' ', '\n']))
}

fn uncertain(call: &AgentToolCall) -> bool {
    error_code(call, "ai.agent_operation_uncertain")
        || error_code(call, "ai.task_writeback_incomplete")
        || exit(call)
            .is_some_and(|r| matches!(r.status.as_deref(), Some("executionUnknown" | "running")))
}

fn obsolete_probe(call: &AgentToolCall) -> bool {
    if call.status != AgentToolStatus::Failed || call.change_summary.is_some() || uncertain(call) {
        return false;
    }
    let args = || serde_json::from_str::<serde_json::Value>(&call.arguments).unwrap_or_default();
    match call.name.as_str() {
        "read_file" | "ls" | "glob" | "grep" => true,
        "task" => {
            error_code(call, "ai.agent_tool_arguments_invalid")
                && args()["subagent_type"] == "context-reader"
        }
        "project_git" => {
            error_code(call, "ai.agent_tool_busy") && args()["request"]["action"] == "status"
        }
        "execute" | "run_script" => {
            error_code(call, "ai.agent_busy")
                || exit(call).is_some_and(|r| {
                    !r.reused
                        && r.status.is_none()
                        && r.exit_code != 0
                        && (r.exit_code == 127 && r.error.is_none()
                            || matches!(r.storage_kind.as_deref(), Some("disk" | "tmpfs"))
                                && matches!(
                                    r.error.as_deref(),
                                    None | Some("ai.task_memory_exhausted")
                                ))
                })
        }
        "project_edit" => {
            verify_action(call)
                && (error_code(call, "ai.agent_busy")
                    || exit(call)
                        .is_some_and(|r| r.exit_code != 0 && !r.reused && r.error.is_none()))
        }
        _ => false,
    }
}

fn promoted(call: &AgentToolCall) -> Option<&str> {
    let kind = match call.name.as_str() {
        "execute" => "Command",
        "run_script" => "Script",
        _ => return None,
    };
    call.output.as_deref()?.strip_prefix(kind)?.strip_prefix(
        " is running in the background. Continue independent work and collect this handle with the task tool: ",
    )
}

enum Proof {
    None,
    Tool,
    Command,
}

fn collected(
    call: &AgentToolCall,
    pending: &mut HashMap<&str, &str>,
    before_edit: bool,
) -> AppResult<Proof> {
    let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap_or_default();
    let args = json(&call.arguments);
    let output = json(call.output.as_deref().unwrap_or_default());
    let Some(key) = args["handle"].as_str() else {
        return Ok(Proof::None);
    };
    let Some(source) = pending.get(key) else {
        return Ok(
            if call.status == AgentToolStatus::Completed
                && args["action"] == "collect"
                && output["state"] == "consumed"
                && output["handle"] == key
                && output["spec"]["kind"] != "hostCommand"
                && output["report"]["error"].is_null()
                && !output["payload"].is_null()
            {
                Proof::Tool
            } else {
                Proof::None
            },
        );
    };
    require(
        call.status == AgentToolStatus::Completed
            && call.parent_call_id.is_none()
            && output["handle"] == key
            && output["report"]["error"].is_null(),
        "后台命令缺少匹配的回执",
    )?;
    if args["action"] == "collect"
        && matches!(output["state"].as_str(), Some("accepted" | "received"))
    {
        return Ok(Proof::None);
    }
    require(
        output["spec"]["kind"] == "hostCommand" && output["spec"]["call"] == *source,
        "后台命令与原始调用不匹配",
    )?;
    let cancelled = before_edit
        && args["action"] == "cancel"
        && output["state"] == "cancelled"
        && call.change_summary.is_none()
        && output["payload"].is_null();
    let completed = args["action"] == "collect"
        && output["state"] == "consumed"
        && serde_json::from_value::<Exit>(output["payload"].clone()).is_ok_and(|r| {
            r.exit_code == 0
                && r.error.is_none()
                && !r.reused
                && matches!(r.status.as_deref(), None | Some("completed"))
        });
    require(cancelled || completed, "后台命令尚未通过验证")?;
    pending.remove(key);
    Ok(if completed {
        Proof::Command
    } else {
        Proof::None
    })
}

pub(super) fn publication(calls: &[AgentToolCall]) -> Option<usize> {
    calls.iter().rposition(|call| {
        (call.name == "project_edit" && call.parent_call_id.is_none()) || staged(call)
    })
}

pub(super) fn modified(call: &AgentToolCall) -> bool {
    call.change_summary.is_some() || matches!(call.name.as_str(), "edit_file" | "write_file")
}

pub(super) fn verify(
    job: &TeamJob,
    report: &Report,
    calls: &[AgentToolCall],
) -> AppResult<Vec<retest::Gap>> {
    let mut gaps = Vec::new();
    let ids = unique(&report.evidence)?;
    let mut found = HashSet::new();
    let mut pending = HashMap::new();
    let edit = publication(calls);
    if let Some(index) = edit {
        let last = &calls[index];
        require(
            verify_action(last) && proved(last),
            "项目仍有未验证的候选修改，请核对写回结果后再交付",
        )?;
        require(
            ids.is_empty() || ids.contains(last.id.as_str()),
            "请引用本次项目写回的验证回执",
        )?;
    }
    edits::check(calls, edit)?;
    let mut tool_ok = false;
    let mut command_ok = false;
    for (index, call) in calls.iter().enumerate() {
        let cited = ids.contains(call.id.as_str());
        if let Some(handle) = promoted(call) {
            require(
                !cited
                    && call.status == AgentToolStatus::Completed
                    && !call.id.is_empty()
                    && call.parent_call_id.is_none()
                    && call.change_summary.is_none()
                    && handle.len() == 64
                    && handle
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    && pending.insert(handle, call.id.as_str()).is_none(),
                "后台任务的启动不能作为完成证据",
            )?;
            continue;
        }
        let proof = if call.name == "background_task" {
            collected(call, &mut pending, edit.is_some_and(|pos| index < pos))?
        } else if !proved(call) {
            Proof::None
        } else if command(call) {
            Proof::Command
        } else {
            Proof::Tool
        };
        let ok = !matches!(proof, Proof::None);
        if cited && (!ok || !found.insert(call.id.as_str())) {
            return Err(invalid("回执引用了重复、未完成或失败的工具调用"));
        }
        if edit.is_some_and(|position| index > position) && modified(call) {
            return Err(invalid("项目验证后出现新修改，请验证最终版本"));
        }
        if edit.is_some()
            && !cited
            && browser_unavailable(call)
            && matches!(
                report.coordination,
                Some(super::super::cooperation::Request::VerifyPage { .. })
            )
        {
            continue;
        }
        if call.name == "web_preview"
            && !ok
            && (browser_check(call).is_some() || call.status != AgentToolStatus::Completed)
        {
            if let Some(gap) = retest::unresolved(calls, index, edit)? {
                gaps.push(gap);
            }
            continue;
        }
        let problem = call.status != AgentToolStatus::Completed
            || !ok && (command(call) || browser_check(call).is_some());
        if problem {
            let unknown = uncertain(call);
            let superseded = edit.is_some_and(|position| {
                index < position
                    && (obsolete_probe(call) || staged(call) || call.name == "edit_file")
            });
            if unknown
                || matches!(
                    call.status,
                    AgentToolStatus::Running | AgentToolStatus::Interrupted
                )
                || edit.is_some_and(|position| index > position)
                || ids.is_empty() && !superseded
            {
                return Err(invalid("有失败或未经核实的工具调用，请提供本次通过的证据"));
            }
        }
        if ok && (ids.is_empty() || cited) {
            tool_ok = true;
            command_ok |= matches!(proof, Proof::Command);
        }
    }
    require(pending.is_empty(), "仍有未收到终态回执的后台命令")?;
    require(found.len() == ids.len(), "回执引用了不存在的工具调用")?;
    let ok = match job.proof.as_str() {
        "business" | "businessRestart" => {
            if let Some(gap) = business::gap(job, report, calls)? {
                gaps.push(gap);
            }
            true
        }
        "command" => command_ok,
        "tool" => tool_ok,
        "text" => true,
        "markdown" => {
            require(
                super::super::files::document_title(&report.summary).is_some(),
                "文档缺少一级标题或完整正文，请重新交付 Markdown 文档",
            )?;
            true
        }
        _ => false,
    };
    require(ok, "缺少验收所需的成功工具回执或命令零退出码")?;
    Ok(gaps)
}
