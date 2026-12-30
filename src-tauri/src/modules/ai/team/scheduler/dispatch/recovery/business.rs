use super::*;
use sha2::{Digest, Sha256};

fn shuttle() -> TeamState {
    let (mut state, _) = setup();
    state.rooms[0].project_id = Some(uuid::Uuid::new_v4().to_string());
    let id = post(&mut state, "交付本地应用、网页走查和重启验证");
    let member = &state.rooms[0].member_ids;
    let jobs = [
        ("text", vec![]),
        ("command", vec![1]),
        ("command", vec![1,2]),
        ("command", vec![1]),
        ("command", vec![3,4]),
        ("command", vec![3]),
        ("business", vec![5]),
        ("businessRestart", vec![7]),
        ("command", vec![5,6]),
        ("text", vec![5,6,7,8,9]),
    ].into_iter().enumerate().map(|(i, (proof, deps))| {
        let id = format!("j{}",i+1);
        json!({"id":id,"goal":id,"memberId":member[if matches!(i, 5..=7) { 2 } else { i%3 }],"acceptance":"核对发车后名单",
               "proof":proof,"dependsOn":deps.into_iter().map(|n|format!("j{n}")).collect::<Vec<_>>()})
    }).collect::<Vec<_>>();
    let plan = json!({"mode":"dispatch","title":"接驳车","reason":"联调后走查","leaderId":member[0],"jobs":jobs});
    state.coordinate(&id, &plan.to_string()).unwrap();
    let t = state.turn_mut(&id).unwrap();
    t.status = "running".into();
    for (index, path) in [
        (0, ""),
        (1, "db.py"),
        (2, "server.py"),
        (3, "app.js"),
        (4, "server.py"),
        (5, "test.py"),
        (8, "README.md"),
    ] {
        let job = &mut t.jobs[index];
        job.run_ids.push(uuid::Uuid::new_v4().to_string());
        let mut calls = vec![];
        if !path.is_empty() {
            let path = format!("/project/{path}");
            let mut publish = AgentToolCall::activity("project_edit", AgentToolStatus::Completed);
            publish.id = format!("publish{index}");
            publish.arguments = json!({"action":"verify","command":"python3 test.py"}).to_string();
            publish.started_at_ms = Some(index as u64 * 100);
            publish.duration_ms = Some(10);
            publish.output = Some(
                json!({"status":"written_and_verified","exitCode":0,
                "operations":[{"operation":"modify","path":path}],
                "readback":{(path):index.to_string().repeat(64)}})
                .to_string(),
            );
            calls.push(publish);
        }
        record(job, reply(job, calls));
        routing::finish(job);
        assert_eq!(job.status, "done", "{}", job.report);
    }
    Ticket::reserve(t, WorkKind::Member(6), None).unwrap();
    state
}

fn walk(basis: Option<&str>, restart: bool, read: bool) -> AgentToolCall {
    let command = "python3 -B server.py --port 8765 --db .preview-j7/shuttle.sqlite3";
    let assert = json!({"action":"expectText","selector":"#status","value":"已发车"});
    let mut steps = vec![
        json!({"action":"click","selector":"#depart"}),
        assert.clone(),
        json!({"action":"reload"}),
        assert.clone(),
    ];
    let mut reads = vec![];
    if read {
        reads.push(json!({"navigation":3,"assertion":4,"status":200,"write":1,"change":2}));
    }
    if restart {
        steps.extend([json!({"action":"restart"}), assert]);
        reads.push(json!({"navigation":5,"assertion":6,"status":200,"write":1,"change":2}));
    }
    let mut call = browser(Some("new"));
    call.arguments =
        json!({"action":"check","command":command,"port":8765,"path":"/","steps":steps})
            .to_string();
    let mut out: Value = serde_json::from_str(call.output.as_deref().unwrap()).unwrap();
    out["reviewBasis"] = json!(basis);
    out["projectBasis"] = json!("c".repeat(64));
    out["commandSha256"] = json!(format!("{:x}", Sha256::digest(command.as_bytes())));
    out["stepsCompleted"] = json!(steps.len());
    out["writes"] = json!([{"step":1,"method":"POST","status":200,"observedAt":2}]);
    out["changed"] = json!([2]);
    out["readbacks"] = json!(reads);
    out["restarts"] = if restart { json!([5]) } else { json!([]) };
    call.output = Some(out.to_string());
    call
}

