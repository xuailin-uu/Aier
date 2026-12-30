use super::*;
use crate::{
    infrastructure::{protection::TestDataProtector, web_search_repository::WebSearchRepository},
    modules::ai::{
        agent::{AgentToolCall, AgentToolStatus},
        chat::{AiChatRole, AiChatUsage, agent_tests::fixture},
        team::tests::{post, setup},
    },
};
use serde_json::{Value, json};
use std::time::Duration;

fn graph() -> TeamState {
    let (mut state, _) = setup();
    state.rooms[0].project_id = Some(uuid::Uuid::new_v4().to_string());
    let id = post(&mut state, "制作报名网页、集成测试和交接说明");
    let member = &state.rooms[0].member_ids;
    let jobs = [
        ("design", vec![]),
        ("db", vec!["design"]),
        ("api", vec!["db"]),
        ("page", vec!["design"]),
        ("integration", vec!["api", "page"]),
        ("walkthrough", vec!["integration"]),
        ("guide", vec!["integration"]),
        ("delivery", vec!["walkthrough", "guide"]),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, deps))| {
        json!({
            "id":name,"goal":name,"memberId":member[i%3],"acceptance":"按分工交付",
            "proof":if i==3 {"command"} else {"text"},"dependsOn":deps
        })
    })
    .collect::<Vec<_>>();
    let plan = json!({"mode":"dispatch","title":"报名","reason":"前后端完成后集成","leaderId":member[0],"jobs":jobs});
    state.coordinate(&id, &plan.to_string()).unwrap();
    let t = state.turn_mut(&id).unwrap();
    t.status = "running".into();
    for j in &mut t.jobs[..3] {
        j.status = "done".into();
        j.report = j.goal.clone();
        j.run_ids.push(format!("run-{}", j.id));
        j.attempts.push(reply(j, vec![]));
    }
    Ticket::reserve(t, WorkKind::Member(3), None).unwrap();
    state
}

fn request() -> Value {
    json!({"action":"check","command":"python3 tools/check_frontend.py --serve --port 8765",
      "port":8765,"path":"/","steps":[{"action":"fill","selector":"#capacity","value":"1.0000000000000001"},
        {"action":"expectText","selector":"#feedback","value":"请填写可以准确表示的正整数名额"}]})
}

fn browser(basis: Option<&str>) -> AgentToolCall {
    let hash = "a".repeat(64);
    let passed = basis.is_some();
    let mut c = AgentToolCall::activity(
        "web_preview",
        if passed {
            AgentToolStatus::Completed
        } else {
            AgentToolStatus::Failed
        },
    );
    c.id = "browser".into();
    c.arguments = request().to_string();
    c.output=Some(json!({
        "scope":"isolated_project_copy","staging":!passed,"reviewBasis":basis,
        "browserVersion":"151","screenshotSha256":hash,"screenshot":format!("/work/browser-{hash}.png"),
        "verified":passed,"status":if passed{"passed"}else{"page_failed"},"stepsCompleted":if passed{2}else{1},
        "metrics":{"remainingTasks":0,"portClosed":true,"oomKills":0}
    }).to_string());
    c
}

fn reply(job: &TeamJob, tool_calls: Vec<AgentToolCall>) -> AiChatMessage {
    AiChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        conversation_id: job.run_ids.last().unwrap().clone(),
        role: AiChatRole::Assistant,
        status: AiChatMessageStatus::Completed,
        generation_kind: Default::default(),
        context_compression: false,
        content:
            json!({"jobId":job.id,"summary":job.goal,"completed":true,"blocker":"","evidence":[]})
                .to_string(),
        tool_calls,
        sequence: 1,
        attachments: vec![],
        web_search: None,
        usage: AiChatUsage {
            breakdown: None,
            retained_context_tokens: None,
            input_tokens: None,
            output_tokens: None,
            context_limit: None,
            trimmed_turns: 0,
        },
        created_at: String::new(),
        updated_at: String::new(),
        mcp_selected: false,
        steering_positions: vec![],
        is_steering: false,
        agent_failure_code: None,
        agent_failure_message: None,
        todos: vec![],
        reply_surfaces: vec![],
    }
}

fn publication(t: &TeamTurn) -> AiChatMessage {
    let mut publish = AgentToolCall::activity("project_edit", AgentToolStatus::Completed);
    publish.id = "publish".into();
    publish.arguments =
        json!({"action":"verify","command":"python3 tools/check_frontend.py"}).to_string();
    publish.output = Some(
        json!({"status":"written_and_verified","exitCode":0,
        "operations":[{"operation":"modify","path":"/project/static/app.js"}],
        "readback":{"/project/static/app.js":"f".repeat(64)}})
        .to_string(),
    );
    reply(&t.jobs[3], vec![browser(None), publish])
}

