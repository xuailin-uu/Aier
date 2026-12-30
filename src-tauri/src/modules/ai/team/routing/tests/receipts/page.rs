use super::*;

fn published() -> TeamTurn {
    let mut turn = sample();
    turn.text = "帮我做好借还管理页面，试试登记和退款按钮".into();
    turn.mentions.clear();
    turn.task_id = Some("task".into());
    turn.project_id = Some("project".into());
    turn.status = "running".into();
    turn.mode = "dispatch".into();
    let mut author = staged("command", &["publish"]);
    author.member_id = "a".into();
    author.run_ids = vec!["run".into()];
    let message = &mut author.attempts[0];
    message.content =
        json!({"jobId":"check","summary":"已写回。库内模拟联调通过，未测真实浏览器。",
        "completed":true,"blocker":"","evidence":["publish"],"coordination":{
            "kind":"verifyPage","memberId":"b","check":"进入首页登记一笔借用，刷新后应出现记录。"
        }})
        .to_string();
    turn.jobs = vec![
        author,
        TeamJob {
            id: "guide".into(),
            member_id: "lead".into(),
            status: "queued".into(),
            depends_on: vec!["check".into()],
            ..Default::default()
        },
    ];
    turn
}

fn coordinate(turn: &mut TeamTurn) {
    finish(&mut turn.jobs[0]);
    handle_coordination(turn, 0);
}

fn diagnostic(status: &str) -> AgentToolCall {
    let mut call = AgentToolCall::activity("web_preview", AgentToolStatus::Failed);
    call.id = "probe".into();
    call.arguments = json!({"action":"check","port":8043}).to_string();
    call.output = Some(json!({"status":status,"verified":false}).to_string());
    call
}

#[test]
fn only_one_version_bound_check_and_no_reentry_for_the_writer() {
    let mut turn = published();
    coordinate(&mut turn);
    assert_eq!(turn.jobs[0].status, "done", "{}", turn.jobs[0].report);
    assert_eq!(turn.jobs[1].status, "queued");
    assert_eq!(turn.jobs.len(), 3);
    let job = &turn.jobs[2];
    assert!(job.goal.contains("刷新后应出现记录"));
    assert_eq!(job.status, "queued");
    assert_eq!(job.member_id, "b");
    assert_eq!(job.depends_on, vec!["check"]);
    let review = turn.page_review(job).unwrap().unwrap();
    assert_eq!(review.files["/project/index.js"], "f".repeat(64));
    let version = turn.plan_revision;
    let history = turn.jobs[0].attempts.clone();
    let mut turn: TeamTurn = serde_json::from_str(&serde_json::to_string(&turn).unwrap()).unwrap();
    assert!(turn.jobs[0].attempts.is_empty());
    assert!(turn.page_review(&turn.jobs[2]).is_err());
    turn.jobs[0].attempts = history;
    recover_member(&mut turn, 0, true);
    assert_eq!(turn.plan_revision, version);
    assert_eq!(turn.jobs.len(), 3);
    assert_eq!(turn.exchanges.len(), 1);
    assert_eq!(turn.jobs[0].run_ids, vec!["run"]);
    assert_eq!(turn.jobs[0].status, "done");
    assert!(turn.jobs[0].depends_on.is_empty());
    assert_eq!(
        turn.page_review(&turn.jobs[2]).unwrap().unwrap().basis,
        review.basis
    );
    turn.jobs[0].run_ids.push("superseded".into());
    assert!(turn.page_review(&turn.jobs[2]).is_err());
}

#[test]
fn no_authorized_checker_or_missing_browser_keeps_a_specific_unmet_gate() {
    for scenario in ["unavailable", "excluded", "selected", "read-only"] {
        let mut turn = published();
        match scenario {
            "unavailable" => turn.jobs[0].attempts[0]
                .tool_calls
                .push(diagnostic("environment_unavailable")),
            "excluded" => turn.excluded_ids = vec!["lead".into(), "b".into()],
            "selected" => turn.mode = "selected".into(),
            _ => turn
                .roster
                .iter_mut()
                .filter(|m| m.id != "a")
                .for_each(|m| m.read_only = true),
        }
        coordinate(&mut turn);
        assert_eq!(
            turn.jobs[0].status, "done",
            "{scenario} {}",
            turn.jobs[0].report
        );
        assert_eq!(turn.jobs[1].status, "queued");
        assert_eq!(turn.jobs.len(), 3);
        assert_eq!(turn.jobs[2].status, "blocked");
        assert!(turn.jobs[2].report.contains("真实浏览器未测"));
        assert!(turn.jobs[2].run_ids.is_empty());
        assert!(turn.jobs.iter().all(|j| j.question.is_none()));
    }
}

