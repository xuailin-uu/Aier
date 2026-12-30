use super::*;

fn staged(proof: &str, evidence: &[&str]) -> TeamJob {
    let mut msg = receipt(0);
    msg.content = json!({"jobId":"check","summary":"交付完成","reply":"可以用了","completed":true,
        "evidence":evidence,"blocker":""})
    .to_string();
    let mut begin = msg.tool_calls[0].clone();
    begin.id = "start".into();
    begin.name = "project_edit".into();
    begin.arguments = json!({"action":"begin"}).to_string();
    begin.output = Some(json!({"status":"staging","exitCode":0,"error":null}).to_string());
    let mut busy = begin.clone();
    busy.id = "busy".into();
    busy.status = AgentToolStatus::Failed;
    busy.arguments = json!({"action":"verify","command":"run tests"}).to_string();
    busy.output = Some("ai.agent_busy".into());
    let mut publish = busy.clone();
    publish.id = "publish".into();
    publish.status = AgentToolStatus::Completed;
    publish.output = Some(
        json!({"exitCode":0,"error":null,"status":"written_and_verified",
        "operations":[{"operation":"create","path":"/project/index.js"}],
        "readback":{"/project/index.js":"f".repeat(64)}})
        .to_string(),
    );
    msg.tool_calls.extend([begin, busy, publish]);
    TeamJob {
        id: "check".into(),
        proof: proof.into(),
        attempts: vec![msg],
        ..Default::default()
    }
}

#[test]
fn verified_publication_proves_command_after_a_busy_probe() {
    for proof in ["command", "tool"] {
        for ids in [&[][..], &["publish"][..]] {
            let mut job = staged(proof, ids);
            finish(&mut job);
            assert_eq!(job.status, "done", "{}", job.report);
            assert_eq!(job.reply, "可以用了");
            assert!(confirmed_report(&job, &job.attempts[0]));
        }
    }
}

#[test]
fn startup_probe_staging_or_missing_publish_id_do_not_prove_a_staged_edit() {
    for proof in ["command", "tool"] {
        for ids in [
            &["start"][..],
            &["real-call"][..],
            &["unknown"][..],
            &["publish", "publish"][..],
        ] {
            let mut job = staged(proof, ids);
            finish(&mut job);
            assert_eq!(job.status, "failed", "{proof} {ids:?}");
        }
        let mut job = staged(proof, &[]);
        job.attempts[0].tool_calls.truncate(2);
        finish(&mut job);
        assert_eq!(job.status, "failed");
    }
}

#[test]
fn new_write_missing_digest_or_later_failure_invalidates_old_proof() {
    for kind in [
        "bad exit",
        "wrong path",
        "error",
        "empty",
        "command",
        "reused",
        "later",
        "new edit",
        "duplicate",
        "interrupted",
        "unknown",
    ] {
        let mut job = staged("command", &["publish"]);
        let calls = &mut job.attempts[0].tool_calls;
        let mut out: Value = serde_json::from_str(calls[3].output.as_ref().unwrap()).unwrap();
        match kind {
            "bad exit" => out["exitCode"] = json!(1),
            "wrong path" => out["readback"] = json!({"/project/unrelated":"a".repeat(64)}),
            "error" => out["error"] = json!("failure"),
            "empty" => out["operations"] = json!([]),
            "command" => calls[3].arguments = json!({"action":"verify","command":" "}).to_string(),
            "reused" => out["reused"] = json!(true),
            "later" => calls.push(calls[2].clone()),
            "new edit" => calls.push(calls[1].clone()),
            "duplicate" => calls[0].id = "publish".into(),
            "interrupted" => calls[2].status = AgentToolStatus::Interrupted,
            "unknown" => calls[2].output = Some("ai.agent_operation_uncertain".into()),
            _ => unreachable!(),
        }
        for next in calls.iter_mut().skip(4) {
            next.id = "next".into()
        }
        calls[3].output = Some(out.to_string());
        finish(&mut job);
        assert_eq!(job.status, "failed", "{kind}");
    }
}

