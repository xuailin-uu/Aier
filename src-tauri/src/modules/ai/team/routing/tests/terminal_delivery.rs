use super::*;
use crate::modules::ai::team::tests::{plan_for, post, setup};

fn handoff() -> TeamState {
    let (mut state, _) = setup();
    state.rooms[0].project_id = Some("project".into());
    let id = post(&mut state, "交付两份作品和检查记录");
    let mut plan = plan_for(&state);
    plan["jobs"][2]["goal"] = json!("撰写使用说明并检查结果");
    state.coordinate(&id, &plan.to_string()).unwrap();
    let turn = state.turn_mut(&id).unwrap();
    turn.status = "running".into();
    for (job, path) in turn
        .jobs
        .iter_mut()
        .zip(["/project/notes.txt", "/project/view.svg"])
    {
        job.proof = "command".into();
        let mut msg = receipt(0);
        msg.conversation_id = format!("run-{}", job.id);
        msg.id = format!("message-{}", job.id);
        msg.updated_at = if job.id == "ui" {
            "2026-12-30T08:03:00Z"
        } else {
            "2026-12-30T08:02:00Z"
        }
        .into();
        let mut evidence = vec!["publish"];
        if job.id == "ui" {
            evidence.push("absent");
        }
        msg.content = json!({"jobId":job.id,"summary":path,"reply":"已交付","completed":true,
            "evidence":evidence, "blocker":""})
        .to_string();
        let first = &mut msg.tool_calls[0];
        first.change_summary = Some(Default::default());
        let mut publish = AgentToolCall::activity("project_edit", AgentToolStatus::Completed);
        publish.id = "publish".into();
        publish.arguments = json!({"action":"verify","command":"check"}).to_string();
        publish.output = Some(
            json!({"status":"written_and_verified","exitCode":0,
            "operations":[{"operation":"create","path":path}],
            "readback":{(path):"a".repeat(64)}})
            .to_string(),
        );
        msg.tool_calls.push(publish);
        job.run_ids.push(msg.conversation_id.clone());
        job.attempts.push(msg);
        finish(job);
    }
    turn.jobs[2].status = "blocked".into();
    turn.jobs[2].report = "等待上游任务通过验收".into();
    assert_eq!(turn.jobs[0].status, "done");
    assert_eq!(turn.jobs[1].status, "failed");
    for index in 0..2 {
        state.receive(&id, index).unwrap();
    }
    assert_eq!(state.messages.len(), 1);
    state
}

fn settle(state: &mut TeamState) {
    let previous = state.clone();
    let turn = &mut state.turns[0];
    turn.status = "partial".into();
    turn.unread = true;
    turn.summary = summarize(turn);
    state.terminal_updates(&previous).unwrap();
}

#[test]
fn partial_delivery_reaches_the_room_once_even_after_recovery_and_late_receipts() {
    let mut state = handoff();
    let previous = state.clone();
    settle(&mut state);
    assert_eq!(state.messages.len(), 2);
    let result = &state.messages[1];
    for fact in [
        "部分交付",
        "已写回",
        "已验收",
        "/project/notes.txt",
        "待核验",
        "/project/view.svg",
        "未开始",
        "撰写使用说明并检查结果",
        "陈默",
        "林夏",
        "不存在的工具调用",
    ] {
        assert!(result.body.contains(fact), "{fact}: {}", result.body);
    }
    let author = result.author.as_ref().unwrap();
    assert_eq!(author.id, "host:delivery");
    assert_eq!(author.position, "工具箱");
    assert!(result.body.contains("最后执行人：陈默"));
    assert!(result.body.contains("下一步由陈默"));
    assert_eq!(result.run_id.as_deref(), Some("run-ui"));
    assert_eq!(result.task_ids, [state.turns[0].id.clone()]);
    assert!(result.file_ids.is_empty());
    assert!(result.unread);
    assert_eq!(state.new_notices(&previous).len(), 1);
    let id = result.id.clone();
    let room = state.rooms[0].clone();
    state
        .mark_seen(&room.id, room.generation, std::slice::from_ref(&id))
        .unwrap();
    state.versioned();
    let mut reopened = TeamState::decode(&serde_json::to_vec(&state).unwrap()).unwrap();
    reopened.receive(&state.turns[0].id, 1).unwrap();
    reopened.terminal_updates(&state).unwrap();
    assert_eq!(reopened.messages.len(), 2);
    assert_eq!(reopened.messages[1].id, id);
    assert_eq!(
        reopened.messages[1].author.as_ref().unwrap().id,
        "host:delivery"
    );
    assert!(!reopened.messages[1].unread);
    assert!(reopened.new_notices(&state).is_empty());
}

