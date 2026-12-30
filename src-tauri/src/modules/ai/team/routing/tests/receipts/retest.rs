use super::*;

fn sample_job(ids: &[&str]) -> TeamJob {
    let mut job = staged("command", ids);
    job.run_ids = vec!["run".into()];
    let msg = &mut job.attempts[0];
    msg.conversation_id = "run".into();
    let mut check = AgentToolCall::activity("web_preview", AgentToolStatus::Failed);
    check.id = "capacity".into();
    let steps = json!([{"action":"fill","selector":"#capacity","value":"1.1"},{"action":"click","selector":"#save"},{"action":"expectText","selector":"#error","value":"请填写整数"}]);
    check.arguments=json!({"action":"check","command":"python3 demo.py","port":8877,"path":"/","steps":steps,"timeoutMs":5000}).to_string();
    let mut out = json!({"status":"page_failed","verified":false,"scope":"isolated_project_copy","staging":true,
        "stepsCompleted":2,"metrics":{"remainingTasks":0,"portClosed":true,"oomKills":0}});
    check.output = Some(out.to_string());
    msg.tool_calls.insert(3, check.clone());
    check.id = "again".into();
    check.status = AgentToolStatus::Completed;
    let mut args = json!({"action":"check","command":"python3 demo.py","port":8877,"path":"/","steps":steps,"timeoutMs":30000});
    args["steps"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"action":"visible","selector":"body"}));
    check.arguments = args.to_string();
    let hash = "a".repeat(64);
    out["status"] = json!("passed");
    out["verified"] = json!(true);
    out["stepsCompleted"] = json!(4);
    out["browserVersion"] = json!("151");
    out["screenshot"] = json!(format!("/work/browser-{hash}.png"));
    out["screenshotSha256"] = json!(hash);
    out["projectBasis"] = json!("d".repeat(64));
    check.output = Some(out.to_string());
    msg.tool_calls.insert(4, check);
    let publish = msg.tool_calls.last_mut().unwrap();
    let mut receipt: serde_json::Value =
        serde_json::from_str(publish.output.as_deref().unwrap()).unwrap();
    receipt["projectBasis"] = json!("d".repeat(64));
    publish.output = Some(receipt.to_string());
    job
}

#[test]
fn page_failure_cannot_be_hidden_by_citing_the_publish() {
    for ids in [&[][..], &["publish"][..], &["again", "publish"][..]] {
        let mut job = sample_job(ids);
        finish(&mut job);
        assert_eq!(job.status, "done", "{}", job.report);
        assert!(missing_page_check(&job).is_none());
        for change in [
            "endpoint",
            "command",
            "weaken",
            "different input",
            "missing step",
            "other digest",
            "no digest",
            "no image",
            "reused",
            "partial",
            "unclean",
            "incomplete",
            "still failed",
            "changed again",
            "different scope",
        ] {
            let mut bad = job.clone();
            let calls = &mut bad.attempts[0].tool_calls;
            let mut again = calls[4].clone();
            let mut args: serde_json::Value = serde_json::from_str(&again.arguments).unwrap();
            let mut out: serde_json::Value =
                serde_json::from_str(again.output.as_deref().unwrap()).unwrap();
            match change {
                "endpoint" => args["port"] = json!(8888),
                "command" => args["command"] = json!("python3 mock.py"),
                "weaken" => args["steps"][3]["value"] = json!("请"),
                "different input" => args["steps"][1]["value"] = json!("1"),
                "missing step" => {
                    args["steps"].as_array_mut().unwrap().remove(2);
                    out["stepsCompleted"] = json!(3);
                }
                "other digest" => out["projectBasis"] = json!("c".repeat(64)),
                "no digest" => {
                    out.as_object_mut().unwrap().remove("projectBasis");
                }
                "no image" => out["screenshot"] = json!(""),
                "reused" => out["reused"] = json!(true),
                "partial" => out["partial"] = json!(true),
                "unclean" => out["metrics"]["remainingTasks"] = json!(1),
                "incomplete" => out["stepsCompleted"] = json!(3),
                "still failed" => {
                    again.status = AgentToolStatus::Failed;
                    out["status"] = json!("page_failed");
                    out["verified"] = json!(false);
                    out["stepsCompleted"] = json!(3);
                }
                "changed again" => {
                    let mut edit =
                        AgentToolCall::activity("write_file", AgentToolStatus::Completed);
                    edit.id = "later".into();
                    edit.output = Some(json!({"exitCode":0,"status":"staging"}).to_string());
                    calls.insert(5, edit);
                }
                "different scope" => out["scope"] = json!("sample"),
                _ => unreachable!(),
            }
            again.arguments = args.to_string();
            again.output = Some(out.to_string());
            calls[4] = again;
            finish(&mut bad);
            assert_eq!(bad.status, "failed", "{ids:?} {change}");
        }
    }
}

#[test]
fn recheck_requires_a_valid_publication_and_unambiguous_history() {
    let mut job = sample_job(&["publish"]);
    job.attempts[0].tool_calls.remove(4);
    finish(&mut job);
    assert_eq!(job.status, "failed");
    assert!(job.report.contains("第 4 次"), "{}", job.report);
    let (req, _) = missing_page_check(&job).unwrap();
    assert!(req.contains("请填写整数") && !req.contains("timeoutMs"));
    for k in [
        "unknown",
        "running",
        "permission",
        "failed publish",
        "invalid id",
        "wrong run",
        "cancel",
    ] {
        let mut j = job.clone();
        let msg = &mut j.attempts[0];
        match k {
            "unknown" => {
                msg.tool_calls[3].output =
                    Some(json!({"error":"ai.agent_operation_uncertain"}).to_string())
            }
            "running" => msg.tool_calls[3].status = AgentToolStatus::Running,
            "permission" => msg.tool_calls[3].output = Some("no permission".into()),
            "failed publish" => msg.tool_calls[4].status = AgentToolStatus::Failed,
            "invalid id" => msg.content = msg.content.replace("publish", "nonexistent"),
            "wrong run" => msg.conversation_id = "another".into(),
            "cancel" => msg.status = AiChatMessageStatus::Cancelled,
            _ => unreachable!(),
        }
        assert!(missing_page_check(&j).is_none(), "{k}");
    }
}

#[test]
fn command_or_fixture_is_not_a_business_walkthrough() {
    for proof in ["business", "businessRestart"] {
        let mut job = sample_job(&[]);
        job.proof = proof.into();
        finish(&mut job);
        assert_eq!(job.status, "failed");
        assert!(job.report.contains("正式业务走查"), "{}", job.report);
    }
}