#[test]
fn accept_only_a_complete_member_report_after_the_last_utf16_tool_boundary() {
    let prefix = "核对中📋";
    let mut job = staged("command", &["publish"]);
    let msg = &mut job.attempts[0];
    msg.content = format!("{prefix}\n\n{}", msg.content);
    msg.tool_calls[3].text_offset_utf16 = Some(prefix.encode_utf16().count());
    finish(&mut job);
    assert_eq!(job.status, "done", "{}", job.report);
    assert_eq!(job.reply, "可以用了");
    for lead in ["{}", "上一次回执 {\"jobId\":\"wrong\"}", "核对中📋"] {
        let mut job = staged("command", &["publish"]);
        let msg = &mut job.attempts[0];
        msg.content = format!("{lead}\n\n{}", msg.content);
        msg.tool_calls[3].text_offset_utf16 =
            Some(lead.encode_utf16().count() - usize::from(lead == prefix));
        finish(&mut job);
        assert_eq!(job.status, "failed", "{lead}");
    }
}

#[test]
fn automatic_team_staging_needs_a_later_verified_write_even_for_text_jobs() {
    for name in ["edit_file", "write_file", "execute", "run_script"] {
        for proof in ["tool", "command", "text"] {
            let mut job = staged(proof, &[]);
            let calls = &mut job.attempts[0].tool_calls;
            let mut pending = calls.pop().unwrap();
            let publish = pending.clone();
            pending.id = "candidate".into();
            pending.name = name.into();
            pending.output =
                Some(json!({"exitCode":0,"error":null,"status":"staging"}).to_string());
            calls.truncate(1);
            calls.push(pending.clone());
            let mut completed = job.clone();
            let mut later = job.clone();
            finish(&mut job);
            assert_eq!(job.status, "failed", "{name} {proof}");
            completed.attempts[0].tool_calls.push(publish.clone());
            finish(&mut completed);
            assert_eq!(
                completed.status, "done",
                "{name} {proof} {}",
                completed.report
            );
            later.attempts[0].tool_calls.extend([publish, pending]);
            finish(&mut later);
            assert_eq!(later.status, "failed");
        }
    }
}

#[test]
fn later_batch_check_can_replace_local_setup_failures_but_not_unknown_or_remote_calls() {
    for (name, args, output, recovered) in [
        (
            "execute",
            json!({}),
            json!({"storageKind":"disk","exitCode":1}),
            true,
        ),
        (
            "execute",
            json!({}),
            json!({"storageKind":"tmpfs","exitCode":137,"error":"ai.task_memory_exhausted"}),
            true,
        ),
        (
            "execute",
            json!({}),
            json!({"exitCode":1,"stdout":"ai.agent_busy"}),
            false,
        ),
        (
            "execute",
            json!({}),
            json!({"storageKind":"disk","exitCode":0,"error":"ai.task_shell_artifact_invalid"}),
            false,
        ),
        (
            "execute",
            json!({}),
            json!({"storageKind":"disk","exitCode":1,"error":"ai.agent_operation_uncertain"}),
            false,
        ),
        (
            "ssh_bash",
            json!({}),
            json!({"storageKind":"disk","exitCode":1}),
            false,
        ),
        (
            "task",
            json!({"subagent_type":"context-reader"}),
            json!({"code":"ai.agent_tool_arguments_invalid"}),
            true,
        ),
        (
            "task",
            json!({"subagent_type":"editor"}),
            json!({"code":"ai.agent_tool_arguments_invalid"}),
            false,
        ),
        (
            "project_git",
            json!({"request":{"action":"status"}}),
            json!({"code":"ai.agent_tool_busy"}),
            true,
        ),
        (
            "project_git",
            json!({"request":{"action":"commit"}}),
            json!({"code":"ai.agent_tool_busy"}),
            false,
        ),
    ] {
        let mut job = staged("command", &[]);
        let problem = &mut job.attempts[0].tool_calls[2];
        problem.name = name.into();
        problem.arguments = args.to_string();
        problem.output = Some(output.to_string());
        finish(&mut job);
        assert_eq!(job.status == "done", recovered, "{name} {output}");
    }
}

