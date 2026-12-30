use super::*;
use serde_json::Value;

pub(in crate::modules::ai::team::routing) struct Gap {
    pub index: usize,
    pub request: Value,
}

fn request(mut args: Value) -> Option<Value> {
    let map = args.as_object_mut()?;
    map.remove("timeoutMs");
    map.remove("recheckEnvironment");
    let steps = args["steps"].as_array()?;
    if steps.is_empty()
        || !args["port"]
            .as_u64()
            .is_some_and(|p| (1..=65535).contains(&p))
    {
        return None;
    }
    Some(args)
}

fn covers(failed: &Value, new: Value) -> bool {
    let Some(mut old) = request(failed.clone()) else {
        return false;
    };
    let Some(mut new_args) = request(new) else {
        return false;
    };
    let earlier = old["steps"].take();
    let later = new_args["steps"].take();
    old == new_args
        && earlier
            .as_array()
            .zip(later.as_array())
            .is_some_and(|(need, got)| got.windows(need.len()).any(|steps| steps == need))
}

fn successful(call: &AgentToolCall, failed: &Value) -> Option<Value> {
    let (args, out) = successful_browser(call)?;
    covers(failed, args).then_some(out)
}

fn bound_to_write(
    calls: &[AgentToolCall],
    failure: usize,
    retest: usize,
    publish: usize,
    out: &Value,
) -> bool {
    if publish <= retest || out["staging"] != true || !proved(&calls[publish]) {
        return false;
    }
    if calls[retest + 1..publish]
        .iter()
        .any(|c| modified(c) || staged(c) || c.name == "project_edit")
    {
        return false;
    }
    let Some(receipt) = calls[publish]
        .output
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return false;
    };
    let Some(files) = receipt["readback"].as_object().filter(|m| !m.is_empty()) else {
        return false;
    };
    match (receipt.get("projectBasis"), out.get("projectBasis")) {
        (Some(h), Some(page)) => {
            h == page
                && h.as_str()
                    .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        }
        // Historical receipts have no snapshot digest. Require an uninterrupted
        // series of known edits to the very files read back by the next call.
        (None, None) => {
            retest + 1 == publish
                && failure + 1 < retest
                && calls[failure + 1..retest].iter().all(|c| {
                    staged(c)
                        && matches!(c.name.as_str(), "edit_file" | "write_file")
                        && serde_json::from_str::<Value>(&c.arguments).is_ok_and(|v| {
                            v["file_path"]
                                .as_str()
                                .is_some_and(|p| files.contains_key(p))
                        })
                })
        }
        _ => false,
    }
}

pub(super) fn unresolved(
    calls: &[AgentToolCall],
    i: usize,
    edit: Option<usize>,
) -> AppResult<Option<Gap>> {
    let call = &calls[i];
    let bad = || {
        invalid(&format!(
            "第 {} 次网页检查结果无法确认，请核实实际执行和资源回收情况",
            i + 1
        ))
    };
    let (args, failed) = browser_check(call).ok_or_else(bad)?;
    let request = request(args).ok_or_else(bad)?;
    require(
        matches!(
            call.status,
            AgentToolStatus::Failed | AgentToolStatus::Completed
        ) && failed["status"] == "page_failed"
            && failed["verified"] == false
            && clean(&failed)
            && failed["stepsCompleted"]
                .as_u64()
                .is_some_and(|n| n < request["steps"].as_array().map_or(0, Vec::len) as u64),
        &format!("第 {} 次网页检查未通过，请核对失败原因后重新验证", i + 1),
    )?;
    for (pos, c) in calls
        .iter()
        .enumerate()
        .skip(i + 1)
        .rev()
        .filter(|(_, c)| c.name == "web_preview")
    {
        let Some(out) = successful(c, &request) else {
            continue;
        };
        if out["staging"] == true
            && edit.is_some_and(|end| bound_to_write(calls, i, pos, end, &out))
            || out["staging"] == false
                && edit.is_none_or(|end| pos > end)
                && !calls[pos + 1..].iter().any(modified)
        {
            return Ok(None);
        }
    }
    Ok(Some(Gap { index: i, request }))
}

pub(in crate::modules::ai::team::routing) fn fulfilled(
    gaps: &[Gap],
    review: &TeamJob,
    basis: &str,
) -> bool {
    let Some(m) = review
        .attempts
        .last()
        .filter(|m| Some(&m.conversation_id) == review.run_ids.last())
    else {
        return false;
    };
    !gaps.is_empty()
        && gaps.iter().all(|gap| {
            m.tool_calls.iter().any(|c| {
                successful(c, &gap.request)
                    .is_some_and(|out| out["staging"] == false && out["reviewBasis"] == basis)
            })
        })
}