#[tokio::test]
async fn team_recheck_business_releases_j8_then_j10_once() {
    let (dir, chat, ai, _, _) = fixture("http://127.0.0.1:1/v1").await;
    let db = Persistence::for_test(
        &dir.path().join("business.sqlite"),
        Arc::new(TestDataProtector),
    )
    .await;
    let web = Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&db)).unwrap());
    let service = TeamService::new(
        &db,
        Arc::new(Semaphore::new(4)),
        TaskRegistry::default(),
        chat.clone(),
        ai,
        web,
    );
    let state = shuttle();
    let original = reply(&state.turns[0].jobs[6], vec![walk(None, false, false)]);
    service.live().await.unwrap().lock().await.data = state;
    let t = advance(&service, vec![(6, original.clone()), (6, original)], &[10]).await;
    assert_eq!(t.jobs[6].status, "waiting");
    assert_eq!(t.jobs[10].member_id, t.jobs[6].member_id);
    assert_eq!(t.exchanges.len(), 1);
    let ticket = Ticket {
        kind: WorkKind::Member(10),
        member: t.jobs[10].member_id.clone(),
        turn_id: t.id.clone(),
        run_id: t.jobs[10].run_ids[0].clone(),
        correction: None,
    };
    let (permit, input, _) = ticket
        .prepare(&service, &CancellationToken::new())
        .await
        .unwrap();
    drop(permit);
    assert!(input.read_only && !input.inspect_only && input.candidate_runs.is_empty());
    assert!(input.prompt.contains("核对发车后名单") && input.prompt.contains("proofGap"));
    assert!(input.prompt.contains("missingChecks") && input.prompt.contains("callId"));
    let review = input.page_review.unwrap();
    assert_eq!(review.files.len(), 3);
    assert_eq!(review.files["/project/server.py"], "4".repeat(64));
    assert_eq!(review.files["/project/db.py"], "1".repeat(64));
    assert_eq!(review.files["/project/app.js"], "3".repeat(64));
    let checked = reply(&t.jobs[10], vec![walk(Some(&review.basis), false, true)]);
    let t = advance(&service, vec![(10, checked.clone()), (10, checked)], &[7]).await;
    assert_eq!(t.jobs[6].status, "done");
    assert!(t.jobs[9].run_ids.is_empty());
    let restarted = reply(&t.jobs[7], vec![walk(None, true, true)]);
    let t = advance(&service, vec![(7, restarted)], &[9]).await;
    let t = advance(&service, vec![(9, reply(&t.jobs[9], vec![]))], &[]).await;
    assert_eq!(t.status, "done");
    assert_eq!(t.jobs.len(), 11);
    assert!(t.jobs.iter().all(|j| j.run_ids.len() == 1));
    service.shutdown();
    service.join().await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
}

fn check_finished(t: &mut TeamTurn, message: AiChatMessage) {
    record(&mut t.jobs[6], message);
    routing::recover_member(t, 6, true);
    t.request_page_recheck(6);
}

#[test]
fn team_recheck_business_requires_current_unambiguous_upstream_readbacks() {
    for case in [
        "absent",
        "unknown",
        "self-write",
        "overlap",
        "stale",
        "moved",
        "failed",
        "cancelled",
        "excluded",
    ] {
        let mut state = shuttle();
        let t = &mut state.turns[0];
        let mut message = reply(&t.jobs[6], vec![walk(None, false, false)]);
        match case {
            "self-write" => message
                .tool_calls
                .insert(0, t.jobs[4].attempts[0].tool_calls[0].clone()),
            "absent" => t.jobs[6].depends_on.clear(),
            "unknown" => t.jobs[4].attempts[0].tool_calls[0].status = AgentToolStatus::Interrupted,
            "overlap" => t.jobs[4].attempts[0].tool_calls[0].started_at_ms = Some(205),
            "stale" => t.jobs[4].run_ids.push("new".into()),
            "moved" => t.jobs[4].attempts[0].tool_calls[0].output = None,
            "failed" => t.jobs[2].status = "failed".into(),
            "cancelled" => t.status = "cancelling".into(),
            _ => t.excluded_ids.push(t.jobs[6].member_id.clone()),
        }
        check_finished(t, message);
        assert_eq!(t.jobs[6].status, "failed", "{case}");
        assert!(t.exchanges.is_empty(), "{case}");
        assert!(ready_jobs(t).is_empty(), "{case}");
    }
}