#[test]
fn attached_document_mentions_disk_only_after_matching_bytes_and_fresh_publication() {
    let mut job = staged("markdown", &[]);
    let digest = "f".repeat(64);
    assert!(document_location(&job, &digest).contains("/project/index.js"));
    assert!(document_location(&job, &"d".repeat(64)).contains("尚未核实"));
    for name in ["project_edit", "write_file", "edit_file"] {
        let mut later = job.clone();
        let calls = &mut later.attempts[0].tool_calls;
        let mut extra = calls[1].clone();
        extra.name = name.into();
        calls.push(extra);
        assert!(document_location(&later, &digest).contains("尚未核实"));
    }
    job.attempts[0].tool_calls[3].status = AgentToolStatus::Failed;
    assert!(document_location(&job, &digest).contains("尚未核实"));
    job.attempts.clear();
    assert!(document_location(&job, &digest).contains("群文件"));
}

fn promoted_command(job: &mut TeamJob, action: &str, state: &str) {
    let calls = &mut job.attempts[0].tool_calls;
    let key = "a".repeat(64);
    let mut check = calls[0].clone();
    check.id = "probe".into();
    check.name = "execute".into();
    check.output = Some(format!(
        "Command is running in the background. Continue independent work and collect this handle with the task tool: {key}"
    ));
    let mut wait = check.clone();
    wait.name = "background_task".into();
    wait.id = "wait".into();
    wait.arguments = json!({"action":"collect","handle":key}).to_string();
    wait.output = Some(json!({"state":"accepted","handle":key}).to_string());
    let mut last = wait.clone();
    last.id = "last".into();
    last.arguments = json!({"action":action,"handle":key}).to_string();
    let mut result =
        json!({"state":state,"handle":key,"spec":{"kind":"hostCommand","call":"probe"}});
    if state == "consumed" {
        result["payload"] = json!({"exitCode":0});
    }
    last.output = Some(result.to_string());
    calls.splice(..1, [check, wait, last]);
}

#[test]
fn promoted_command_needs_a_matching_terminal_receipt_before_publication() {
    for ids in [&[][..], &["publish"][..]] {
        for case in [
            "ok",
            "missing",
            "after",
            "other_call",
            "other_handle",
            "uncertain",
            "nonzero",
            "still_running",
            "mislabelled",
            "interrupted",
        ] {
            let mut job = staged("command", ids);
            promoted_command(&mut job, "cancel", "cancelled");
            let calls = &mut job.attempts[0].tool_calls;
            let mut row: Value = serde_json::from_str(calls[2].output.as_ref().unwrap()).unwrap();
            match case {
                "other_call" => row["spec"]["call"] = json!("other"),
                "other_handle" => row["handle"] = json!("b".repeat(64)),
                "uncertain" => row["report"] = json!({"error":"ai.agent_operation_uncertain"}),
                "nonzero" => row["payload"] = json!({"exitCode":1}),
                "still_running" => row["state"] = json!("accepted"),
                "mislabelled" => calls[2].arguments = calls[1].arguments.clone(),
                "interrupted" => calls[2].status = AgentToolStatus::Interrupted,
                _ => {}
            }
            calls[2].output = Some(row.to_string());
            if matches!(case, "missing" | "after") {
                let end = calls.remove(2);
                if case == "after" {
                    calls.push(end);
                }
            }
            finish(&mut job);
            assert_eq!(
                job.status == "done",
                case == "ok",
                "{case} {ids:?} {}",
                job.report
            );
        }
    }
}