fn artifact(state: &TeamState, index: usize, path: &str) -> TeamFile {
    let turn = &state.turns[0];
    let message = &turn.jobs[index].attempts[0];
    TeamFile {
        id: format!("file-{index}"),
        room_id: turn.room_id.clone(),
        generation: turn.generation,
        name: path.rsplit('/').next().unwrap().into(),
        relative_path: path.trim_start_matches('/').into(),
        size: 20,
        mime_type: "text/plain".into(),
        version: 1,
        source: TeamFileSource::Artifact,
        created_at: String::new(),
        preview: TeamFilePreview::Text,
        model_input: TeamFileModelInput::Text,
        reason: None,
        artifact: Some(TeamFileArtifact {
            conversation_id: message.conversation_id.clone(),
            message_id: message.id.clone(),
            call_id: message.tool_calls[0].id.clone(),
            path: path.into(),
        }),
        sha256: "a".repeat(64),
        project_id: turn.project_id.clone(),
        source_revision: None,
    }
}

#[test]
fn registered_artifacts_join_the_same_message_before_or_after_completion() {
    for late in [true, false] {
        let mut state = handoff();
        let room = state.rooms[0].clone();
        let file = artifact(&state, 0, "/project/notes.txt");
        let rejected = artifact(&state, 1, "/project/view.svg");
        let report = state.turns[0].jobs[0].report.clone();
        if late {
            settle(&mut state);
            let msg = state.messages[1].id.clone();
            state.mark_seen(&room.id, room.generation, &[msg]).unwrap();
        }
        let prior = state.clone();
        for _ in 0..2 {
            state
                .register_file_version(&room, &file, Some(&report))
                .unwrap();
        }
        assert!(
            state
                .register_file_version(&room, &rejected, Some(&report))
                .is_err()
        );
        if !late {
            settle(&mut state);
        } else {
            assert!(state.new_notices(&prior).is_empty());
            assert!(!state.messages[1].unread);
        }
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].file_ids, [file.id]);
        assert_eq!(state.files.len(), 1);
    }
}

#[test]
fn no_disk_claim_from_old_staged_forged_or_unscoped_readback() {
    for kind in [
        "old",
        "child",
        "mcp",
        "duplicate",
        "changed",
        "outside",
        "traversal",
        "forged",
        "missing",
        "reused",
        "wrong operation",
    ] {
        let mut state = handoff();
        let job = &mut state.turns[0].jobs[1];
        let calls = &mut job.attempts[0].tool_calls;
        let mut output: Value = serde_json::from_str(calls[1].output.as_ref().unwrap()).unwrap();
        match kind {
            "old" => job.run_ids.push("new-run".into()),
            "child" => calls[1].parent_call_id = Some("parent".into()),
            "mcp" => calls[1].name = "run_script".into(),
            "duplicate" => calls[0].id = "publish".into(),
            "changed" => {
                let mut later = calls[0].clone();
                later.id = "later".into();
                calls.push(later);
            }
            "outside" | "traversal" => {
                let path = if kind == "outside" {
                    "/external/view.svg"
                } else {
                    "/project/../view.svg"
                };
                output["operations"][0]["path"] = json!(path);
                output["readback"] = json!({(path):"a".repeat(64)});
            }
            "forged" => output["readback"]["/project/view.svg"] = json!("not-a-hash"),
            "missing" => output["readback"] = json!({}),
            "reused" => output["reused"] = json!(true),
            "wrong operation" => output["operations"][0]["operation"] = json!("delete"),
            _ => unreachable!(),
        }
        calls[1].output = Some(output.to_string());
        settle(&mut state);
        let body = &state.messages[1].body;
        assert!(body.contains("/project/notes.txt"), "{kind}");
        assert!(!body.contains("view.svg"), "{kind}: {body}");
    }
}