#[test]
fn team_recheck_business_limits_the_service_and_revalidates_the_plan_after_resume() {
    let mut state = shuttle();
    let t = &mut state.turns[0];
    let message = reply(&t.jobs[6], vec![walk(None, false, false)]);
    check_finished(t, message);
    assert!(t.can_resume_page_recheck(), "{}", t.jobs[6].report);
    let review = t.page_review(&t.jobs[10]).unwrap().unwrap();
    let mut args: Value = serde_json::from_str(&walk(None, true, true).arguments).unwrap();
    args.as_object_mut().unwrap().remove("action");
    args["operation"] = json!("check");
    assert!(review.check_request(&args).is_ok());
    for (field, value) in [
        ("command", json!("python3 other.py")),
        ("port", json!(9000)),
        ("path", json!("/admin")),
        ("steps", json!([])),
        ("operation", json!("open")),
    ] {
        let mut other = args.clone();
        other[field] = value;
        assert!(review.check_request(&other).is_err(), "{field}");
    }
    t.jobs[8].attempts[0].tool_calls[0].output = None;
    assert!(t.can_resume_page_recheck());
    let replaced = uuid::Uuid::new_v4().to_string();
    t.jobs[4].run_ids[0] = replaced.clone();
    t.jobs[4].attempts[0].conversation_id = replaced;
    assert!(!t.can_resume_page_recheck());
    assert!(t.page_review(&t.jobs[10]).is_err());
}

#[test]
fn team_recheck_business_restart_rejects_reload_only_and_never_requeues_itself() {
    let mut state = shuttle();
    let t = &mut state.turns[0];
    t.jobs[6].proof = "businessRestart".into();
    let message = reply(&t.jobs[6], vec![walk(None, false, true)]);
    check_finished(t, message);
    assert_eq!(ready_jobs(t), [10], "{}", t.jobs[6].report);
    assert!(t.jobs[10].acceptance.contains("restart"));
    Ticket::reserve(t, WorkKind::Member(10), None).unwrap();
    let checked = reply(
        &t.jobs[10],
        vec![walk(Some(&t.exchanges[0].basis), false, true)],
    );
    record(&mut t.jobs[10], checked);
    routing::recover_member(t, 10, true);
    t.settle_page_recheck(10);
    t.request_page_recheck(6);
    t.request_page_recheck(10);
    assert_eq!(t.jobs[6].status, "failed");
    assert_eq!(t.jobs[10].status, "failed");
    assert_eq!(t.exchanges.len(), 1);
    assert!(ready_jobs(t).is_empty());
    assert_eq!(t.jobs[7].status, "blocked");
    assert_eq!(t.jobs[9].status, "blocked");
}

#[test]
fn team_recheck_business_assigns_only_unproved_items_to_the_same_member() {
    for (item, expected) in [("已核对", "failed"), ("缺少的核对", "done")] {
        let mut state = shuttle();
        let t = &mut state.turns[0];
        t.jobs[6].acceptance = "逐项确认\n- [ ] 已核对\n- [ ] 缺少的核对".into();
        let checked = |job: &TeamJob, basis: Option<&str>, name: &str| {
            let mut page = walk(basis, false, true);
            if basis.is_some() {
                page.id = "follow-up".into();
                let mut args: Value = serde_json::from_str(&page.arguments).unwrap();
                for i in [1, 3] {
                    args["steps"][i]["selector"] = json!("#new-status");
                }
                page.arguments = args.to_string();
            }
            let call = page.id.clone();
            let mut message = reply(job, vec![page]);
            let mut report: Value = serde_json::from_str(&message.content).unwrap();
            report["checks"] = json!([{"item":name,"callId":call,"step":2}]);
            message.content = report.to_string();
            message
        };
        let message = checked(&t.jobs[6], None, "已核对");
        check_finished(t, message);
        assert_eq!(ready_jobs(t), [10], "{}", t.jobs[6].report);
        let review = t.page_review(&t.jobs[10]).unwrap().unwrap();
        assert_eq!(review.checks[0]["missingChecks"], json!(["缺少的核对"]));
        Ticket::reserve(t, WorkKind::Member(10), None).unwrap();
        let message = checked(&t.jobs[10], Some(&review.basis), item);
        record(&mut t.jobs[10], message);
        routing::recover_member(t, 10, true);
        t.settle_page_recheck(10);
        assert_eq!(t.jobs[6].status, expected, "{}", t.jobs[6].report);
    }
}