#[test]
fn collection_can_prove_execution_but_launch_wait_and_cancellation_cannot() {
    for proof in ["tool", "command"] {
        for state in ["consumed", "cancelled"] {
            for id in ["probe", "wait", "last"] {
                let mut job = staged(proof, &[id]);
                job.attempts[0].tool_calls.truncate(1);
                promoted_command(
                    &mut job,
                    if state == "consumed" {
                        "collect"
                    } else {
                        "cancel"
                    },
                    state,
                );
                finish(&mut job);
                assert_eq!(
                    job.status == "done",
                    state == "consumed" && id == "last",
                    "{proof} {state} {id}"
                );
            }
        }
    }
}

#[test]
fn registered_group_document_distinguishes_project_proof_and_does_not_duplicate_notes() {
    use crate::modules::ai::team::tests::{post, setup};
    use sha2::{Digest, Sha256};
    for (linked, published) in [(false, false), (true, false), (true, true)] {
        let (mut state, _) = setup();
        if linked {
            state.rooms[0].project_id = Some(uuid::Uuid::new_v4().to_string());
        }
        let room = state.rooms[0].clone();
        let key = post(&mut state, "请把操作手册发到群里");
        let text = "# 操作手册\n\n启动后打开预订列表。";
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        let mut job = staged("markdown", &[]);
        job.member_id = room.member_ids[0].clone();
        job.run_ids.push("run".into());
        let message = &mut job.attempts[0];
        message.content=json!({"jobId":"check","summary":text,"reply":"手册已整理好","completed":true,"evidence":[],"blocker":""}).to_string();
        if published {
            message.tool_calls[3].output = Some(
                json!({"exitCode":0,"status":"written_and_verified",
                "operations":[{"operation":"create","path":"/project/README.md"}],
                "readback":{"/project/README.md":hash}})
                .to_string(),
            );
        } else {
            message.tool_calls.clear();
        }
        finish(&mut job);
        assert_eq!(job.status, "done");
        let turn = state.turn_mut(&key).unwrap();
        turn.task_id = Some(key.clone());
        turn.plan_revision = 1;
        turn.status = "done".into();
        turn.jobs = vec![job];
        state.messages.push(TeamMessage {
            id: "reply".into(),
            room_id: room.id.clone(),
            generation: room.generation,
            turn_id: key.clone(),
            run_id: Some("run".into()),
            body: "手册已整理好".into(),
            author: Some(TeamIdentity {
                id: room.member_ids[0].clone(),
                name: "林夏".into(),
                position: String::new(),
                avatar: String::new(),
            }),
            ..Default::default()
        });
        let turn = state.turn(&key).unwrap();
        let artifact = state.missing_document(turn, &turn.jobs[0]).unwrap();
        let file = TeamFile {
            id: "manual".into(),
            room_id: room.id.clone(),
            generation: room.generation,
            project_id: room.project_id.clone(),
            name: artifact.path.clone(),
            relative_path: artifact.path.clone(),
            size: text.len() as u64,
            mime_type: "text/markdown".into(),
            version: 1,
            source: TeamFileSource::Artifact,
            created_at: String::new(),
            preview: TeamFilePreview::Text,
            model_input: TeamFileModelInput::Text,
            reason: None,
            artifact: Some(artifact),
            sha256: hash,
            source_revision: None,
        };
        let mut bad = file.clone();
        bad.sha256 = "0".repeat(64);
        assert!(
            state
                .register_file_version(&room, &bad, Some(text))
                .is_err()
        );
        assert_eq!(state.messages.last().unwrap().body, "手册已整理好");
        for _ in 0..2 {
            state
                .register_file_version(&room, &file, Some(text))
                .unwrap();
        }
        let reply = state.messages.last().unwrap();
        assert_eq!(reply.file_ids, ["manual"]);
        assert_eq!(
            reply.body.matches("已保存到群文件").count(),
            usize::from(linked)
        );
        assert_eq!(reply.body.contains("/project/README.md"), published);
        assert_eq!(reply.body.contains("尚未核实"), linked && !published);
    }
}