#[test]
fn member_words_stay_intact_beside_one_host_summary_without_new_attention_or_support_history() {
    let mut state = handoff();
    let turn = &mut state.turns[0];
    turn.jobs[1].reply = "还缺复核材料".into();
    turn.exchanges.push(TeamExchange {
        kind: "help".into(),
        from_job: "copy".into(),
        to_job: "old-help".into(),
        run_id: "old-run".into(),
        feedback: "历史求助".into(),
        basis: "旧结果".into(),
    });
    turn.jobs.push(TeamJob {
        id: "old-help".into(),
        status: "done".into(),
        member_id: turn.leader_id.clone(),
        report: "过期协助意见".into(),
        ..Default::default()
    });
    assert!(!summarize(turn).contains("过期协助意见"));
    let mut unresolved = turn.clone();
    unresolved.jobs[0].status = "failed".into();
    assert!(summarize(&unresolved).contains("过期协助意见"));
    let turn_id = turn.id.clone();
    state.receive(&turn_id, 1).unwrap();
    let id = state.messages[1].id.clone();
    let room = state.rooms[0].clone();
    state
        .mark_seen(&room.id, room.generation, std::slice::from_ref(&id))
        .unwrap();
    let before = state.clone();
    settle(&mut state);
    state.terminal_updates(&before).unwrap();
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.messages[1].id, id);
    assert_eq!(json!(state.messages[1]), json!(before.messages[1]));
    assert_eq!(state.messages[1].body, "还缺复核材料");
    let message = &state.messages[2];
    assert_eq!(message.author.as_ref().unwrap().id, "host:delivery");
    assert!(!message.unread);
    assert_eq!(message.body.matches("/project/notes.txt").count(), 1);
    assert_eq!(message.body.matches("/project/view.svg").count(), 1);
    assert!(!message.body.contains("过期协助意见"));
    assert!(!state.turns[0].summary.contains("过期协助意见"));
    assert_eq!(state.turns[0].jobs[3].report, "过期协助意见");
    let note = state.notes.last().unwrap().history.last().unwrap();
    assert!(!note.text.contains("过期协助意见"));
    assert!(state.new_notices(&before).is_empty());
}

#[test]
fn successful_public_handoff_is_left_alone() {
    let mut state = handoff();
    let turn = &mut state.turns[0];
    turn.jobs.truncate(1);
    let id = turn.id.clone();
    state.receive(&id, 0).unwrap();
    let before = state.clone();
    state.turns[0].status = "done".into();
    state.terminal_updates(&before).unwrap();
    assert_eq!(json!(state.messages), json!(before.messages));
    assert!(state.new_notices(&before).is_empty());
}

#[test]
fn old_plans_cancelled_work_and_unrelated_rooms_cannot_publish() {
    for kind in [
        "revision",
        "legacy",
        "cancelled",
        "project",
        "generation",
        "source",
        "unknown",
    ] {
        let mut state = handoff();
        let previous = state.clone();
        state.turns[0].status = "partial".into();
        match kind {
            "revision" => {
                let mut newer = state.turns[0].clone();
                newer.id = "new-plan".into();
                newer.plan_revision += 1;
                state.turns.push(newer);
            }
            "legacy" => state.turns[0].legacy = true,
            "cancelled" => state.turns[0].status = "cancelled".into(),
            "project" => state.rooms[0].project_id = Some("other".into()),
            "generation" => state.rooms[0].generation += 1,
            "source" => state.turns[0].source_id = "other".into(),
            "unknown" => {
                state.turns[0].project_id = None;
                state.rooms[0].project_id = None;
            }
            _ => unreachable!(),
        }
        state.terminal_updates(&previous).unwrap();
        assert_eq!(state.messages.len(), 1, "{kind}");
    }
}