// Inject only the terminal model response. The real scheduler persists the
// result, assigns leases and starts the next workers, held before model I/O.
async fn advance(
    service: &TeamService,
    responses: Vec<(usize, AiChatMessage)>,
    expected: &[usize],
) -> TeamTurn {
    let mut work = JoinSet::new();
    for (i, response) in responses {
        work.spawn(async move { (WorkKind::Member(i), Ok(response)) });
    }
    let lock = service.live().await.unwrap();
    let id = lock.lock().await.data.turns[0].id.clone();
    let token = CancellationToken::new();
    let wake = Arc::new(Notify::new());
    let hold = service
        .0
        .slots
        .acquire_many(TEAM_RUN_SLOTS as u32)
        .await
        .unwrap();
    let wait = async {
        loop {
            let t = lock.lock().await.data.turns[0].clone();
            if active(&t.status)
                && !expected.is_empty()
                && expected
                    .iter()
                    .all(|&i| t.jobs.get(i).is_some_and(|j| j.status == "running"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            result=service.drive_turn(&id,&token,&wake,&token,&mut work)=>result.unwrap(),
            _=wait=>{}
        }
    })
    .await
    .unwrap();
    work.shutdown().await;
    drop(hold);
    let live = lock.lock().await;
    let t = live.data.turns[0].clone();
    let actual = t
        .jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| j.status == "running")
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        expected,
        "{:?}",
        t.jobs
            .iter()
            .map(|j| (&j.id, &j.status, &j.report))
            .collect::<Vec<_>>()
    );
    assert_eq!(live.leases.len(), expected.len());
    t
}