fn corrected_edit(evidence: &[&str]) -> TeamJob {
    let mut job = staged("command", evidence);
    let calls = &mut job.attempts[0].tool_calls;
    let mut rejected = calls[2].clone();
    rejected.id = "refused".into();
    rejected.name = "edit_file".into();
    rejected.arguments =
        json!({"file_path":"/project/index.js","old_string":"x","new_string":"y"}).to_string();
    rejected.output = Some(
        json!({"status":"rejected_before_upload","path":"/project/index.js",
        "baseSha256":"b".repeat(64),"message":"需要精确指定替换位置"})
        .to_string(),
    );
    let mut updated = rejected.clone();
    updated.id = "updated".into();
    updated.status = AgentToolStatus::Completed;
    updated.arguments =
        json!({"file_path":"/project/index.js","old_string":"x1","new_string":"y1"}).to_string();
    updated.output = Some(json!({"status":"staging","fileAction":"modify","exitCode":0,
        "editProof":{"path":"/project/index.js","baseSha256":"b".repeat(64),"sha256":"f".repeat(64)}}).to_string());
    calls.splice(3..3, [rejected, updated]);
    job
}

#[test]
fn edit_refusal_needs_an_unbroken_chain_to_the_verified_file() {
    for ids in [&[][..], &["publish"][..]] {
        let mut job = corrected_edit(ids);
        finish(&mut job);
        assert_eq!(job.status, "done", "{}", job.report);
        for problem in [
            "unknown",
            "upload",
            "nested",
            "path",
            "digest",
            "different base",
            "no repair",
            "reset",
            "late",
            "duplicate",
        ] {
            let mut job = corrected_edit(ids);
            let calls = &mut job.attempts[0].tool_calls;
            let mut candidate: Value =
                serde_json::from_str(calls[4].output.as_ref().unwrap()).unwrap();
            match problem {
                "unknown" => calls[3].output = Some("ai.agent_operation_uncertain".into()),
                "upload" => {
                    calls[3].output = Some("Failed to write edited file '/project/index.js'".into())
                }
                "nested" => calls[3].parent_call_id = Some("nested".into()),
                "path" => candidate["editProof"]["path"] = json!("/project/other.js"),
                "digest" => candidate["editProof"]["sha256"] = json!("c".repeat(64)),
                "different base" => candidate["editProof"]["baseSha256"] = json!("a".repeat(64)),
                "no repair" => calls[4].name = "read_file".into(),
                "reset" => {
                    let mut reopened = calls[1].clone();
                    reopened.id = "open2".into();
                    calls.insert(5, reopened);
                }
                "late" => {
                    let mut later = calls[4].clone();
                    later.id = "late".into();
                    calls.push(later);
                }
                "duplicate" => calls[4].id = calls[3].id.clone(),
                _ => unreachable!(),
            }
            calls[4].output = Some(candidate.to_string());
            finish(&mut job);
            assert_eq!(job.status, "failed", "{problem} {ids:?}");
        }
    }
    let mut job = corrected_edit(&["refused", "publish"]);
    finish(&mut job);
    assert_eq!(job.status, "failed");
}

#[test]
fn historical_sdk_ambiguity_requires_reproducing_the_original_and_final_bytes() {
    use sha2::{Digest, Sha256};
    for (old, final_text, pass) in [
        ("x", "y1 x2", true),
        ("z", "y1 x2", false),
        ("x", "stale", false),
    ] {
        let mut job = corrected_edit(&[]);
        let calls = &mut job.attempts[0].tool_calls;
        let mut start = calls[4].clone();
        start.id = "create".into();
        start.name = "write_file".into();
        start.arguments = json!({"file_path":"/project/index.js","content":"x1 x2"}).to_string();
        start.output =
            Some(json!({"status":"staging","fileAction":"create","exitCode":0}).to_string());
        calls[3].arguments =
            json!({"file_path":"/project/index.js","old_string":old,"new_string":"y"}).to_string();
        calls[3].output=Some("Multiple occurrences found in '/project/index.js'. Use replaceAll=true to replace all.".into());
        calls[4].output =
            Some(json!({"status":"staging","fileAction":"modify","exitCode":0}).to_string());
        let mut verified: Value = serde_json::from_str(calls[5].output.as_ref().unwrap()).unwrap();
        verified["readback"]["/project/index.js"] =
            json!(format!("{:x}", Sha256::digest(final_text.as_bytes())));
        calls[5].output = Some(verified.to_string());
        calls.insert(3, start);
        finish(&mut job);
        assert_eq!(job.status == "done", pass, "{}", job.report);
    }
}