#[test]
fn later_replacement_or_deletion_supersedes_the_old_acceptance() {
    for action in ["modify", "delete", "overlap"] {
        let mut state = handoff();
        let jobs = &mut state.turns[0].jobs;
        let old = &mut jobs[0].attempts[0].tool_calls[1];
        old.started_at_ms = Some(100);
        old.duration_ms = Some(50);
        let new = &mut jobs[1].attempts[0].tool_calls[1];
        new.started_at_ms = Some(if action == "overlap" { 125 } else { 200 });
        new.duration_ms = Some(80);
        let mut output: Value = serde_json::from_str(new.output.as_ref().unwrap()).unwrap();
        let operation = if action == "delete" {
            "delete"
        } else {
            "modify"
        };
        output["operations"].as_array_mut().unwrap().push(json!({
            "operation":operation, "path":"/project/notes.txt"
        }));
        if action != "delete" {
            output["readback"]["/project/notes.txt"] = json!("b".repeat(64));
        }
        new.output = Some(output.to_string());
        jobs.swap(0, 1);
        settle(&mut state);
        let body = &state.messages[1].body;
        let mention = body
            .lines()
            .find(|line| line.contains("/project/notes.txt"));
        match action {
            "modify" => assert!(mention.unwrap().contains("待核验")),
            "delete" => assert!(mention.is_none()),
            _ => assert!(mention.unwrap().contains("最终版本尚未核实")),
        }
    }
}

#[test]
fn identical_retry_keeps_the_read_message_and_tracks_the_new_run() {
    let mut state = handoff();
    settle(&mut state);
    let room = state.rooms[0].clone();
    let id = state.messages[1].id.clone();
    state
        .mark_seen(&room.id, room.generation, std::slice::from_ref(&id))
        .unwrap();
    state
        .change(TeamAction::Retry {
            turn_id: state.turns[0].id.clone(),
            job_id: "ui".into(),
        })
        .unwrap();
    let job = &mut state.turns[0].jobs[1];
    let mut message = job.attempts[0].clone();
    message.conversation_id = "new-run".into();
    job.run_ids.push(message.conversation_id.clone());
    job.attempts.push(message);
    finish(job);
    state.turns[0].jobs[2].status = "blocked".into();
    let previous = state.clone();
    settle(&mut state);
    assert_eq!(state.messages.len(), 2);
    assert_eq!(state.messages[1].id, id);
    assert!(!state.messages[1].unread);
    assert_eq!(state.messages[1].run_id.as_deref(), Some("new-run"));
    assert!(state.new_notices(&previous).is_empty());
}