#[tokio::test]
async fn team_recheck_dispatches_only_the_missing_check_then_each_downstream_step_once() {
    let (dir, chat, ai, _, _) = fixture("http://127.0.0.1:1/v1").await;
    let db = Persistence::for_test(
        &dir.path().join("recheck.sqlite"),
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
    let state = graph();
    let original = publication(&state.turns[0]);
    let writer = original.conversation_id.clone();
    service.live().await.unwrap().lock().await.data = state;
    let t = advance(&service, vec![(3, original.clone()), (3, original)], &[8]).await;
    assert_eq!(t.jobs[3].status, "waiting");
    assert_eq!(t.jobs[8].member_id, t.jobs[3].member_id);
    assert!(t.jobs[4..8].iter().all(|j| j.run_ids.is_empty()));
    let ticket = Ticket {
        kind: WorkKind::Member(8),
        member: t.jobs[8].member_id.clone(),
        turn_id: t.id.clone(),
        run_id: t.jobs[8].run_ids[0].clone(),
        correction: None,
    };
    let (permit, input, _) = ticket
        .prepare(&service, &CancellationToken::new())
        .await
        .unwrap();
    drop(permit);
    assert!(input.read_only && !input.inspect_only && input.candidate_runs.is_empty());
    assert!(!input.previous_runs.contains(&writer));
    assert!(input.prompt.contains("1.0000000000000001"));
    let review = input.page_review.unwrap();
    assert_eq!(review.files["/project/static/app.js"], "f".repeat(64));
    let mut args = request();
    args.as_object_mut().unwrap().remove("action");
    args["operation"] = json!("check");
    assert!(review.check_request(&args).is_ok());
    for key in ["port", "command", "path", "steps"] {
        let mut changed = args.clone();
        changed[key] = json!("changed");
        assert!(review.check_request(&changed).is_err());
    }
    let checked = reply(&t.jobs[8], vec![browser(Some(&review.basis))]);
    let t = advance(&service, vec![(8, checked)], &[4]).await;
    assert_eq!(t.jobs[3].status, "done");
    assert!(t.jobs[3].report.contains("page") && t.jobs[3].report.contains("补测"));
    let t = advance(&service, vec![(4, reply(&t.jobs[4], vec![]))], &[5, 6]).await;
    let t = advance(
        &service,
        vec![
            (5, reply(&t.jobs[5], vec![])),
            (6, reply(&t.jobs[6], vec![])),
        ],
        &[7],
    )
    .await;
    let t = advance(&service, vec![(7, reply(&t.jobs[7], vec![]))], &[]).await;
    assert_eq!(t.status, "done");
    assert_eq!(t.jobs[3].run_ids, [writer]);
    assert_eq!(t.jobs.len(), 9);
    assert!(t.jobs.iter().all(|j| j.run_ids.len() == 1));
    service.shutdown();
    service.join().await;
    chat.shutdown();
    chat.wait_for_shutdown().await;
}

fn waiting() -> TeamState {
    let mut state = graph();
    let t = &mut state.turns[0];
    let message = publication(t);
    record(&mut t.jobs[3], message);
    routing::recover_member(t, 3, true);
    t.request_page_recheck(3);
    assert_eq!(t.jobs.len(), 9, "{}", t.jobs[3].report);
    state
}

#[test]
fn team_recheck_reopens_without_replaying_an_unconfirmed_run() {
    let before = waiting();
    let saved = serde_json::to_vec(&before.turns[0]).unwrap();
    let mut t: TeamTurn = serde_json::from_slice(&saved).unwrap();
    assert!(!t.can_resume_page_recheck());
    for (j, prior) in t.jobs.iter_mut().zip(&before.turns[0].jobs) {
        j.attempts = prior.attempts.clone();
    }
    assert!(t.can_resume_page_recheck());
    assert_eq!(ready_jobs(&mut t), [8]);
    t.paused = true;
    assert!(!t.can_resume_page_recheck());
    t.paused = false;
    Ticket::reserve(&mut t, WorkKind::Member(8), None).unwrap();
    assert!(!t.can_resume_page_recheck());
    let mut unknown = t.clone();
    recover(&mut unknown);
    assert_eq!(unknown.status, "partial");
    assert_eq!(unknown.jobs[8].run_ids.len(), 1);
    assert!(unknown.jobs[4..8].iter().all(|j| j.status == "blocked"));
    let checked = reply(&t.jobs[8], vec![browser(Some(&t.exchanges[0].basis))]);
    record(&mut t.jobs[8], checked);
    routing::recover_member(&mut t, 8, true);
    t.settle_page_recheck(8);
    assert!(t.can_resume_page_recheck());
    assert_eq!(ready_jobs(&mut t), [4]);
    Ticket::reserve(&mut t, WorkKind::Member(4), None).unwrap();
    assert!(!t.can_resume_page_recheck());
    assert!(ready_jobs(&mut t).is_empty());
    assert_eq!(t.jobs[3].run_ids.len(), 1);
    assert_eq!(t.jobs[4].run_ids.len(), 1);
}

#[test]
fn team_recheck_stops_on_missing_or_different_evidence_and_retries_only_the_check() {
    for kind in ["different", "stale", "failed"] {
        let mut state = waiting();
        let t = &mut state.turns[0];
        Ticket::reserve(t, WorkKind::Member(8), None).unwrap();
        let mut page = browser(Some(&t.exchanges[0].basis));
        match kind {
            "different" => page.arguments = page.arguments.replace("8765", "8766"),
            "stale" => page = browser(Some("another-version")),
            _ => page = browser(None),
        }
        let checked = reply(&t.jobs[8], vec![page]);
        record(&mut t.jobs[8], checked);
        routing::recover_member(t, 8, true);
        t.request_page_recheck(8);
        t.settle_page_recheck(8);
        t.request_page_recheck(3);
        assert_eq!(t.jobs[3].status, "failed", "{kind}");
        assert_eq!(t.jobs[8].status, "failed", "{kind}");
        assert!(ready_jobs(t).is_empty());
        assert!(t.jobs[4..8].iter().all(|j| j.status == "blocked"));
        assert_eq!(t.exchanges.len(), 1);
        complete(t, None);
        let action = TeamAction::Retry {
            turn_id: t.id.clone(),
            job_id: t.jobs[3].id.clone(),
        };
        state.change(action).unwrap();
        let t = &mut state.turns[0];
        t.resume_page_rechecks();
        assert_eq!(ready_jobs(t), [8]);
        assert_eq!(t.jobs[3].run_ids.len(), 1);
    }
}

#[test]
fn team_recheck_never_converts_uncertain_writes_decisions_or_lost_authority_into_work() {
    for kind in [
        "uncertain",
        "decision",
        "late",
        "cancelled",
        "read-only",
        "excluded",
        "failure",
    ] {
        let mut state = graph();
        let t = &mut state.turns[0];
        let mut m = publication(t);
        match kind {
            "uncertain"=>m.tool_calls[1].status=AgentToolStatus::Interrupted,
            "decision"=>m.content=json!({"jobId":"page","summary":"需要选择","completed":false,"blocker":"请确认授权","evidence":[]}).to_string(),
            "late"=>m.conversation_id="expired".into(),
            "cancelled"=>t.status="cancelling".into(),
            "read-only"=>t.roster.iter_mut().for_each(|m|m.read_only=true),
            "excluded"=>t.excluded_ids.push(t.jobs[3].member_id.clone()),
            _=>m.agent_failure_code=Some("ai.agent_operation_uncertain".into()),
        }
        record(&mut t.jobs[3], m);
        routing::recover_member(t, 3, true);
        t.request_page_recheck(3);
        assert!(t.exchanges.is_empty(), "{kind}");
        assert_eq!(t.jobs.len(), 8);
        assert!(ready_jobs(t).is_empty(), "{kind}");
    }
}

mod business;