#[test]
fn only_the_requested_helper_sees_the_last_conflict_path_in_that_run() {
    let mut turn = sample();
    let mut owner = staged("command", &[]);
    owner.member_id = "a".into();
    owner.run_ids = vec!["run".into()];
    let mut helper = TeamJob {
        id: "inspect".into(),
        member_id: "b".into(),
        proof: "text".into(),
        ..Default::default()
    };
    let mut conflict = owner.attempts[0].tool_calls[2].clone();
    conflict.output =
        Some("ai.task_writeback_conflict: 写回冲突 /project/tests：预期不存在，实际目录".into());
    conflict.arguments =
        json!({"action":"verify","command":"cat /work/private-content"}).to_string();
    owner.attempts[0].tool_calls = vec![conflict];
    turn.exchanges.push(TeamExchange {
        kind: "help".into(),
        from_job: owner.id.clone(),
        to_job: helper.id.clone(),
        run_id: "run".into(),
        feedback: "检查冲突".into(),
        basis: String::new(),
    });
    turn.jobs = vec![owner, helper.clone()];
    let visible = prompts::member(&turn, &helper);
    assert!(visible.contains("/project/tests") && visible.contains("directoryCreated"));
    assert!(!visible.contains("private-content") && !visible.contains("实际目录"));
    helper.id = "other".into();
    assert!(!prompts::member(&turn, &helper).contains("/project/tests"));
    for case in [
        "other run",
        "mismatched",
        "child",
        "unsafe",
        "forged",
        "cleared",
        "pending",
    ] {
        let mut changed = turn.clone();
        let owner = &mut changed.jobs[0];
        let msg = &mut owner.attempts[0];
        let call = &mut msg.tool_calls[0];
        match case {
            "other run" => msg.conversation_id = "other".into(),
            "mismatched" => owner.run_ids.push("new".into()),
            "child" => call.parent_call_id = Some("nested".into()),
            "unsafe" => {
                call.output = Some(
                    "ai.task_writeback_conflict: 写回冲突 /project/../tests：预期不存在，实际目录"
                        .into(),
                )
            }
            "forged" => call.name = "execute".into(),
            "cleared" => msg
                .tool_calls
                .push(staged("command", &[]).attempts[0].tool_calls[3].clone()),
            "pending" => call.status = AgentToolStatus::Running,
            _ => unreachable!(),
        }
        let printed = prompts::member(&changed, &turn.jobs[1]);
        assert!(
            !printed.contains("directoryCreated") && !printed.contains("/project/tests"),
            "{case}"
        );
    }
}

#[test]
fn reused_read_is_a_reference_not_an_independent_receipt() {
    for name in ["ls", "glob"] {
        for ids in [vec![], vec!["publish"], vec!["publish", "reference"]] {
            let mut job = staged("command", &ids);
            let mut reference = job.attempts[0].tool_calls[0].clone();
            reference.id = "reference".into();
            reference.name = name.into();
            reference.output = Some(
                json!({"status":"reused_read","reused":true,"executed":false,
                "sourceCallId":"real-call","sourceStep":1})
                .to_string(),
            );
            assert!(!evidence::proved(&reference));
            job.attempts[0].tool_calls.push(reference);
            finish(&mut job);
            assert_eq!(
                job.status,
                if ids.contains(&"reference") {
                    "failed"
                } else {
                    "done"
                },
                "{}",
                job.report
            );
        }
    }
}

mod page;
mod retest;