#[test]
fn earlier_files_survive_republication_but_deletes_and_moves_do_not_expand_page_authority() {
    let mut state = handoff();
    let job = &mut state.turns[0].jobs[1];
    let calls = &mut job.attempts[0].tool_calls;
    let mut first = calls[1].clone();
    first.id = "first".into();
    first.output = Some(
        json!({"status":"written_and_verified","exitCode":0,
        "operations":(["style.css","test.py","old.svg","gone.js","view.svg"].map(|name|
            json!({"operation":"create","path":format!("/project/{name}")}))),
        "readback":{"/project/style.css":"b".repeat(64),"/project/test.py":"c".repeat(64),
            "/project/old.svg":"d".repeat(64),"/project/gone.js":"e".repeat(64),
            "/project/view.svg":"e".repeat(64)}})
        .to_string(),
    );
    calls.insert(1, first);
    calls[2].output = Some(
        json!({"status":"written_and_verified","exitCode":0,
        "operations":[{"operation":"modify","path":"/project/view.svg"},
            {"operation":"move","from":"/project/old.svg","path":"/project/new.svg"},
            {"operation":"delete","path":"/project/gone.js"}],
        "readback":{"/project/view.svg":"a".repeat(64),"/project/new.svg":"d".repeat(64)}})
        .to_string(),
    );
    let page = project_readback(job).unwrap();
    assert_eq!(page.files.len(), 2);
    assert!(!page.files.contains_key("/project/test.py"));
    settle(&mut state);
    let body = &state.messages[1].body;
    let pending = body.lines().find(|line| line.contains("待核验")).unwrap();
    assert_eq!(pending.matches("/project/").count(), 4, "{body}");
    for name in ["style.css", "test.py", "new.svg", "view.svg"] {
        assert_eq!(pending.matches(name).count(), 1);
    }
    assert!(!body.contains("gone.js") && !body.contains("old.svg"));
}

#[test]
fn late_mismatched_attachment_does_not_claim_a_verified_file_or_notify_twice() {
    let mut state = handoff();
    settle(&mut state);
    let room = state.rooms[0].clone();
    let id = state.messages[1].id.clone();
    state
        .mark_seen(&room.id, room.generation, std::slice::from_ref(&id))
        .unwrap();
    let previous = state.clone();
    let mut file = artifact(&state, 0, "/project/notes.txt");
    file.sha256 = "b".repeat(64);
    let report = state.turns[0].jobs[0].report.clone();
    state
        .register_file_version(&room, &file, Some(&report))
        .unwrap();
    assert_eq!(state.messages.len(), 2);
    assert_eq!(state.messages[1].id, id);
    assert!(
        state.messages[1]
            .body
            .lines()
            .any(|l| l.contains("最终版本尚未核实") && l.contains("notes.txt"))
    );
    assert!(state.messages[1].file_ids.is_empty());
    assert!(!state.messages[1].unread);
    assert!(state.new_notices(&previous).is_empty());
}

