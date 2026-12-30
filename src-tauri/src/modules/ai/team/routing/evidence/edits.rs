use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rejected {
    status: String,
    path: String,
    base_sha256: String,
    message: String,
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn target(call: &AgentToolCall) -> Option<Value> {
    let args: Value = serde_json::from_str(&call.arguments).ok()?;
    let file = args["file_path"].as_str()?.strip_prefix("/project/")?;
    crate::modules::ai::task_shell::validate_path(file).ok()?;
    Some(args)
}

fn same_candidate(call: &AgentToolCall) -> bool {
    call.name != "project_edit"
        || call.parent_call_id.is_some()
        || verify_action(call) && !proved(call)
}

fn replacement<'a>(args: &'a Value, text: &str) -> Option<(&'a str, &'a str)> {
    let old = args["old_string"].as_str()?;
    let new = args["new_string"].as_str()?;
    (!old.is_empty()
        && old != new
        && args.get("replace_all").is_none_or(|v| v == false)
        && args.get("replaceAll").is_none_or(|v| v == false)
        && text.contains(old))
    .then_some((old, new))
}

fn legacy(calls: &[AgentToolCall], failed: usize, path: &str, readback: &str) -> Option<bool> {
    let error =
        format!("Multiple occurrences found in '{path}'. Use replaceAll=true to replace all.");
    if calls[failed].output.as_deref() != Some(error.as_str()) {
        return None;
    }
    let first = calls[..failed].iter().rposition(|call| {
        call.name == "write_file"
            && staged(call)
            && target(call).is_some_and(|a| a["file_path"] == path)
    })?;
    let mut text = target(&calls[first])?["content"].as_str()?.to_owned();
    let mut repaired = false;
    for (i, call) in calls.iter().enumerate().skip(first + 1) {
        if !same_candidate(call) {
            return None;
        }
        if !matches!(call.name.as_str(), "edit_file" | "write_file") {
            continue;
        }
        let args = target(call)?;
        if args["file_path"] != path {
            continue;
        }
        let (old, new) = replacement(&args, &text)?;
        let multiple = text.match_indices(old).nth(1).is_some();
        if call.status == AgentToolStatus::Failed
            && call.output.as_deref() == Some(error.as_str())
            && multiple
        {
            continue;
        }
        if multiple || !staged(call) || call.name != "edit_file" {
            return None;
        }
        text = text.replacen(old, new, 1);
        repaired |= i > failed;
    }
    Some(repaired && format!("{:x}", Sha256::digest(text.as_bytes())) == readback)
}

fn matches_publication(calls: &[AgentToolCall], failed: usize, end: usize) -> Option<bool> {
    let call = &calls[failed];
    if failed >= end
        || call.status != AgentToolStatus::Failed
        || call.parent_call_id.is_some()
        || call.change_summary.is_some()
        || uncertain(call)
    {
        return None;
    }
    let args = target(call)?;
    let path = args["file_path"].as_str()?;
    let published: Value = serde_json::from_str(calls[end].output.as_deref()?).ok()?;
    let readback = published["readback"][path].as_str()?;
    let output = call.output.as_deref()?;
    let Ok(rejected) = serde_json::from_str::<Rejected>(output) else {
        return legacy(&calls[..end], failed, path, readback);
    };
    if rejected.status != "rejected_before_upload"
        || rejected.path != path
        || rejected.message.trim().is_empty()
        || !digest(&rejected.base_sha256)
    {
        return None;
    }
    let mut expected = rejected.base_sha256;
    let mut repaired = false;
    for next in &calls[failed + 1..end] {
        if !same_candidate(next) {
            return None;
        }
        if !matches!(next.name.as_str(), "edit_file" | "write_file")
            || target(next)?["file_path"] != path
        {
            continue;
        }
        if next.status == AgentToolStatus::Failed {
            let other: Rejected = serde_json::from_str(next.output.as_deref()?).ok()?;
            if other.base_sha256 != expected {
                return None;
            }
            continue;
        }
        if next.name != "edit_file" || !staged(next) {
            return None;
        }
        let stage: Value = serde_json::from_str(next.output.as_deref()?).ok()?;
        let proof = &stage["editProof"];
        let after = proof["sha256"].as_str()?;
        if stage["fileAction"] != "modify"
            || proof["path"] != path
            || proof["baseSha256"] != expected
            || !digest(after)
            || after == expected
        {
            return None;
        }
        expected = after.to_owned();
        repaired = true;
    }
    Some(repaired && expected == readback)
}

pub(super) fn check(calls: &[AgentToolCall], publication: Option<usize>) -> AppResult<()> {
    if !calls
        .iter()
        .any(|c| c.name == "edit_file" && c.status != AgentToolStatus::Completed)
    {
        return Ok(());
    }
    let mut unique = HashSet::new();
    for (i, call) in calls.iter().enumerate() {
        if call.parent_call_id.is_some() && call.name != "edit_file" {
            continue;
        }
        if !call.id.is_empty() && !unique.insert(&call.id) {
            return Err(invalid("工具调用编号重复，无法核验本次写回"));
        }
        if call.name == "edit_file"
            && call.status != AgentToolStatus::Completed
            && publication.and_then(|pos| matches_publication(calls, i, pos)) != Some(true)
        {
            return Err(invalid(&format!(
                "第 {} 次工具调用的编辑未能核实。请核对同一文件的修改和最终写回回执。",
                i + 1
            )));
        }
    }
    Ok(())
}