#[test]
fn failed_site_uncertain_write_and_real_decisions_cannot_be_turned_into_handoffs() {
    for kind in [
        "page_failed",
        "browser_failed",
        "service_failed",
        "timed_out",
        "result_failed",
        "unknown",
        "approval",
        "write",
        "no-check",
    ] {
        let mut turn = published();
        let message = &mut turn.jobs[0].attempts[0];
        match kind {
            "approval" => message.tool_calls.push(AgentToolCall::activity(
                "ask_user_question",
                AgentToolStatus::Running,
            )),
            "write" => message.tool_calls[3].status = AgentToolStatus::Interrupted,
            "no-check" => {
                message.content = message
                    .content
                    .replace("进入首页登记一笔借用，刷新后应出现记录。", " ")
            }
            _ => message.tool_calls.push(diagnostic(kind)),
        }
        coordinate(&mut turn);
        assert_eq!(turn.jobs[0].status, "failed", "{kind}");
        assert_eq!(turn.jobs.len(), 2);
        assert!(turn.exchanges.is_empty());
    }
}

#[test]
fn reviewer_must_submit_the_matching_browser_result_and_an_assertion() {
    for kind in [
        "ok",
        "mock",
        "reused",
        "stale",
        "candidate",
        "missing-browser",
        "no-assertion",
        "no-shot",
        "still-running",
        "wrong-id",
        "other-tool",
    ] {
        let mut turn = published();
        coordinate(&mut turn);
        let mut msg = receipt(0);
        msg.conversation_id = "review".into();
        let mut call = diagnostic("passed");
        call.status = AgentToolStatus::Completed;
        call.arguments =
            json!({"action":"check","port":8043,"steps":[{"action":"visible","selector":"h1"}]})
                .to_string();
        let hash = "a".repeat(64);
        let mut out = json!({"status":"passed","verified":true,"stepsCompleted":1,
            "scope":"isolated_project_copy","staging":false,"browserVersion":"151","reviewBasis":turn.exchanges[0].basis,"screenshotSha256":hash,
            "screenshot":format!("/work/browser-{hash}.png"), "metrics":{"portClosed":true,"remainingTasks":0,"oomKills":0}});
        match kind {
            "mock" => out["verified"] = json!(false),
            "reused" => out["reused"] = json!(true),
            "stale" => out["reviewBasis"] = json!("old"),
            "candidate" => out["staging"] = json!(true),
            "missing-browser" => out["browserVersion"] = json!(""),
            "no-assertion" => call.arguments = call.arguments.replace("visible", "click"),
            "no-shot" => out["screenshot"] = Value::Null,
            "still-running" => out["metrics"]["remainingTasks"] = json!(1),
            "other-tool" => call.name = "read_file".into(),
            _ => {}
        }
        call.output = Some(out.to_string());
        msg.tool_calls.push(call);
        let job = &mut turn.jobs[2];
        msg.content = json!({"jobId":job.id,"summary":"页面正常","completed":true,"blocker":"",
            "evidence":[if kind=="wrong-id" {"real-call"} else {"probe"}]})
        .to_string();
        job.attempts.push(msg);
        job.run_ids.push("review".into());
        finish(job);
        handle_coordination(&mut turn, 2);
        assert_eq!(
            turn.jobs[2].status,
            if kind == "ok" { "done" } else { "failed" },
            "{kind} {}",
            turn.jobs[2].report
        );
        assert_eq!(turn.jobs.len(), 3);
    }
}

#[test]
fn reopening_after_the_model_finishes_cannot_drop_the_gate_or_accept_a_simulation() {
    let mut turn = published();
    recover_member(&mut turn, 0, true);
    assert_eq!(turn.jobs.len(), 3);
    let mut simulated = receipt(0);
    simulated.content=json!({"jobId":turn.jobs[2].id,"summary":"模拟完成","completed":true,"blocker":"","evidence":["real-call"]}).to_string();
    simulated.conversation_id = "browser".into();
    turn.jobs[2].attempts.push(simulated);
    turn.jobs[2].run_ids.push("browser".into());
    recover_member(&mut turn, 2, true);
    assert_eq!(turn.jobs[2].status, "failed");
    assert!(turn.jobs[2].report.contains("缺少交接版本"));
    assert!(turn.jobs[2].reply.is_empty());
    assert_eq!(turn.jobs[0].status, "done");
    let mut obsolete = published();
    recover_member(&mut obsolete, 0, false);
    assert_eq!(obsolete.jobs.len(), 2);
    assert!(obsolete.exchanges.is_empty());
    assert_eq!(obsolete.jobs[0].status, "failed");
}