#[test]
#[ignore = "requires the isolated Willow turn and tool receipts in AI_TEAM_DELIVERY_REPLAY"]
fn replay_historical_publication_batches() {
    type Recorded = (String, String, String, String, Vec<AgentToolCall>);
    let input = std::fs::read(std::env::var_os("AI_TEAM_DELIVERY_REPLAY").unwrap()).unwrap();
    let (mut turn, rows): (TeamTurn, Vec<Recorded>) = serde_json::from_slice(&input).unwrap();
    for (job, id, run, content, calls) in rows {
        let mut message = receipt(0);
        message.id = id;
        message.conversation_id = run;
        message.content = content;
        message.tool_calls = calls;
        turn.jobs.iter_mut().find(|j| j.id == job).unwrap().attempts = vec![message];
    }
    // The exported trace omits chat identities. Rebuild only the display aliases.
    for j in &turn.jobs {
        if !turn.roster.iter().any(|m| m.id == j.member_id) {
            turn.roster.push(TeamMember {
                id: j.member_id.clone(),
                name: format!("成员{}", j.id),
                ..Default::default()
            });
        }
    }
    let mut state = TeamState::default();
    let room = TeamRoom {
        id: turn.room_id.clone(),
        member_ids: turn.roster.iter().map(|m| m.id.clone()).collect(),
        generation: turn.generation,
        project_id: turn.project_id.clone(),
        ..Default::default()
    };
    state.rooms.push(room.clone());
    state.messages.push(TeamMessage {
        id: turn.source_id.clone(),
        seq: 1,
        room_id: room.id.clone(),
        generation: room.generation,
        turn_id: turn.id.clone(),
        ..Default::default()
    });
    turn.status = "running".into();
    state.turns.push(turn);
    settle(&mut state);
    for index in [1, 2] {
        let job = &state.turns[0].jobs[index];
        let report = job.report.clone();
        let call = job.attempts[0]
            .tool_calls
            .iter()
            .rev()
            .find(|c| c.change_summary.is_some())
            .unwrap()
            .id
            .clone();
        let batch = project_readback(job).unwrap();
        let eligible = crate::modules::ai::team::files::deliveries(
            &report,
            &batch.files.keys().collect::<Vec<_>>(),
        );
        for path in eligible {
            let mut file = artifact(&state, index, &path);
            file.id = path.clone();
            file.sha256 = batch.files[&path].clone();
            file.artifact.as_mut().unwrap().call_id = call.clone();
            state
                .register_file_version(&room, &file, Some(&report))
                .unwrap();
        }
    }
    assert_eq!(state.messages.len(), 2);
    let message = &state.messages[1];
    assert_eq!(message.author.as_ref().unwrap().id, "host:delivery");
    assert!(message.body.contains("最后执行人：成员j4"));
    assert!(message.body.contains("下一步由成员j4"));
    let accepted = message
        .body
        .lines()
        .find(|line| line.starts_with("已写回项目并已验收"))
        .unwrap();
    let pending = message
        .body
        .lines()
        .find(|line| line.starts_with("已写回项目，待核验"))
        .unwrap();
    assert_eq!(accepted.matches("/project/").count(), 4);
    assert_eq!(pending.matches("/project/").count(), 4);
    assert_eq!(message.file_ids.len(), 4);
    for path in [".gitignore", "app.py", "db.py", "tests/test_db_schema.py"] {
        let full = format!("/project/{path}");
        assert!(accepted.contains(&full));
        assert!(message.file_ids.contains(&full));
    }
    for path in [
        "static/index.html",
        "static/app.js",
        "static/styles.css",
        "tools/check_frontend.py",
    ] {
        assert!(pending.contains(&format!("/project/{path}")));
    }
    println!(
        "Willow delivery: {accepted} {pending} attachments={} source=host:delivery",
        message.file_ids.len()
    );
}

#[test]
fn latest_executor_can_differ_from_the_member_who_needs_to_check() {
    let mut state = handoff();
    state.turns[0].jobs[0].attempts[0].updated_at = "2026-12-30T08:04:00Z".into();
    state.rooms[0].show_names = false;
    settle(&mut state);
    let message = &state.messages[1];
    assert_eq!(message.run_id.as_deref(), Some("run-copy"));
    assert!(message.body.contains("最后执行人：小满岗位"));
    assert!(message.body.contains("下一步由陈默岗位"));
}

#[test]
fn stale_or_conflicting_artifacts_never_join_a_replayed_summary() {
    for start in [100, 200] {
        let mut state = handoff();
        let room = state.rooms[0].clone();
        let file = artifact(&state, 0, "/project/notes.txt");
        let report = state.turns[0].jobs[0].report.clone();
        let jobs = &mut state.turns[0].jobs;
        let old = &mut jobs[0].attempts[0].tool_calls[1];
        old.started_at_ms = Some(100);
        old.duration_ms = Some(10);
        let newer = &mut jobs[1].attempts[0].tool_calls[1];
        newer.started_at_ms = Some(start);
        newer.duration_ms = Some(10);
        newer.output = Some(
            json!({"status":"written_and_verified","exitCode":0,
            "operations":[{"operation":"modify","path":"/project/notes.txt"}],
            "readback":{"/project/notes.txt":"b".repeat(64)}})
            .to_string(),
        );
        state
            .register_file_version(&room, &file, Some(&report))
            .unwrap();
        let before = state.clone();
        settle(&mut state);
        state.terminal_updates(&before).unwrap();
        assert_eq!(state.messages.len(), 2);
        let result = &state.messages[1];
        assert!(result.file_ids.is_empty());
        assert!(result.body.contains(if start == 100 {
            "最终版本尚未核实"
        } else {
            "待核验"
        }));
    }
}
