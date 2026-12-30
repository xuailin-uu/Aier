use super::{AgentToolCall, successful_browser};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Write {
    step: usize,
    method: String,
    status: u16,
    observed_at: usize,
}

#[derive(Deserialize)]
struct Readback {
    write: usize,
    change: usize,
    navigation: usize,
    assertion: usize,
    status: u16,
}

#[derive(Deserialize)]
struct Observations {
    writes: Vec<Write>,
    changed: HashSet<usize>,
    readbacks: Vec<Readback>,
    restarts: Vec<usize>,
}

impl Observations {
    fn persisted(&self, steps: &[Value], require_restart: bool) -> bool {
        // A conflict can itself be an expected outcome, but only a successful
        // mutation can start a chain. A later successful write resets the proof.
        let Some(write) = self
            .writes
            .iter()
            .filter(|w| (200..300).contains(&w.status))
            .max_by_key(|w| w.step)
        else {
            return false;
        };
        if !matches!(write.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE")
            || write.observed_at < write.step
            || !(1..=steps.len()).contains(&write.step)
            || !matches!(
                steps[write.step - 1]["action"].as_str(),
                Some("click" | "press" | "check" | "uncheck" | "select" | "fill")
            )
        {
            return false;
        }
        let reads = self
            .readbacks
            .iter()
            .filter(|r| r.write == write.step && (200..300).contains(&r.status))
            .map(|r| (r.navigation, r.assertion, r.change))
            .collect::<HashSet<_>>();
        let mut changed = HashSet::new();
        let mut refreshed = HashSet::new();
        let mut navigation = None;
        let mut restarted = false;
        for (i, step) in steps.iter().enumerate().skip(write.step) {
            let number = i + 1;
            match step["action"].as_str() {
                Some("reload" | "restart") => {
                    navigation = Some((number, step["action"] == "restart"));
                    restarted = false;
                }
                Some("expectText") if number >= write.observed_at => {
                    let (Some(selector), Some(value)) =
                        (step["selector"].as_str(), step["value"].as_str())
                    else {
                        return false;
                    };
                    if selector.trim().is_empty() || value.trim().is_empty() {
                        return false;
                    }
                    let marker = (selector, value);
                    match navigation {
                        None if self.changed.contains(&number) => {
                            changed.insert((marker, number));
                        }
                        Some((n, false)) => {
                            refreshed.extend(reads.iter().filter_map(|&(nav, a, idx)| {
                                (nav == n && a == number && changed.contains(&(marker, idx)))
                                    .then_some((marker, idx))
                            }));
                        }
                        Some((n, true))
                            if reads.iter().any(|&(nav, a, idx)| {
                                nav == n && a == number && refreshed.contains(&(marker, idx))
                            }) && self.restarts.contains(&n) =>
                        {
                            restarted = true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        !refreshed.is_empty() && (!require_restart || restarted)
    }
}

pub(in crate::modules::ai::team) fn verified(call: &AgentToolCall, require_restart: bool) -> bool {
    let Some((args, out)) = successful_browser(call) else {
        return false;
    };
    let (Some(command), Some(steps)) = (args["command"].as_str(), args["steps"].as_array()) else {
        return false;
    };
    !command.trim().is_empty()
        && out["commandSha256"] == format!("{:x}", Sha256::digest(command.as_bytes()))
        && out["projectBasis"]
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && out["staging"] == false
        && serde_json::from_value::<Observations>(out)
            .is_ok_and(|network| network.persisted(steps, require_restart))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::modules::ai::team::routing) struct Check {
    item: String,
    #[serde(default)]
    call_id: String,
    step: usize,
}

fn project_changed(call: &AgentToolCall) -> bool {
    if !super::modified(call) {
        return false;
    }
    if call
        .change_summary
        .as_ref()
        .is_some_and(|s| s.files != 0 || s.added != 0 || s.removed != 0 || s.uncounted != 0)
    {
        return true;
    }
    match call.name.as_str() {
        "write_file" | "edit_file" => {
            !serde_json::from_str::<Value>(&call.arguments).is_ok_and(|v| {
                v["file_path"].as_str().is_some_and(|p| {
                    (p.starts_with("/outputs/") || p.starts_with("/work/"))
                        && !p.contains('\\')
                        && !p.split('/').any(|s| s == "..")
                })
            })
        }
        "execute" | "run_script" => !call
            .change_summary
            .as_ref()
            .is_some_and(|s| s.image_count.is_some_and(|n| n > 0)),
        _ => true,
    }
}

struct Page<'a> {
    index: usize,
    id: &'a str,
    args: Value,
    out: Value,
}

fn same_service(a: &Value, b: &Value) -> bool {
    a["command"] == b["command"]
        && a["port"] == b["port"]
        && a["path"].as_str().unwrap_or("/") == b["path"].as_str().unwrap_or("/")
}

impl Page<'_> {
    fn action(&self, step: usize) -> Option<u64> {
        let n = step.checked_sub(1)?;
        if self.args["steps"][n]["action"] != "expectText"
            || !self.out["changed"].as_array()?.iter().any(|x| x == &step)
        {
            return None;
        }
        self.out["writes"]
            .as_array()?
            .iter()
            .filter_map(|w| {
                let k = w["step"].as_u64()?;
                (k > 0 && k < step as u64 && w["observedAt"].as_u64()? <= step as u64).then_some(k)
            })
            .max()
    }
    fn writes(&self) -> bool {
        self.out["writes"].as_array().is_some_and(|a| !a.is_empty())
    }
}

fn missing<'a>(
    pages: &[Page<'_>],
    anchor: &Page<'_>,
    items: &[&'a str],
    checks: &[Check],
) -> Vec<&'a str> {
    let mut used = HashSet::new();
    items
        .iter()
        .copied()
        .filter(|item| {
            !checks.iter().any(|c| {
                if c.item.trim() != *item {
                    return false;
                }
                let mut hits = pages
                    .iter()
                    .filter(|p| {
                        (c.call_id.is_empty() || p.id == c.call_id)
                            && same_service(&anchor.args, &p.args)
                    })
                    .filter_map(|p| p.action(c.step).map(|k| (p.id, k)));
                hits.next()
                    .is_some_and(|hit| hits.next().is_none() && used.insert(hit))
            })
        })
        .collect()
}

fn pages(calls: &[AgentToolCall]) -> super::AppResult<Vec<Page<'_>>> {
    let mut pages: Vec<Page<'_>> = Vec::new();
    let mut ids = HashSet::new();
    let mut prior_service = None;
    for (index, c) in calls.iter().enumerate() {
        if project_changed(c) || super::staged(c) || super::verify_action(c) {
            pages.clear();
        }
        if c.name != "web_preview" || !super::proved(c) || super::browser_check(c).is_none() {
            continue;
        }
        let Some((args, out)) = successful_browser(c) else {
            return Err(super::invalid("正式业务走查缺少完整浏览器回执或资源未回收"));
        };
        if out["staging"] != false
            || !out["projectBasis"]
                .as_str()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            pages.clear();
            continue;
        }
        if pages
            .last()
            .is_some_and(|p| p.out["projectBasis"] != out["projectBasis"])
        {
            prior_service = anchor(&pages).map(|p| p.args.clone()).or(prior_service);
            pages.clear();
        }
        let Some(cmd) = args["command"].as_str().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        super::require(
            ids.insert(&c.id)
                && args["port"]
                    .as_u64()
                    .is_some_and(|p| (1..=65535).contains(&p))
                && out["commandSha256"] == format!("{:x}", Sha256::digest(cmd.as_bytes())),
            "正式业务走查的调用编号、服务端口或启动摘要不匹配",
        )?;
        pages.push(Page {
            index,
            id: &c.id,
            args,
            out,
        });
    }
    super::require(
        prior_service.is_none_or(|prior| {
            pages
                .iter()
                .any(|p| p.writes() && same_service(&p.args, &prior))
        }),
        "正式业务走查的项目版本已变化，请重新验证原服务",
    )?;
    Ok(pages)
}

fn anchor<'a, 'b>(pages: &'a [Page<'b>]) -> Option<&'a Page<'b>> {
    let first = pages.iter().find(|p| p.writes())?;
    pages
        .iter()
        .rev()
        .find(|p| p.writes() && same_service(&first.args, &p.args))
}

pub(super) fn gap(
    job: &super::TeamJob,
    report: &super::Report,
    calls: &[AgentToolCall],
) -> super::AppResult<Option<super::retest::Gap>> {
    let pages = pages(calls)?;
    let page =
        anchor(&pages).ok_or_else(|| super::invalid("正式业务走查缺少最终版本上的实际服务检查"))?;
    let items = job
        .acceptance
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- [ ] "))
        .map(str::trim)
        .collect::<Vec<_>>();
    let missing = missing(&pages, page, &items, &report.checks);
    let restart = job.proof == "businessRestart";
    let persisted = verified(&calls[page.index], restart);
    for other in pages
        .iter()
        .filter(|p| p.writes() && !same_service(&p.args, &page.args))
    {
        if !pages
            .iter()
            .any(|p| p.index > other.index && p.writes() && same_service(&p.args, &other.args))
        {
            super::require(
                verified(&calls[other.index], false),
                "正式业务走查附加服务存在未核实的写入，请分别核对各服务的刷新读回",
            )?;
        }
    }
    if persisted && missing.is_empty() {
        return Ok(None);
    }
    let mut request = page.args.clone();
    request["projectBasis"] = page.out["projectBasis"].clone();
    request["missingChecks"] = serde_json::json!(missing);
    let detail = if persisted {
        "缺少可核实的逐项断言"
    } else if restart && verified(&calls[page.index], false) {
        "缺少同次重启后的同一实体状态读回"
    } else {
        "缺少同源成功写入、对应字段变化与刷新后同一实体的可见断言"
    };
    request["proofGap"] = Value::String(format!(
        "正式业务走查{detail}。待核对项：{}",
        missing.join("、")
    ));
    Ok(Some(super::retest::Gap {
        index: page.index,
        request,
    }))
}

pub(in crate::modules::ai::team::routing) fn fulfilled(
    gaps: &[super::retest::Gap],
    review: &super::TeamJob,
    basis: &str,
    restart: bool,
) -> bool {
    let Some(m) = review
        .attempts
        .last()
        .filter(|m| Some(&m.conversation_id) == review.run_ids.last())
    else {
        return false;
    };
    let Ok(report) = super::member_report(m) else {
        return false;
    };
    let Ok(pages) = pages(&m.tool_calls) else {
        return false;
    };
    let Some(page) = anchor(&pages) else {
        return false;
    };
    !basis.is_empty()
        && !gaps.is_empty()
        && pages
            .iter()
            .all(|p| p.out["reviewBasis"] == basis && same_service(&p.args, &page.args))
        && verified(&m.tool_calls[page.index], restart)
        && gaps.iter().all(|gap| {
            let req = &gap.request;
            same_service(&page.args, req)
                && req["missingChecks"].as_array().is_some_and(|items| {
                    let names = items.iter().filter_map(Value::as_str).collect::<Vec<_>>();
                    items.len() == names.len()
                        && missing(&pages, page, &names, &report.checks).is_empty()
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ai::agent::AgentToolStatus;
    use serde_json::json;

    fn sample() -> (Value, Value) {
        let command = "exec python3 app.py";
        let assert = json!({"action":"expectText","selector":".confirmed","value":"sample"});
        let args = json!({"action":"check","command":command,"port":8010,"steps":[
            {"action":"click","selector":"#promote"},assert,
            {"action":"reload"},assert,{"action":"restart"},assert
        ]});
        let hash = "a".repeat(64);
        let out = json!({
            "verified":true,"status":"passed","stepsCompleted":6,"browserVersion":"151",
            "scope":"isolated_project_copy","staging":false,"partial":false,
            "commandSha256":format!("{:x}", Sha256::digest(command.as_bytes())),
            "projectBasis":"1".repeat(64),"screenshotSha256":hash,
            "screenshot":format!("/work/browser-{hash}.png"),
            "metrics":{"oomKills":0,"remainingTasks":0,"portClosed":true},
            "writes":[{"step":1,"method":"POST","status":201,"observedAt":2}],
            "changed":[2],"restarts":[5],
            "readbacks":[{"write":1,"change":2,"navigation":3,"assertion":4,"status":200},{"write":1,"change":2,"navigation":5,"assertion":6,"status":200}]
        });
        (args, out)
    }

    fn call(args: &Value, out: &Value) -> AgentToolCall {
        let mut call = AgentToolCall::activity("web_preview", AgentToolStatus::Completed);
        call.id = "test-check".into();
        call.arguments = args.to_string();
        call.output = Some(out.to_string());
        call
    }

    #[test]
    fn reload_and_fresh_process_are_separate_proofs() {
        let (mut args, mut out) = sample();
        assert!(verified(&call(&args, &out), true));
        out["restarts"] = json!([]);
        assert!(!verified(&call(&args, &out), true));
        args["steps"].as_array_mut().unwrap().truncate(4);
        out["stepsCompleted"] = json!(4);
        out["readbacks"].as_array_mut().unwrap().truncate(1);
        assert!(verified(&call(&args, &out), false));
        assert!(!verified(&call(&args, &out), true));
    }

    #[test]
    fn a_fixture_screenshot_api_or_stale_copy_cannot_prove_a_business_action() {
        let (args, out) = sample();
        let mut api = call(&args, &out);
        api.name = "execute".into();
        assert!(!verified(&api, false));
        for (key, value) in [
            ("writes", json!([])),
            ("readbacks", json!([])),
            ("changed", json!([])),
            ("staging", json!(true)),
            ("partial", json!(true)),
            ("executed", json!(false)),
            ("reused", json!(true)),
            ("screenshot", Value::Null),
            ("projectBasis", Value::Null),
            ("stepsCompleted", json!(5)),
            ("verified", json!(false)),
        ] {
            let mut bad = out.clone();
            bad[key] = value;
            assert!(!verified(&call(&args, &bad), false), "{key}");
        }
        for command in [
            Value::Null,
            json!("python3 tools/check_frontend.py --serve"),
        ] {
            let mut fixture = args.clone();
            fixture["command"] = command;
            assert!(!verified(&call(&fixture, &out), false));
        }
    }

    #[test]
    fn the_write_must_precede_the_same_visible_and_read_back_value() {
        let (args, out) = sample();
        for (key, value) in [
            ("method", json!("GET")),
            ("status", json!(409)),
            ("observedAt", json!(4)),
            ("step", json!(0)),
            ("step", json!(2)),
        ] {
            let mut bad = out.clone();
            bad["writes"][0][key] = value;
            assert!(!verified(&call(&args, &bad), true), "{key}");
        }
        for index in [0, 1] {
            let mut failed = out.clone();
            failed["readbacks"][index]["status"] = json!(404);
            assert!(!verified(&call(&args, &failed), true));
            let mut wrong_order = out.clone();
            wrong_order["readbacks"][index]["navigation"] = json!(1);
            assert!(!verified(&call(&args, &wrong_order), true));
        }
        for (key, value) in [
            ("value", "other"),
            ("selector", ".waitlist"),
            ("action", "visible"),
        ] {
            let mut bad = args.clone();
            bad["steps"][5][key] = json!(value);
            assert!(!verified(&call(&bad, &out), true), "{key}");
        }
    }

    fn review(
        items: &str,
        checks: Value,
        calls: &[AgentToolCall],
    ) -> super::super::AppResult<Option<super::super::retest::Gap>> {
        let job = super::super::TeamJob {
            proof: "business".into(),
            acceptance: items.into(),
            ..Default::default()
        };
        let report=serde_json::from_value(json!({"jobId":"j","summary":"ok","completed":true,"blocker":"","evidence":[],"checks":checks})).unwrap();
        gap(&job, &report, calls)
    }

    #[test]
    fn business_groups_named_requests_by_service_and_final_snapshot() {
        let (args, out) = sample();
        let mut first = call(&args, &out);
        first.id = "first".into();
        let mut last = call(&args, &out);
        let items = "- [ ] 新增\n- [ ] 变更";
        let checks = json!([{"item":"新增","callId":"first","step":2},{"item":"变更","callId":"test-check","step":2}]);
        let run =
            |c: &AgentToolCall| review(items, checks.clone(), &[first.clone(), c.clone()]).unwrap();
        assert!(run(&last).is_none());
        assert!(
            review(items, checks.clone(), std::slice::from_ref(&first))
                .unwrap()
                .is_some()
        );
        for (k, v) in [("port", json!(8090)), ("path", json!("/other"))] {
            let mut other = args.clone();
            other[k] = v;
            assert!(run(&call(&other, &out)).is_some());
        }
        let mut changed = out.clone();
        changed["projectBasis"] = json!("b".repeat(64));
        assert!(run(&call(&args, &changed)).is_some());
        let mut wrong = checks.clone();
        wrong[1]["step"] = json!(4);
        assert!(
            review(items, wrong, &[first.clone(), last.clone()])
                .unwrap()
                .is_some()
        );
        last.id = "first".into();
        assert!(review(items, checks, &[first, last]).is_err());
    }

    #[test]
    fn one_request_cannot_cover_multiple_actions_or_an_unbound_reload() {
        let (mut args, mut out) = sample();
        for field in ["write", "change"] {
            let mut bad = out.clone();
            bad["readbacks"][0][field] = json!(3);
            assert!(!verified(&call(&args, &bad), false));
        }
        args["steps"][4] = args["steps"][1].clone();
        out["changed"] = json!([2, 5]);
        let checks = json!([{"item":"申请","step":2},{"item":"撤回","step":5}]);
        let gap = review("- [ ] 申请\n- [ ] 撤回", checks, &[call(&args, &out)])
            .unwrap()
            .unwrap();
        assert_eq!(gap.request["missingChecks"], json!(["撤回"]));
    }

    #[test]
    fn supplemental_read_does_not_erase_evidence_or_mask_later_mutations() {
        let (args, mut out) = sample();
        let mut first = call(&args, &out);
        first.id = "first".into();
        let run = |c: AgentToolCall| review("走查", json!([]), &[first.clone(), c]);
        out["readbacks"] = json!([]);
        assert!(run(call(&args, &out)).unwrap().is_some());
        out["writes"] = json!([]);
        assert!(run(call(&args, &out)).unwrap().is_none());
        out["projectBasis"] = json!("2".repeat(64));
        assert!(run(call(&args, &out)).is_err());
        let mut file = call(&args, &out);
        file.name = "edit_file".into();
        for path in ["/project/index.html", "/outputs/../project/a", "/work/x"] {
            file.arguments = json!({"file_path":path}).to_string();
            assert_eq!(run(file.clone()).is_ok(), path == "/work/x");
        }
    }
}
